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

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Trash error: {0}")]
    Trash(String),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Terminal launch error: {0}")]
    Terminal(String),

    #[error("Clipboard error: {0}")]
    Clipboard(String),
}
