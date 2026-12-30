use crate::config::state_dir;
use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Persisted list of user-starred files and folders (`~/.local/state/quickfm/starred.toml`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StarredStore {
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    #[serde(skip)]
    index: HashSet<PathBuf>,
}

impl StarredStore {
    fn rebuild_index(&mut self) {
        self.index.clear();
        let mut deduped = Vec::with_capacity(self.paths.len());
        for p in self.paths.drain(..) {
            if self.index.insert(p.clone()) {
                deduped.push(p);
            }
        }
        self.paths = deduped;
    }

    pub fn is_starred(&self, path: &Path) -> bool {
        self.index.contains(path)
    }

    /// Toggles starred state for `path`; returns `true` if now starred.
    pub fn toggle(&mut self, path: PathBuf) -> bool {
        if self.index.remove(&path) {
            self.paths.retain(|p| p != &path);
            false
        } else {
            self.index.insert(path.clone());
            self.paths.push(path);
            true
        }
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        if self.index.remove(path) {
            self.paths.retain(|p| p != path);
            true
        } else {
            false
        }
    }

    pub fn existing_paths(&self) -> Vec<PathBuf> {
        self.paths
            .iter()
            .filter(|p| std::fs::symlink_metadata(p).is_ok())
            .cloned()
            .collect()
    }
}

pub fn starred_path(profile: Option<&str>) -> PathBuf {
    state_dir(profile).join("starred.toml")
}

pub fn load_starred_from(path: &Path) -> StarredStore {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return StarredStore::default();
    };
    let mut store: StarredStore = toml::from_str(&raw).unwrap_or_default();
    store.rebuild_index();
    store
}

pub fn load_starred(profile: Option<&str>) -> StarredStore {
    load_starred_from(&starred_path(profile))
}

pub fn save_starred_to(path: &Path, store: &StarredStore) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let body = toml::to_string_pretty(store).map_err(|e| CoreError::Config(e.to_string()))?;
    std::fs::write(path, body).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub fn save_starred(profile: Option<&str>, store: &StarredStore) -> Result<(), CoreError> {
    save_starred_to(&starred_path(profile), store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn toggle_and_roundtrip_starred_store() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let file = std::env::temp_dir().join(format!("quickfm_starred_{nanos}.toml"));

        let mut store = StarredStore::default();
        let p1 = PathBuf::from("/tmp/doc.pdf");
        let p2 = PathBuf::from("/tmp/notes.md");

        assert!(store.toggle(p1.clone()));
        assert!(store.toggle(p2.clone()));
        assert!(store.is_starred(&p1));
        assert!(!store.toggle(p1.clone()));
        assert!(!store.is_starred(&p1));
        assert!(store.is_starred(&p2));

        save_starred_to(&file, &store).unwrap();
        let loaded = load_starred_from(&file);
        assert!(!loaded.is_starred(&p1));
        assert!(loaded.is_starred(&p2));
        assert_eq!(loaded.paths, vec![p2]);

        let _ = std::fs::remove_file(&file);
    }
}
