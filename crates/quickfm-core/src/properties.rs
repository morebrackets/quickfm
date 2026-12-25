use crate::error::CoreError;
use md5::{Digest, Md5};
use sha2::Sha256;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecursiveStats {
    pub total_bytes: u64,
    pub file_count: usize,
    pub dir_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChecksums {
    pub blake3: String,
    pub sha256: String,
    pub md5: String,
}

impl FileChecksums {
    /// Checks if `candidate` (e.g. from clipboard) matches any computed digest (case-insensitive).
    pub fn matches_hash(&self, candidate: &str) -> Option<&'static str> {
        let trimmed = candidate.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed == self.blake3 {
            Some("BLAKE3")
        } else if trimmed == self.sha256 {
            Some("SHA-256")
        } else if trimmed == self.md5 {
            Some("MD5")
        } else {
            None
        }
    }
}

/// Computes total size, file count, and subdirectory count recursively off the UI thread.
pub async fn compute_recursive_stats(
    paths: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) -> RecursiveStats {
    tokio::task::spawn_blocking(move || compute_recursive_stats_sync(&paths, &cancel))
        .await
        .unwrap_or_default()
}

pub fn compute_recursive_stats_sync(paths: &[PathBuf], cancel: &AtomicBool) -> RecursiveStats {
    let mut stats = RecursiveStats::default();
    let mut stack: Vec<PathBuf> = paths.to_vec();

    while let Some(path) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            stats.file_count += 1;
            continue;
        }
        if meta.is_dir() {
            stats.dir_count += 1;
            if let Ok(rd) = std::fs::read_dir(&path) {
                for entry in rd.flatten() {
                    stack.push(entry.path());
                }
            }
        } else {
            stats.file_count += 1;
            stats.total_bytes = stats.total_bytes.saturating_add(meta.len());
        }
    }

    stats
}

/// Streams a file once through BLAKE3, SHA-256, and MD5 simultaneously off the UI thread.
pub async fn compute_checksums(path: PathBuf) -> Result<FileChecksums, CoreError> {
    tokio::task::spawn_blocking(move || compute_checksums_sync(&path))
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
}

pub fn compute_checksums_sync(path: &Path) -> Result<FileChecksums, CoreError> {
    let mut file = File::open(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let mut b3 = blake3::Hasher::new();
    let mut s256 = Sha256::new();
    let mut m5 = Md5::new();
    let mut buf = [0u8; 64 * 1024];

    loop {
        let n = file.read(&mut buf).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        b3.update(&buf[..n]);
        s256.update(&buf[..n]);
        m5.update(&buf[..n]);
    }

    Ok(FileChecksums {
        blake3: b3.finalize().to_hex().to_string(),
        sha256: to_hex_lower(&s256.finalize()),
        md5: to_hex_lower(&m5.finalize()),
    })
}

/// Parses an octal permissions string like `"755"` or `"0644"` into mode bits.
pub fn parse_octal_mode(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().trim_start_matches("0o");
    if trimmed.is_empty() || trimmed.len() > 4 {
        return None;
    }
    u32::from_str_radix(trimmed, 8)
        .ok()
        .filter(|&m| m <= 0o7777)
}

/// Applies Unix mode bits to `paths`, optionally recursing into subdirectories.
pub async fn apply_unix_permissions(
    paths: Vec<PathBuf>,
    mode: u32,
    recursive: bool,
) -> Result<usize, CoreError> {
    tokio::task::spawn_blocking(move || apply_unix_permissions_sync(&paths, mode, recursive))
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
}

pub fn apply_unix_permissions_sync(
    paths: &[PathBuf],
    mode: u32,
    recursive: bool,
) -> Result<usize, CoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut count = 0usize;
        let mut stack: Vec<PathBuf> = paths.to_vec();

        while let Some(path) = stack.pop() {
            let meta = std::fs::symlink_metadata(&path).map_err(|source| CoreError::Io {
                path: path.clone(),
                source,
            })?;
            if meta.file_type().is_symlink() {
                continue;
            }
            let perms = std::fs::Permissions::from_mode(mode & 0o7777);
            std::fs::set_permissions(&path, perms).map_err(|source| CoreError::Io {
                path: path.clone(),
                source,
            })?;
            count += 1;

            if recursive
                && meta.is_dir()
                && let Ok(rd) = std::fs::read_dir(&path)
            {
                for entry in rd.flatten() {
                    stack.push(entry.path());
                }
            }
        }
        Ok(count)
    }

    #[cfg(not(unix))]
    {
        let _ = (paths, mode, recursive);
        Ok(0)
    }
}

fn to_hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-prop-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn computes_verified_checksums_and_recursive_stats_and_chmod() {
        let root = tmp_dir("all");
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("hello.txt");
        std::fs::write(&file, b"hello").unwrap();

        let sums = compute_checksums_sync(&file).unwrap();
        assert_eq!(sums.md5, "5d41402abc4b2a76b9719d911017c592");
        assert_eq!(
            sums.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(
            sums.matches_hash(&sums.blake3.to_uppercase()),
            Some("BLAKE3")
        );

        let stats =
            compute_recursive_stats_sync(std::slice::from_ref(&root), &AtomicBool::new(false));
        assert_eq!(stats.total_bytes, 5);
        assert_eq!(stats.file_count, 1);
        assert_eq!(stats.dir_count, 2);

        assert_eq!(parse_octal_mode("0755"), Some(0o755));
        assert_eq!(parse_octal_mode("644"), Some(0o644));
        assert_eq!(parse_octal_mode("999"), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let changed =
                apply_unix_permissions_sync(std::slice::from_ref(&file), 0o750, false).unwrap();
            assert_eq!(changed, 1);
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o750);
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
