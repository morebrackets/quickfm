use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Tree node representing a file or directory's recursive disk usage.
#[derive(Debug, Clone)]
pub struct DiskNode {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub file_count: usize,
    pub is_dir: bool,
    pub children: Vec<DiskNode>,
}

impl DiskNode {
    /// Finds a descendant node by path (used when drilling down in the analyzer UI).
    pub fn find(&self, target: &Path) -> Option<&DiskNode> {
        if self.path == target {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find(target) {
                return Some(found);
            }
        }
        None
    }
}

/// Normalized `[0..1]` treemap tile rectangle computed for a directory's top children.
#[derive(Debug, Clone)]
pub struct TreemapTile {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Analyzes recursive disk usage starting at `root` off the UI thread.
pub async fn analyze_disk_usage(
    root: PathBuf,
    cancel: Arc<AtomicBool>,
) -> Result<DiskNode, String> {
    tokio::task::spawn_blocking(move || analyze_disk_usage_sync(&root, &cancel, 0))
        .await
        .map_err(|e| e.to_string())?
}

const MAX_DEPTH: usize = 32;

pub fn analyze_disk_usage_sync(
    path: &Path,
    cancel: &AtomicBool,
    depth: usize,
) -> Result<DiskNode, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string());

    if meta.file_type().is_symlink() || !meta.is_dir() || depth >= MAX_DEPTH {
        return Ok(DiskNode {
            name,
            path: path.to_path_buf(),
            bytes: if meta.file_type().is_symlink() {
                0
            } else {
                meta.len()
            },
            file_count: 1,
            is_dir: false,
            children: Vec::new(),
        });
    }

    let mut children = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;

    if let Ok(rd) = std::fs::read_dir(path) {
        for entry in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Ok(child) = analyze_disk_usage_sync(&entry.path(), cancel, depth + 1) {
                total_bytes = total_bytes.saturating_add(child.bytes);
                total_files += child.file_count;
                children.push(child);
            }
        }
    }

    children.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));

    Ok(DiskNode {
        name,
        path: path.to_path_buf(),
        bytes: total_bytes,
        file_count: total_files,
        is_dir: true,
        children,
    })
}

/// Computes proportional slice-and-dice treemap tiles within `[0..width] x [0..height]`.
pub fn layout_treemap(
    node: &DiskNode,
    width: f32,
    height: f32,
    max_tiles: usize,
) -> Vec<TreemapTile> {
    let mut tiles = Vec::new();
    if node.bytes == 0 || width <= 1.0 || height <= 1.0 {
        return tiles;
    }

    let top: Vec<&DiskNode> = node
        .children
        .iter()
        .filter(|c| c.bytes > 0)
        .take(max_tiles)
        .collect();
    if top.is_empty() {
        return tiles;
    }

    let mut rem_x = 0.0_f32;
    let mut rem_y = 0.0_f32;
    let mut rem_w = width;
    let mut rem_h = height;
    let mut rem_bytes: u64 = top.iter().map(|c| c.bytes).sum();

    for child in top {
        if rem_bytes == 0 || rem_w < 2.0 || rem_h < 2.0 {
            break;
        }
        let ratio = (child.bytes as f64 / rem_bytes as f64).clamp(0.0, 1.0) as f32;
        if rem_w >= rem_h {
            let tile_w = (rem_w * ratio).max(2.0).min(rem_w);
            tiles.push(TreemapTile {
                name: child.name.clone(),
                path: child.path.clone(),
                bytes: child.bytes,
                is_dir: child.is_dir,
                x: rem_x,
                y: rem_y,
                w: tile_w,
                h: rem_h,
            });
            rem_x += tile_w;
            rem_w -= tile_w;
        } else {
            let tile_h = (rem_h * ratio).max(2.0).min(rem_h);
            tiles.push(TreemapTile {
                name: child.name.clone(),
                path: child.path.clone(),
                bytes: child.bytes,
                is_dir: child.is_dir,
                x: rem_x,
                y: rem_y,
                w: rem_w,
                h: tile_h,
            });
            rem_y += tile_h;
            rem_h -= tile_h;
        }
        rem_bytes = rem_bytes.saturating_sub(child.bytes);
    }

    tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn aggregates_sizes_descending_and_lays_out_treemap() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-du-{nanos}"));
        std::fs::create_dir_all(root.join("big")).unwrap();
        std::fs::create_dir_all(root.join("small")).unwrap();
        std::fs::write(root.join("big/a.bin"), vec![0u8; 4096]).unwrap();
        std::fs::write(root.join("small/b.bin"), vec![0u8; 512]).unwrap();

        let tree = analyze_disk_usage(root.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .unwrap();
        assert_eq!(tree.bytes, 4608);
        assert_eq!(tree.file_count, 2);
        assert_eq!(tree.children[0].name, "big");
        assert_eq!(tree.children[1].name, "small");

        let tiles = layout_treemap(&tree, 600.0, 200.0, 20);
        assert_eq!(tiles.len(), 2);
        assert!(tiles[0].w > tiles[1].w);

        let _ = std::fs::remove_dir_all(&root);
    }
}
