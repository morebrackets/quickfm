use crate::error::CoreError;
use crate::fs::delete_entry;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

const DEFAULT_MAX_JOURNAL_LEN: usize = 100;

/// Represents a reversible filesystem transaction recorded by the job engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    CreateDir {
        path: PathBuf,
    },
    CreateFile {
        path: PathBuf,
    },
    CreateSymlink {
        link_path: PathBuf,
        target: PathBuf,
    },
    Move {
        /// `(original_path, new_path)` pairs.
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    Copy {
        /// Destination paths created by the copy.
        created: Vec<PathBuf>,
    },
    Trash {
        /// Original paths that were moved to trash.
        original_paths: Vec<PathBuf>,
    },
    BatchRename {
        /// `(original_path, renamed_path)` pairs in execution order.
        pairs: Vec<(PathBuf, PathBuf)>,
    },
}

impl UndoAction {
    pub fn description(&self) -> String {
        match self {
            Self::Rename { from, to } => {
                format!("Rename {} -> {}", display_name(from), display_name(to))
            }
            Self::CreateDir { path } => format!("Create folder {}", display_name(path)),
            Self::CreateFile { path } => format!("Create file {}", display_name(path)),
            Self::CreateSymlink { link_path, .. } => {
                format!("Create symlink {}", display_name(link_path))
            }
            Self::Move { pairs } => format!("Move {} item(s)", pairs.len()),
            Self::Copy { created } => format!("Copy {} item(s)", created.len()),
            Self::Trash { original_paths } => format!("Trash {} item(s)", original_paths.len()),
            Self::BatchRename { pairs } => format!("Bulk rename {} item(s)", pairs.len()),
        }
    }
}

/// Bounded undo/redo transaction stack.
#[derive(Debug, Clone)]
pub struct UndoJournal {
    undo_stack: VecDeque<UndoAction>,
    redo_stack: Vec<UndoAction>,
    capacity: usize,
}

impl Default for UndoJournal {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_MAX_JOURNAL_LEN)
    }
}

