use crate::location::Location;
use crate::provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider};
use async_trait::async_trait;
use quickfm_core::{
    DirectoryListing, EntryKind, FileEntry, create_directory, delete_entry, list_directory_filtered,
};
use std::path::PathBuf;

#[derive(Default)]
pub struct LocalProvider;

#[async_trait]
impl VfsProvider for LocalProvider {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        let path = match loc {
            Location::Local(p) | Location::Search { root: p, .. } => p.clone(),
            _ => return Err(VfsError::Unsupported("Not a local path".into())),
        };
        Ok(list_directory_filtered(path, opts.show_hidden, opts.show_backup).await?)
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        let path = loc
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?
            .to_path_buf();

        tokio::task::spawn_blocking(move || {
            let sym_meta = std::fs::symlink_metadata(&path)?;
            let is_symlink = sym_meta.file_type().is_symlink();
            let symlink_target = if is_symlink {
                std::fs::read_link(&path).ok()
            } else {
                None
            };
            let target_meta = if is_symlink {
                std::fs::metadata(&path).ok()
            } else {
                None
            };
            let eff = target_meta.as_ref().unwrap_or(&sym_meta);
            let is_dir = eff.is_dir();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());

            Ok(FileEntry {
                is_hidden: name.starts_with('.'),
                is_backup: name.ends_with('~'),
                name,
                path,
                kind: if is_symlink {
                    EntryKind::Symlink
                } else if is_dir {
                    EntryKind::Directory
                } else if eff.is_file() {
                    EntryKind::File
                } else {
                    EntryKind::Other
                },
                is_dir_target: is_dir,
                size: eff.len(),
                modified: eff.modified().ok(),
                created: eff.created().ok(),
                is_symlink,
                symlink_target,
                mode: None,
                owner: None,
                mime_type: None,
                access: quickfm_core::classify_metadata_access(Some(eff), is_dir),
            })
        })
        .await
        .map_err(|e| VfsError::Remote(e.to_string()))?
    }

    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        let path = loc
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?;
        let file = tokio::fs::File::open(path).await?;
        Ok(Box::pin(file))
    }

    async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError> {
        let parent_path = parent
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?
            .to_path_buf();
        let name_owned = name.to_string();
        let created =
            tokio::task::spawn_blocking(move || create_directory(&parent_path, &name_owned))
                .await
                .map_err(|e| VfsError::Remote(e.to_string()))??;
        Ok(Location::Local(created))
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError> {
        let from_p = from
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?
            .to_path_buf();
        let to_p = to
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?
            .to_path_buf();
        tokio::fs::rename(from_p, to_p).await?;
        Ok(())
    }

    async fn remove(&self, loc: &Location, permanent: bool) -> Result<(), VfsError> {
        let path: PathBuf = loc
            .as_local()
            .ok_or_else(|| VfsError::Unsupported("Not a local path".into()))?
            .to_path_buf();
        tokio::task::spawn_blocking(move || {
            if permanent {
                delete_entry(&path)?;
            } else {
                trash::delete(&path).map_err(|e| VfsError::Trash(e.to_string()))?;
            }
            Ok(())
        })
        .await
        .map_err(|e| VfsError::Remote(e.to_string()))?
    }
}
