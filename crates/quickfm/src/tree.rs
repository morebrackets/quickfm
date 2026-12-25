use quickfm_core::{FileEntry, SortSpec, list_directory_sync_filtered, sort_entries};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Lazy-expanded Directory Tree state for the sidebar Tree mode.
#[derive(Debug, Default)]
pub struct DirectoryTreeState {
    pub roots: Vec<PathBuf>,
    pub expanded: HashSet<PathBuf>,
    pub children: HashMap<PathBuf, Vec<PathBuf>>,
    pub loading: HashSet<PathBuf>,
}

impl DirectoryTreeState {
    pub fn new() -> Self {
        let mut roots = Vec::new();
        if let Some(home) = dirs::home_dir() {
            roots.push(home);
        }
        #[cfg(unix)]
        roots.push(PathBuf::from("/"));

        Self {
            roots,
            expanded: HashSet::new(),
            children: HashMap::new(),
            loading: HashSet::new(),
        }
    }

    /// Flattens currently visible tree nodes into `(path, depth, is_expanded)` rows.
    pub fn flattened_rows(&self) -> Vec<(PathBuf, usize, bool)> {
        let mut rows = Vec::new();
        for root in &self.roots {
            self.push_node(root, 0, &mut rows);
        }
        rows
    }

    fn push_node(&self, path: &Path, depth: usize, out: &mut Vec<(PathBuf, usize, bool)>) {
        if depth > 12 {
            return;
        }
        let is_exp = self.expanded.contains(path);
        out.push((path.to_path_buf(), depth, is_exp));
        if is_exp && let Some(kids) = self.children.get(path) {
            for kid in kids {
                self.push_node(kid, depth + 1, out);
            }
        }
    }
}

/// Lists immediate subdirectories of `dir` off the UI thread for the lazy sidebar tree.
pub async fn load_subdirectories(dir: PathBuf, show_hidden: bool) -> (PathBuf, Vec<PathBuf>) {
    let dir_clone = dir.clone();
    let kids = tokio::task::spawn_blocking(move || {
        let Ok(rd) = std::fs::read_dir(&dir_clone) else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if !show_hidden && name.starts_with('.') {
                    return None;
                }
                let p = e.path();
                p.is_dir().then_some(p)
            })
            .collect();
        dirs.sort_by(|a, b| {
            let na = a
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let nb = b
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            natord::compare_ignore_case(&na, &nb)
        });
        dirs
    })
    .await
    .unwrap_or_default();
    (dir, kids)
}

/// One column in Miller Columns view (`Ctrl+5`).
#[derive(Debug, Clone)]
pub struct MillerColumn {
    pub dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub active_child: Option<PathBuf>,
}

/// Loads up to 4 ancestor-to-current columns for Miller Columns view off the UI thread.
pub async fn load_miller_chain(
    current_dir: PathBuf,
    selected_child: Option<PathBuf>,
    show_hidden: bool,
    show_backup: bool,
    sort: SortSpec,
) -> Vec<MillerColumn> {
    tokio::task::spawn_blocking(move || {
        let mut chain: Vec<PathBuf> = Vec::new();
        let mut cursor: Option<&Path> = Some(current_dir.as_path());
        while let Some(p) = cursor {
            chain.push(p.to_path_buf());
            if chain.len() >= 3 {
                break;
            }
            cursor = p.parent();
        }
        chain.reverse();

        if let Some(child) = selected_child
            && child.is_dir()
            && chain.last().is_some_and(|last| last != &child)
        {
            chain.push(child);
        }

        let mut cols = Vec::with_capacity(chain.len());
        for (idx, dir) in chain.iter().enumerate() {
            let mut entries = list_directory_sync_filtered(dir, show_hidden, show_backup)
                .map(|l| l.entries)
                .unwrap_or_default();
            sort_entries(&mut entries, sort);
            let active_child = chain.get(idx + 1).cloned();
            cols.push(MillerColumn {
                dir: dir.clone(),
                entries,
                active_child,
            });
        }
        cols
    })
    .await
    .unwrap_or_default()
}
