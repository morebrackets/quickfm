pub mod archive;
pub mod gvfs;
pub mod local;
pub mod location;
pub mod provider;
pub mod sftp;
pub mod trash_vfs;

pub use archive::{
    ArchiveFormat, ArchiveProvider, compress_paths, compress_paths_sync,
    compress_paths_with_password, compress_paths_with_password_sync, extract_archive,
    extract_archive_sync, extract_archive_with_password, extract_archive_with_password_sync,
    is_browsable_archive, is_extractable_archive, is_password_error_msg, list_archive_dir_sync,
};
pub use gvfs::{GvfsProvider, list_gvfs_mounts, resolve_gvfs_mount};
pub use local::LocalProvider;
pub use location::Location;
pub use provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider, VfsRouter};
pub use sftp::{SftpProvider, SftpTarget, SshHostConfig, parse_ssh_config, resolve_sftp_target};
pub use trash_vfs::{
    TrashEntryMeta, TrashProvider, empty_trash, list_trash_as_directory, list_trash_entries_sync,
    purge_trash_ids, restore_trash_ids,
};