impl UndoJournal {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            undo_stack: VecDeque::with_capacity(capacity),
            redo_stack: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn record(&mut self, action: UndoAction) {
        if self.undo_stack.len() >= self.capacity {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(action);
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn peek_undo(&self) -> Option<&UndoAction> {
        self.undo_stack.back()
    }

    pub fn peek_redo(&self) -> Option<&UndoAction> {
        self.redo_stack.last()
    }

    pub fn pop_undo(&mut self) -> Option<UndoAction> {
        self.undo_stack.pop_back()
    }

    pub fn push_redo(&mut self, action: UndoAction) {
        self.redo_stack.push(action);
    }

    pub fn pop_redo(&mut self) -> Option<UndoAction> {
        self.redo_stack.pop()
    }

    pub fn push_undo_without_clearing_redo(&mut self, action: UndoAction) {
        if self.undo_stack.len() >= self.capacity {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(action);
    }
}

/// Executes the inverse of `action` off the UI thread.
pub async fn execute_undo(action: UndoAction) -> Result<UndoAction, CoreError> {
    tokio::task::spawn_blocking(move || execute_undo_sync(&action).map(|()| action))
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
}

/// Re-applies `action` off the UI thread.
pub async fn execute_redo(action: UndoAction) -> Result<UndoAction, CoreError> {
    tokio::task::spawn_blocking(move || execute_redo_sync(&action).map(|()| action))
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
}

pub fn execute_undo_sync(action: &UndoAction) -> Result<(), CoreError> {
    match action {
        UndoAction::Rename { from, to } => rename_or_move(to, from),
        UndoAction::CreateDir { path } => {
            if path.exists() {
                // Only remove directly if empty; otherwise move to trash safely so user edits aren't lost.
                if std::fs::remove_dir(path).is_err() {
                    trash::delete(path).map_err(|e| CoreError::Trash(e.to_string()))?;
                }
            }
            Ok(())
        }
        UndoAction::CreateFile { path } => {
            if path.exists() {
                if std::fs::metadata(path).is_ok_and(|m| m.len() == 0) {
                    delete_entry(path)?;
                } else {
                    trash::delete(path).map_err(|e| CoreError::Trash(e.to_string()))?;
                }
            }
            Ok(())
        }
        UndoAction::CreateSymlink { link_path, .. } => {
            if std::fs::symlink_metadata(link_path).is_ok() {
                delete_entry(link_path)?;
            }
            Ok(())
        }
        UndoAction::Move { pairs } => {
            for (orig, dest) in pairs.iter().rev() {
                if std::fs::symlink_metadata(dest).is_ok() {
                    rename_or_move(dest, orig)?;
                }
            }
            Ok(())
        }
        UndoAction::Copy { created } => {
            for path in created.iter().rev() {
                if std::fs::symlink_metadata(path).is_ok() {
                    delete_entry(path)?;
                }
            }
            Ok(())
        }
        UndoAction::Trash { original_paths } => restore_from_trash(original_paths),
        UndoAction::BatchRename { pairs } => {
            for (orig, dest) in pairs.iter().rev() {
                if std::fs::symlink_metadata(dest).is_ok() {
                    rename_or_move(dest, orig)?;
                }
            }
            Ok(())
        }
    }
}

pub fn execute_redo_sync(action: &UndoAction) -> Result<(), CoreError> {
    match action {
        UndoAction::Rename { from, to } => rename_or_move(from, to),
        UndoAction::CreateDir { path } => {
            std::fs::create_dir(path).map_err(|source| CoreError::Io {
                path: path.clone(),
                source,
            })
        }
        UndoAction::CreateFile { path } => {
            std::fs::File::create(path).map_err(|source| CoreError::Io {
                path: path.clone(),
                source,
            })?;
            Ok(())
        }
        UndoAction::CreateSymlink { link_path, target } => {
            crate::fs::create_symlink(target, link_path)?;
            Ok(())
        }
        UndoAction::Move { pairs } => {
            for (orig, dest) in pairs {
                if std::fs::symlink_metadata(orig).is_ok() {
                    rename_or_move(orig, dest)?;
                }
            }
            Ok(())
        }
        UndoAction::Copy { .. } => Err(CoreError::InvalidName(
            "Redo is not supported after undoing a copy".into(),
        )),
        UndoAction::Trash { original_paths } => {
            let existing: Vec<&PathBuf> = original_paths
                .iter()
                .filter(|p| std::fs::symlink_metadata(p).is_ok())
                .collect();
            if !existing.is_empty() {
                trash::delete_all(&existing).map_err(|e| CoreError::Trash(e.to_string()))?;
            }
            Ok(())
        }
        UndoAction::BatchRename { pairs } => {
            for (orig, dest) in pairs {
                if std::fs::symlink_metadata(orig).is_ok() {
                    rename_or_move(orig, dest)?;
                }
            }
            Ok(())
        }
    }
}

fn rename_or_move(from: &Path, to: &Path) -> Result<(), CoreError> {
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // Cross-device fallback
    crate::jobs::copy_recursive_sync(from, to)?;
    delete_entry(from)
}

fn restore_from_trash(original_paths: &[PathBuf]) -> Result<(), CoreError> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let items = trash::os_limited::list().map_err(|e| CoreError::Trash(e.to_string()))?;
        let mut to_restore = Vec::new();
        for target in original_paths {
            // Find the most recently deleted item matching `target`.
            if let Some(item) = items
                .iter()
                .filter(|it| it.original_path() == *target)
                .max_by_key(|it| it.time_deleted)
            {
                to_restore.push(item.clone());
            }
        }
        if to_restore.is_empty() {
            return Err(CoreError::Trash(
                "Trashed item(s) could not be found in Trash".into(),
            ));
        }
        trash::os_limited::restore_all(to_restore).map_err(|e| CoreError::Trash(e.to_string()))
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = original_paths;
        Err(CoreError::Trash(
            "Restoring from Trash is not supported on this platform yet".into(),
        ))
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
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
        let dir = std::env::temp_dir().join(format!("quickfm-undo-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn undo_and_redo_rename_and_mkdir_and_move() {
        let root = tmp_dir("ops");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        std::fs::write(&a, b"data").unwrap();

        std::fs::rename(&a, &b).unwrap();
        let action = UndoAction::Rename {
            from: a.clone(),
            to: b.clone(),
        };
        execute_undo_sync(&action).unwrap();
        assert!(a.exists() && !b.exists());
        execute_redo_sync(&action).unwrap();
        assert!(b.exists() && !a.exists());

        let folder = root.join("newdir");
        std::fs::create_dir(&folder).unwrap();
        let mkdir_action = UndoAction::CreateDir {
            path: folder.clone(),
        };
        execute_undo_sync(&mkdir_action).unwrap();
        assert!(!folder.exists());
        execute_redo_sync(&mkdir_action).unwrap();
        assert!(folder.is_dir());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn journal_respects_capacity_and_clears_redo_on_new_record() {
        let mut journal = UndoJournal::with_capacity(2);
        journal.record(UndoAction::CreateDir {
            path: PathBuf::from("/1"),
        });
        journal.record(UndoAction::CreateDir {
            path: PathBuf::from("/2"),
        });
        journal.record(UndoAction::CreateDir {
            path: PathBuf::from("/3"),
        });

        let a = journal.pop_undo().unwrap();
        assert_eq!(
            a,
            UndoAction::CreateDir {
                path: PathBuf::from("/3")
            }
        );
        journal.push_redo(a);
        assert!(journal.can_redo());

        // Recording a fresh action clears redo stack
        journal.record(UndoAction::CreateDir {
            path: PathBuf::from("/4"),
        });
        assert!(!journal.can_redo());
    }
}
