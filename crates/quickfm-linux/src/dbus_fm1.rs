use quickfm_core::file_uri_to_path;
use std::path::PathBuf;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileManager1Request {
    ShowFolders { paths: Vec<PathBuf> },
    ShowItems { paths: Vec<PathBuf> },
    ShowItemProperties { paths: Vec<PathBuf> },
}

pub fn decode_uri_list(uris: &[String]) -> Vec<PathBuf> {
    uris.iter()
        .map(|u| file_uri_to_path(u).unwrap_or_else(|| PathBuf::from(u)))
        .collect()
}

/// Runs the `org.freedesktop.FileManager1` D-Bus service on the user session bus,
/// forwarding incoming browser/IDE *"Show in Folder"* requests over `tx`.
#[cfg(target_os = "linux")]
pub async fn serve_file_manager1(
    tx: mpsc::UnboundedSender<FileManager1Request>,
) -> Result<zbus::Connection, String> {
    struct FileManager1Service {
        tx: mpsc::UnboundedSender<FileManager1Request>,
    }

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl FileManager1Service {
        async fn show_folders(&self, uris: Vec<String>, _startup_id: String) {
            let paths = decode_uri_list(&uris);
            let _ = self.tx.send(FileManager1Request::ShowFolders { paths });
        }

        async fn show_items(&self, uris: Vec<String>, _startup_id: String) {
            let paths = decode_uri_list(&uris);
            let _ = self.tx.send(FileManager1Request::ShowItems { paths });
        }

        async fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) {
            let paths = decode_uri_list(&uris);
            let _ = self
                .tx
                .send(FileManager1Request::ShowItemProperties { paths });
        }
    }

    let svc = FileManager1Service { tx };
    let conn = zbus::connection::Builder::session()
        .serve_at("/org/freedesktop/FileManager1", svc)
        .build()
        .await
        .map_err(|e| e.to_string())?;

    // Request well-known name without replacing another already-running manager if unwanted
    let _ = conn.request_name("org.freedesktop.FileManager1").await;
    Ok(conn)
}

#[cfg(not(target_os = "linux"))]
pub async fn serve_file_manager1(
    _tx: mpsc::UnboundedSender<FileManager1Request>,
) -> Result<(), String> {
    Err("org.freedesktop.FileManager1 is Linux-only".into())
}

/// Works around an `ubuntu-dock` / `dash-to-dock` bug where clicking the dock's
/// Trash or mounted-volume/NFS icons puts their `LocationApp` into `Shell.AppState.STARTING`
/// and only clears it when Nautilus publishes a GTK window object path via
/// `OpenWindowsWithLocations`. For non-Nautilus file managers, toggling the relevant
/// `dash-to-dock` setting recreates the dock's proxy in `STOPPED` state so subsequent
/// clicks keep working.
fn unstick_ubuntu_dock_key_async(gsettings_key: &'static str) {
    #[cfg(target_os = "linux")]
    {
        let is_gnome = std::env::var("XDG_CURRENT_DESKTOP")
            .map(|v| {
                let lower = v.to_ascii_lowercase();
                lower.contains("ubuntu") || lower.contains("gnome")
            })
            .unwrap_or(false);
        if !is_gnome {
            return;
        }
        std::thread::spawn(move || {
            use std::process::Command;
            use std::time::Duration;

            std::thread::sleep(Duration::from_millis(180));
            let Ok(out) = Command::new("gsettings")
                .args([
                    "get",
                    "org.gnome.shell.extensions.dash-to-dock",
                    gsettings_key,
                ])
                .output()
            else {
                return;
            };
            if !out.status.success() || String::from_utf8_lossy(&out.stdout).trim() != "true" {
                return;
            }
            let _ = Command::new("gsettings")
                .args([
                    "set",
                    "org.gnome.shell.extensions.dash-to-dock",
                    gsettings_key,
                    "false",
                ])
                .status();
            std::thread::sleep(Duration::from_millis(60));
            let _ = Command::new("gsettings")
                .args([
                    "set",
                    "org.gnome.shell.extensions.dash-to-dock",
                    gsettings_key,
                    "true",
                ])
                .status();
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = gsettings_key;
    }
}

/// Resets Ubuntu Dock's stuck `STARTING` Trash proxy after QuickFM handles `trash:///`.
pub fn unstick_ubuntu_dock_trash_async() {
    unstick_ubuntu_dock_key_async("show-trash");
}

/// Resets Ubuntu Dock's stuck `STARTING` removable/network mount proxies after QuickFM
/// opens a mounted drive or NFS/SMB share from the dock.
pub fn unstick_ubuntu_dock_mounts_async() {
    unstick_ubuntu_dock_key_async("show-mounts");
}

/// Returns `true` if `path` matches a non-root mount point (e.g. NFS share or removable drive)
/// listed in `/proc/mounts`, indicating it may have been launched from an Ubuntu Dock mount icon.
pub fn is_ubuntu_dock_mount_path(path: &std::path::Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(contents) = std::fs::read_to_string("/proc/mounts") else {
            return false;
        };
        path_matches_proc_mounts(path, &contents)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

#[cfg(any(target_os = "linux", test))]
fn path_matches_proc_mounts(path: &std::path::Path, proc_mounts: &str) -> bool {
    let target = path.to_string_lossy();
    let target_norm = target.trim_end_matches('/');
    if target_norm.is_empty() || target_norm == "/home" {
        return false;
    }

    for line in proc_mounts.lines() {
        let mut parts = line.split_whitespace();
        let _src = parts.next();
        let Some(raw_mp) = parts.next() else {
            continue;
        };
        let decoded = unescape_mount_path(raw_mp);
        let mp_norm = decoded.trim_end_matches('/');
        if !mp_norm.is_empty() && mp_norm != "/home" && mp_norm == target_norm {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn unescape_mount_path(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_manager1_uris() {
        let uris = vec![
            "file:///home/ninja/My%20File.txt".to_string(),
            "/tmp/plain.rs".to_string(),
        ];
        assert_eq!(
            decode_uri_list(&uris),
            vec![
                PathBuf::from("/home/ninja/My File.txt"),
                PathBuf::from("/tmp/plain.rs"),
            ]
        );
    }

    #[test]
    fn matches_nfs_and_removable_mount_points_in_proc_mounts() {
        let sample = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n\
10.7.0.1:/ /home/ninja/hp1nfs nfs4 rw,relatime 0 0\n\
/dev/sda2 /run/media/ninja/My\\040Drive ntfs3 rw 0 0\n";

        assert!(path_matches_proc_mounts(
            std::path::Path::new("/home/ninja/hp1nfs"),
            sample
        ));
        assert!(path_matches_proc_mounts(
            std::path::Path::new("/home/ninja/hp1nfs/"),
            sample
        ));
        assert!(path_matches_proc_mounts(
            std::path::Path::new("/run/media/ninja/My Drive"),
            sample
        ));
        assert!(!path_matches_proc_mounts(std::path::Path::new("/"), sample));
        assert!(!path_matches_proc_mounts(
            std::path::Path::new("/home/ninja/Documents"),
            sample
        ));
    }
}
