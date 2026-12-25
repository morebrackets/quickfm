use ignore::WalkBuilder;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

const EDGE_SAMPLE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepStrategy {
    KeepNewest,
    KeepOldest,
    KeepShortestPath,
}

impl KeepStrategy {
    pub fn label(self) -> &'static str {
        match self {
            Self::KeepNewest => "Keep Newest",
            Self::KeepOldest => "Keep Oldest",
            Self::KeepShortestPath => "Keep Shortest Path",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DuplicateGroup {
    pub blake3: String,
    pub file_size: u64,
    pub paths: Vec<PathBuf>,
}

impl DuplicateGroup {
    pub fn wasted_bytes(&self) -> u64 {
        self.file_size
            .saturating_mul(self.paths.len().saturating_sub(1) as u64)
    }
}

/// Runs the 3-stage duplicate detection pipeline off the UI thread:
/// 1. Group files by exact byte size
/// 2. Hash first & last 4 KiB (`BLAKE3`) to reject non-duplicates cheaply
/// 3. Full streaming `BLAKE3` verification for exact byte-for-byte identity
pub async fn find_duplicates(
    root: PathBuf,
    min_size_bytes: u64,
    include_hidden: bool,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<DuplicateGroup>, String> {
    tokio::task::spawn_blocking(move || {
        find_duplicates_sync(&root, min_size_bytes, include_hidden, &cancel)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn find_duplicates_sync(
    root: &Path,
    min_size_bytes: u64,
    include_hidden: bool,
    cancel: &AtomicBool,
) -> Result<Vec<DuplicateGroup>, String> {
    if !root.is_dir() {
        return Err(format!("Not a directory: {}", root.display()));
    }

    // Stage 1: Group regular files by exact size
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let walker = WalkBuilder::new(root)
        .hidden(!include_hidden)
        .git_ignore(false)
        .ignore(false)
        .follow_links(false)
        .build();

    for entry in walker.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let size = meta.len();
        if size < min_size_bytes.max(1) {
            continue;
        }
        by_size.entry(size).or_default().push(entry.into_path());
    }

    // Stage 2: Partial edge-byte BLAKE3 hash (first 4 KiB + last 4 KiB)
    let mut by_edge_hash: HashMap<(u64, [u8; 32]), Vec<PathBuf>> = HashMap::new();
    for (size, paths) in by_size {
        if paths.len() < 2 {
            continue;
        }
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            if let Ok(edge) = hash_edges(&path, size) {
                by_edge_hash.entry((size, edge)).or_default().push(path);
            }
        }
    }

    // Stage 3: Full streaming BLAKE3 verification
    let mut groups = Vec::new();
    for ((size, _), paths) in by_edge_hash {
        if paths.len() < 2 {
            continue;
        }
        let mut by_full: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            if let Ok(full_hex) = hash_full_blake3(&path) {
                by_full.entry(full_hex).or_default().push(path);
            }
        }
        for (blake3, mut dup_paths) in by_full {
            if dup_paths.len() >= 2 {
                dup_paths.sort();
                groups.push(DuplicateGroup {
                    blake3,
                    file_size: size,
                    paths: dup_paths,
                });
            }
        }
    }

    groups.sort_by(|a, b| {
        b.wasted_bytes()
            .cmp(&a.wasted_bytes())
            .then_with(|| a.blake3.cmp(&b.blake3))
    });
    Ok(groups)
}

/// Returns all duplicate file paths to remove while preserving 1 winner per group according to `strategy`.
pub fn select_duplicates_to_remove(
    groups: &[DuplicateGroup],
    strategy: KeepStrategy,
) -> Vec<PathBuf> {
    let mut remove = Vec::new();
    for group in groups {
        if group.paths.len() < 2 {
            continue;
        }
        let keep_idx = pick_keeper_index(&group.paths, strategy);
        for (idx, path) in group.paths.iter().enumerate() {
            if idx != keep_idx {
                remove.push(path.clone());
            }
        }
    }
    remove
}

fn pick_keeper_index(paths: &[PathBuf], strategy: KeepStrategy) -> usize {
    match strategy {
        KeepStrategy::KeepShortestPath => paths
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| (p.to_string_lossy().len(), p.to_path_buf()))
            .map(|(i, _)| i)
            .unwrap_or(0),
        KeepStrategy::KeepNewest => paths
            .iter()
            .enumerate()
            .max_by_key(|(_, p)| file_mtime(p))
            .map(|(i, _)| i)
            .unwrap_or(0),
        KeepStrategy::KeepOldest => paths
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| file_mtime(p))
            .map(|(i, _)| i)
            .unwrap_or(0),
    }
}

fn file_mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn hash_edges(path: &Path, size: u64) -> Result<[u8; 32], std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; EDGE_SAMPLE_BYTES];

    let n_head = file.read(&mut buf)?;
    hasher.update(&buf[..n_head]);

    if size > EDGE_SAMPLE_BYTES as u64 {
        let tail_start = size.saturating_sub(EDGE_SAMPLE_BYTES as u64);
        file.seek(SeekFrom::Start(tail_start))?;
        let n_tail = file.read(&mut buf)?;
        hasher.update(&buf[..n_tail]);
    }

    Ok(*hasher.finalize().as_bytes())
}

fn hash_full_blake3(path: &Path) -> Result<String, std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[tokio::test]
    async fn three_stage_pipeline_eliminates_same_edge_false_positives() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-dedup-{nanos}"));
        std::fs::create_dir_all(root.join("sub")).unwrap();

        let payload_a = vec![b'X'; 16_384];
        let mut payload_b = payload_a.clone();
        payload_b[8_000] = b'Y'; // Same size, same first/last 4 KiB, different middle!

        std::fs::write(root.join("dup1.bin"), &payload_a).unwrap();
        std::fs::write(root.join("sub/dup2.bin"), &payload_a).unwrap();
        std::fs::write(root.join("almost.bin"), &payload_b).unwrap();
        std::fs::write(root.join("unique.txt"), b"unique").unwrap();

        let groups = find_duplicates(root.clone(), 1, false, Arc::new(AtomicBool::new(false)))
            .await
            .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths.len(), 2);
        assert_eq!(groups[0].wasted_bytes(), 16_384);

        let to_remove = select_duplicates_to_remove(&groups, KeepStrategy::KeepShortestPath);
        assert_eq!(to_remove, vec![root.join("sub/dup2.bin")]);

        let _ = std::fs::remove_dir_all(&root);
    }
}
