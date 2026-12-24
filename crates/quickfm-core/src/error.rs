use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Path is not a directory: {0}")]
    NotADirectory(PathBuf),

    #[error("Invalid entry name: {0}")]
    InvalidName(String),

    #[error("Target already exists: {0}")]
    AlreadyExists(PathBuf),

    #[error("Background task failed: {0}")]
    TaskJoin(String),
}
