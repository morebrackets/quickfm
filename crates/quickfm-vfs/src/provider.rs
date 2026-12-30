use crate::archive::ArchiveProvider;
use crate::gvfs::GvfsProvider;
use crate::local::LocalProvider;
use crate::location::Location;
use crate::sftp::SftpProvider;
use crate::trash_vfs::TrashProvider;
use async_trait::async_trait;
use quickfm_core::{CoreError, DirectoryListing, FileEntry};
use std::pin::Pin;
use thiserror::Error;
use tokio::io::AsyncRead;

pub type BoxAsyncRead = Pin<Box<dyn AsyncRead + Send + Unpin>>;

#[derive(Debug, Clone, Copy)]
pub struct ListOptions {
    pub show_hidden: bool,
    pub show_backup: bool,
}

impl Default for ListOptions {
    fn default() -> Self {
        Self {
            show_hidden: false,
            show_backup: true,
        }
    }
}

#[derive(Debug, Error)]
pub enum VfsError {
    #[error("Core error: {0}")]
    Core(#[from] CoreError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Archive error: {0}")]
    Archive(String),
    #[error("Archive password required: {0}")]
    PasswordRequired(String),
    #[error("Trash error: {0}")]
    Trash(String),
    #[error("Remote error: {0}")]
    Remote(String),
    #[error("Unsupported operation: {0}")]
    Unsupported(String),
    #[error("Not found: {0}")]
    NotFound(String),
}

#[async_trait]
pub trait VfsProvider: Send + Sync {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError>;
    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError>;
    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError>;
    async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError>;
    async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError>;
    async fn remove(&self, loc: &Location, permanent: bool) -> Result<(), VfsError>;
}

/// Top-level router delegating every `Location` to the appropriate VFS backend.
#[derive(Default)]
pub struct VfsRouter {
    local: LocalProvider,
    archive: ArchiveProvider,
    trash: TrashProvider,
    sftp: SftpProvider,
    gvfs: GvfsProvider,
}

impl VfsRouter {
    pub fn new() -> Self {
        Self::default()
    }

    fn provider_for(&self, loc: &Location) -> &dyn VfsProvider {
        match loc {
            Location::Local(_) | Location::Search { .. } | Location::Recent | Location::Starred => {
                &self.local
            }
            Location::Archive { .. } => &self.archive,
            Location::Trash => &self.trash,
            Location::Remote { scheme, .. } if scheme == "sftp" => &self.sftp,
            Location::Remote { .. } => &self.gvfs,
        }
    }
}

#[async_trait]
impl VfsProvider for VfsRouter {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        self.provider_for(loc).list(loc, opts).await
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        self.provider_for(loc).metadata(loc).await
    }

    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        self.provider_for(loc).read_stream(loc).await
    }

    async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError> {
        self.provider_for(parent).create_dir(parent, name).await
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError> {
        self.provider_for(from).rename(from, to).await
    }

    async fn remove(&self, loc: &Location, permanent: bool) -> Result<(), VfsError> {
        self.provider_for(loc).remove(loc, permanent).await
    }
}
