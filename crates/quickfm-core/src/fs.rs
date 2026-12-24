use crate::entry::{EntryKind, FileEntry};
use crate::error::CoreError;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub entries: Vec<FileEntry>,
    pub hidden_count: usize,
}

/// Expands a leading `~` or `~/` using the current user's home directory.
pub fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Asynchronously lists a directory without blocking the caller's thread.
pub async fn list_directory(
    path: PathBuf,
    show_hidden: bool,
) -> Result<DirectoryListing, CoreError> {
    tokio::task::spawn_blocking(move || list_directory_sync(&path, show_hidden))
        .await
        .map_err(|err| CoreError::TaskJoin(err.to_string()))?
}

/// Synchronously reads directory entries with symlink-safe metadata lookup.
pub fn list_directory_sync(path: &Path, show_hidden: bool) -> Result<DirectoryListing, CoreError> {
    if !path.is_dir() {
        return Err(CoreError::NotADirectory(path.to_path_buf()));
    }

    let read_dir = std::fs::read_dir(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let mut entries = Vec::new();
    let mut hidden_count = 0usize;

    for dir_entry in read_dir {
        let Ok(dir_entry) = dir_entry else {
            continue;
        };

        let entry_path = dir_entry.path();
        let name = dir_entry.file_name().to_string_lossy().into_owned();
        let is_hidden = is_hidden_name(&name);

        if is_hidden {
            hidden_count += 1;
            if !show_hidden {
                continue;
            }
        }

        let sym_meta = std::fs::symlink_metadata(&entry_path).ok();
        let is_symlink = sym_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink());

        // Resolve target metadata when possible so symlinks to directories behave naturally.
        let target_meta = if is_symlink {
            std::fs::metadata(&entry_path).ok()
        } else {
            None
        };

        let effective_meta = target_meta.as_ref().or(sym_meta.as_ref());

        let (kind, is_dir_target) = match sym_meta.as_ref() {
            Some(meta) if meta.file_type().is_dir() => (EntryKind::Directory, true),
            Some(meta) if meta.file_type().is_file() => (EntryKind::File, false),
            Some(meta) if meta.file_type().is_symlink() => (
                EntryKind::Symlink,
                target_meta.as_ref().is_some_and(|m| m.is_dir()),
            ),
            _ => (EntryKind::Other, false),
        };

        let size = effective_meta.map(|m| m.len()).unwrap_or(0);
        let modified = effective_meta.and_then(|m| m.modified().ok());

        entries.push(FileEntry {
            name,
            path: entry_path,
            kind,
            is_dir_target,
            size,
            modified,
            is_hidden,
            is_symlink,
        });
    }

    Ok(DirectoryListing {
        path: path.to_path_buf(),
        entries,
        hidden_count,
    })
}

pub fn create_directory(parent: &Path, name: &str) -> Result<PathBuf, CoreError> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(CoreError::AlreadyExists(target));
    }
    std::fs::create_dir(&target).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(target)
}

pub fn rename_entry(from: &Path, new_name: &str) -> Result<PathBuf, CoreError> {
    validate_entry_name(new_name)?;
    let parent = from
        .parent()
        .ok_or_else(|| CoreError::InvalidName(from.display().to_string()))?;
    let to = parent.join(new_name);
    if to.exists() {
        return Err(CoreError::AlreadyExists(to));
    }
    std::fs::rename(from, &to).map_err(|source| CoreError::Io {
        path: from.to_path_buf(),
        source,
    })?;
    Ok(to)
}

pub fn delete_entry(path: &Path) -> Result<(), CoreError> {
    let meta = std::fs::symlink_metadata(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    if meta.file_type().is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

fn validate_entry_name(name: &str) -> Result<(), CoreError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(CoreError::InvalidName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-test-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_visible_and_hidden_entries() {
        let root = make_temp_dir("list");
        std::fs::write(root.join("visible.txt"), b"hello").unwrap();
        std::fs::write(root.join(".secret"), b"shh").unwrap();
        std::fs::create_dir(root.join("subdir")).unwrap();

        let visible_only = list_directory_sync(&root, false).unwrap();
        assert_eq!(visible_only.entries.len(), 2);
        assert_eq!(visible_only.hidden_count, 1);

        let all = list_directory_sync(&root, true).unwrap();
        assert_eq!(all.entries.len(), 3);
        assert_eq!(all.hidden_count, 1);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn creates_renames_and_deletes_entries() {
        let root = make_temp_dir("ops");
        let created = create_directory(&root, "alpha").unwrap();
        assert!(created.is_dir());

        let renamed = rename_entry(&created, "beta").unwrap();
        assert!(!created.exists());
        assert!(renamed.is_dir());

        delete_entry(&renamed).unwrap();
        assert!(!renamed.exists());

        assert!(create_directory(&root, "../escape").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
