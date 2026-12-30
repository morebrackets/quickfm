use crate::local::LocalProvider;
use crate::location::Location;
use crate::provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider};
use async_trait::async_trait;
use quickfm_core::{DirectoryListing, FileEntry};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Optional Linux GVfs / FUSE bridge for `smb://`, `dav://`, `davs://`, and `mtp://`
/// mounts without pulling GLib into `quickfm-core`.
#[derive(Default)]
pub struct GvfsProvider {
    local: LocalProvider,
}

/// Returns active GVfs FUSE mounts under `$XDG_RUNTIME_DIR/gvfs` if present.
pub fn list_gvfs_mounts() -> Vec<(String, PathBuf)> {
    let Some(gvfs_root) = gvfs_runtime_dir() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(gvfs_root) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let path = e.path();
            path.is_dir().then(|| {
                let name = e.file_name().to_string_lossy().into_owned();
                (name, path)
            })
        })
        .collect()
}

/// Maps a remote URI (e.g. `smb://server/share/docs`) to its local GVfs FUSE path if mounted.
pub fn resolve_gvfs_mount(scheme: &str, authority: &str, path: &str) -> Option<PathBuf> {
    let root = gvfs_runtime_dir()?;
    resolve_gvfs_mount_in(&root, scheme, authority, path)
}

pub fn resolve_gvfs_mount_in(
    gvfs_root: &Path,
    scheme: &str,
    authority: &str,
    path: &str,
) -> Option<PathBuf> {
    let host = authority.split('@').next_back().unwrap_or(authority);
    let host_only = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    let rd = std::fs::read_dir(gvfs_root).ok()?;

    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let matches_scheme = name.starts_with(&format!("{scheme}:"))
            || (scheme == "smb" && name.starts_with("smb-share:"));
        let matches_host = host_only.is_empty() || name.contains(&host_only);
        if matches_scheme && matches_host {
            let trimmed = path.trim_start_matches('/');
            let candidate = if trimmed.is_empty() {
                entry.path()
            } else {
                entry.path().join(trimmed)
            };
            if candidate.exists() {
                return Some(candidate);
            }
            return Some(entry.path());
        }
    }
    None
}

fn try_gio_mount(uri: &str) {
    let _ = Command::new("gio").args(["mount", uri]).status();
}

fn gvfs_runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .map(|d| d.join("gvfs"))
        .filter(|d| d.is_dir())
}

#[async_trait]
impl VfsProvider for GvfsProvider {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        let local_path = resolve_or_mount_async(loc.clone()).await?;
        self.local.list(&Location::Local(local_path), opts).await
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        let local_path = resolve_or_mount_async(loc.clone()).await?;
        self.local.metadata(&Location::Local(local_path)).await
    }

    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        let local_path = resolve_or_mount_async(loc.clone()).await?;
        self.local.read_stream(&Location::Local(local_path)).await
    }

    async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError> {
        let local_path = resolve_or_mount_async(parent.clone()).await?;
        self.local
            .create_dir(&Location::Local(local_path), name)
            .await
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError> {
        let f = resolve_or_mount_async(from.clone()).await?;
        let t = resolve_or_mount_async(to.clone()).await?;
        self.local
            .rename(&Location::Local(f), &Location::Local(t))
            .await
    }

    async fn remove(&self, loc: &Location, permanent: bool) -> Result<(), VfsError> {
        let local_path = resolve_or_mount_async(loc.clone()).await?;
        self.local
            .remove(&Location::Local(local_path), permanent)
            .await
    }
}

async fn resolve_or_mount_async(loc: Location) -> Result<PathBuf, VfsError> {
    tokio::task::spawn_blocking(move || resolve_or_mount(&loc))
        .await
        .map_err(|e| VfsError::Remote(e.to_string()))?
}

fn resolve_or_mount(loc: &Location) -> Result<PathBuf, VfsError> {
    let Location::Remote {
        scheme,
        authority,
        path,
    } = loc
    else {
        return Err(VfsError::Unsupported("Not a remote GVfs location".into()));
    };
    if let Some(p) = resolve_gvfs_mount(scheme, authority, path) {
        return Ok(p);
    }
    try_gio_mount(&loc.to_uri());
    resolve_gvfs_mount(scheme, authority, path).ok_or_else(|| {
        VfsError::Remote(format!(
            "Could not locate GVfs mount for {} (ensure gvfsd is running)",
            loc.to_uri()
        ))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn resolves_mounted_gvfs_smb_share() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-gvfs-{nanos}"));
        let share = root.join("smb-share:server=nas.local,share=media");
        std::fs::create_dir_all(share.join("movies")).unwrap();

        let resolved = resolve_gvfs_mount_in(&root, "smb", "nas.local", "/movies").unwrap();
        assert_eq!(resolved, share.join("movies"));

        let admin_mount = root.join("admin:host=localhost");
        std::fs::create_dir_all(admin_mount.join("etc")).unwrap();
        let resolved_admin = resolve_gvfs_mount_in(&root, "admin", "", "/etc").unwrap();
        assert_eq!(resolved_admin, admin_mount.join("etc"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
