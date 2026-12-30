use crate::location::Location;
use crate::provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider};
use async_trait::async_trait;
use quickfm_core::{DirectoryListing, EntryKind, FileEntry};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct TrashEntryMeta {
    pub id: String,
    pub name: String,
    pub original_path: PathBuf,
    pub deleted_at: Option<SystemTime>,
}

#[derive(Default)]
pub struct TrashProvider;

#[async_trait]
impl VfsProvider for TrashProvider {
    async fn list(&self, loc: &Location, _opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        if !matches!(loc, Location::Trash) {
            return Err(VfsError::Unsupported("Not a trash location".into()));
        }
        tokio::task::spawn_blocking(list_trash_as_directory)
            .await
            .map_err(|e| VfsError::Trash(e.to_string()))?
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        Err(VfsError::Unsupported(format!(
            "Direct metadata lookup not supported for {}",
            loc.to_uri()
        )))
    }

    async fn read_stream(&self, _loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        Err(VfsError::Unsupported(
            "Restore trashed file before reading".into(),
        ))
    }

    async fn create_dir(&self, _parent: &Location, _name: &str) -> Result<Location, VfsError> {
        Err(VfsError::Unsupported(
            "Cannot create folder in Trash".into(),
        ))
    }

    async fn rename(&self, _from: &Location, _to: &Location) -> Result<(), VfsError> {
        Err(VfsError::Unsupported("Cannot rename items in Trash".into()))
    }

    async fn remove(&self, _loc: &Location, _permanent: bool) -> Result<(), VfsError> {
        empty_trash().await
    }
}

pub fn list_trash_entries_sync() -> Result<Vec<TrashEntryMeta>, VfsError> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let items = trash::os_limited::list().map_err(|e| VfsError::Trash(e.to_string()))?;
        Ok(items
            .into_iter()
            .map(|it| {
                let deleted_at = if it.time_deleted >= 0 {
                    Some(UNIX_EPOCH + Duration::from_secs(it.time_deleted as u64))
                } else {
                    None
                };
                TrashEntryMeta {
                    id: it.id.to_string_lossy().into_owned(),
                    name: it.name.to_string_lossy().into_owned(),
                    original_path: it.original_path(),
                    deleted_at,
                }
            })
            .collect())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Ok(Vec::new())
    }
}

pub fn list_trash_as_directory() -> Result<DirectoryListing, VfsError> {
    let metas = list_trash_entries_sync()?;
    let entries = metas
        .into_iter()
        .map(|m| FileEntry {
            name: m.name,
            // Store trash ID in `path` and original location in `mime_type` / `symlink_target`
            path: PathBuf::from(&m.id),
            kind: EntryKind::File,
            is_dir_target: false,
            size: 0,
            modified: m.deleted_at,
            created: None,
            is_hidden: false,
            is_backup: false,
            is_symlink: false,
            symlink_target: Some(m.original_path.clone()),
            mode: None,
            owner: None,
            mime_type: Some(format!("From: {}", m.original_path.display())),
            access: quickfm_core::AccessLevel::ReadOnly,
        })
        .collect();

    Ok(DirectoryListing {
        path: PathBuf::from("trash:///"),
        entries,
        hidden_count: 0,
    })
}

/// Restores trashed items matching the given trash item IDs.
pub async fn restore_trash_ids(ids: Vec<String>) -> Result<usize, VfsError> {
    tokio::task::spawn_blocking(move || {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let id_set: std::collections::HashSet<String> = ids.into_iter().collect();
            let all = trash::os_limited::list().map_err(|e| VfsError::Trash(e.to_string()))?;
            let matched: Vec<_> = all
                .into_iter()
                .filter(|it| id_set.contains(&it.id.to_string_lossy().into_owned()))
                .collect();
            let count = matched.len();
            if count > 0 {
                trash::os_limited::restore_all(matched)
                    .map_err(|e| VfsError::Trash(e.to_string()))?;
            }
            Ok(count)
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = ids;
            Err(VfsError::Unsupported(
                "Trash restore unavailable on this OS".into(),
            ))
        }
    })
    .await
    .map_err(|e| VfsError::Trash(e.to_string()))?
}

/// Permanently deletes trashed items matching the given trash IDs.
pub async fn purge_trash_ids(ids: Vec<String>) -> Result<usize, VfsError> {
    tokio::task::spawn_blocking(move || {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let id_set: std::collections::HashSet<String> = ids.into_iter().collect();
            let all = trash::os_limited::list().map_err(|e| VfsError::Trash(e.to_string()))?;
            let matched: Vec<_> = all
                .into_iter()
                .filter(|it| id_set.contains(&it.id.to_string_lossy().into_owned()))
                .collect();
            let count = matched.len();
            if count > 0 {
                trash::os_limited::purge_all(matched)
                    .map_err(|e| VfsError::Trash(e.to_string()))?;
            }
            Ok(count)
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = ids;
            Err(VfsError::Unsupported(
                "Trash purge unavailable on this OS".into(),
            ))
        }
    })
    .await
    .map_err(|e| VfsError::Trash(e.to_string()))?
}

/// Empties the entire system Trash.
pub async fn empty_trash() -> Result<(), VfsError> {
    tokio::task::spawn_blocking(|| {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let all = trash::os_limited::list().map_err(|e| VfsError::Trash(e.to_string()))?;
            if !all.is_empty() {
                trash::os_limited::purge_all(all).map_err(|e| VfsError::Trash(e.to_string()))?;
            }
            Ok(())
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            Err(VfsError::Unsupported(
                "Empty trash unavailable on this OS".into(),
            ))
        }
    })
    .await
    .map_err(|e| VfsError::Trash(e.to_string()))?
}
