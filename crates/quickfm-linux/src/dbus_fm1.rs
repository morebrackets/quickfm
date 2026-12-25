use quickfm_core::{IpcCommand, file_uri_to_path, ipc_socket_path, try_send_ipc_command};
use std::ffi::OsString;
use std::path::PathBuf;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileManager1Request {
    ShowFolders {
        paths: Vec<PathBuf>,
        startup_id: Option<String>,
    },
    ShowItems {
        paths: Vec<PathBuf>,
        startup_id: Option<String>,
    },
    ShowItemProperties {
        paths: Vec<PathBuf>,
        startup_id: Option<String>,
    },
}

pub fn decode_uri_list(uris: &[String]) -> Vec<PathBuf> {
    uris.iter()
        .map(|u| file_uri_to_path(u).unwrap_or_else(|| PathBuf::from(u)))
        .collect()
}

fn normalize_startup_id(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn wrap_with_token(cmd: IpcCommand, startup_id: &Option<String>) -> IpcCommand {
    match startup_id {
        Some(token) => IpcCommand::WithToken {
            token: token.clone(),
            command: Box::new(cmd),
        },
        None => cmd,
    }
}

/// Converts a `FileManager1Request` into an `IpcCommand` suitable for forwarding
/// to an already-running QuickFM GUI window.
pub fn build_fm1_ipc_command(req: &FileManager1Request) -> Option<IpcCommand> {
    match req {
        FileManager1Request::ShowFolders { paths, startup_id } => {
            let base = if paths.is_empty() {
                IpcCommand::FocusWindow
            } else {
                IpcCommand::OpenPaths(paths.clone())
            };
            Some(wrap_with_token(base, startup_id))
        }
        FileManager1Request::ShowItems { paths, startup_id } => {
            if paths.is_empty() {
                return None;
            }
            Some(wrap_with_token(
                IpcCommand::ShowItems(paths.clone()),
                startup_id,
            ))
        }
        FileManager1Request::ShowItemProperties { paths, startup_id } => {
            if paths.is_empty() {
                return None;
            }
            Some(wrap_with_token(
                IpcCommand::ShowItemProperties(paths.clone()),
                startup_id,
            ))
        }
    }
}

/// Builds CLI arguments (and optional Wayland activation token) for cold-spawning
/// a QuickFM GUI window in response to a `FileManager1Request`.
pub fn build_fm1_spawn_args(
    req: &FileManager1Request,
    profile: Option<&str>,
) -> Option<(Vec<OsString>, Option<String>)> {
    let mut args = Vec::new();
    if let Some(p) = profile.filter(|p| !p.trim().is_empty()) {
        args.push(OsString::from("--profile"));
        args.push(OsString::from(p));
    }

    match req {
        FileManager1Request::ShowFolders { paths, startup_id } => {
            if !paths.is_empty() {
                args.push(OsString::from("--"));
                args.extend(paths.iter().map(|p| p.as_os_str().to_os_string()));
            }
            Some((args, startup_id.clone()))
        }
        FileManager1Request::ShowItems { paths, startup_id } => {
            if paths.is_empty() {
                return None;
            }
            args.push(OsString::from("--select"));
            args.push(OsString::from("--"));
            args.extend(paths.iter().map(|p| p.as_os_str().to_os_string()));
            Some((args, startup_id.clone()))
        }
        FileManager1Request::ShowItemProperties { paths, startup_id } => {
            if paths.is_empty() {
                return None;
            }
            args.push(OsString::from("--properties"));
            args.push(OsString::from("--"));
            args.extend(paths.iter().map(|p| p.as_os_str().to_os_string()));
            Some((args, startup_id.clone()))
        }
    }
}

#[cfg(target_os = "linux")]
struct FileManager1Service {
    tx: mpsc::UnboundedSender<FileManager1Request>,
}

#[cfg(target_os = "linux")]
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager1Service {
    async fn show_folders(&self, uris: Vec<String>, startup_id: String) {
        let paths = decode_uri_list(&uris);
        let _ = self.tx.send(FileManager1Request::ShowFolders {
            paths,
            startup_id: normalize_startup_id(startup_id),
        });
    }

    async fn show_items(&self, uris: Vec<String>, startup_id: String) {
        let paths = decode_uri_list(&uris);
        let _ = self.tx.send(FileManager1Request::ShowItems {
            paths,
            startup_id: normalize_startup_id(startup_id),
        });
    }

    async fn show_item_properties(&self, uris: Vec<String>, startup_id: String) {
        let paths = decode_uri_list(&uris);
        let _ = self.tx.send(FileManager1Request::ShowItemProperties {
            paths,
            startup_id: normalize_startup_id(startup_id),
        });
    }

    #[zbus(property)]
    async fn open_windows_with_locations(&self) -> std::collections::HashMap<String, Vec<String>> {
        std::collections::HashMap::new()
    }

    #[zbus(property)]
    async fn open_locations(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Runs the `org.freedesktop.FileManager1` D-Bus service inside a live GUI window,
/// forwarding incoming *"Show in Folder"* requests over `tx`.
///
/// Requests the well-known name without `REPLACE_EXISTING` so a running headless
/// `quickfm --daemon-mode` service (or another desktop file manager) retains ownership.
#[cfg(target_os = "linux")]
pub async fn serve_file_manager1(
    tx: mpsc::UnboundedSender<FileManager1Request>,
) -> Result<zbus::Connection, String> {
    use zbus::fdo::{RequestNameFlags, RequestNameReply};

    let svc = FileManager1Service { tx };
    let conn = zbus::connection::Builder::session()
        .serve_at("/org/freedesktop/FileManager1", svc)
        .build()
        .await
        .map_err(|e| e.to_string())?;

    let flags = RequestNameFlags::ALLOW_REPLACEMENT | RequestNameFlags::DO_NOT_QUEUE;
    let reply = conn
        .request_name_with_flags("org.freedesktop.FileManager1", flags)
        .await
        .map_err(|e| e.to_string())?;

    match reply {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => Ok(conn),
        RequestNameReply::Exists | RequestNameReply::InQueue => {
            Err("org.freedesktop.FileManager1 is already owned".into())
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub async fn serve_file_manager1(
    _tx: mpsc::UnboundedSender<FileManager1Request>,
) -> Result<(), String> {
    Err("org.freedesktop.FileManager1 is Linux-only".into())
}

/// Runs the headless `org.freedesktop.FileManager1` D-Bus daemon (zero GUI overhead
/// when idle, matching `nautilus --gapplication-service`).
///
/// Desktop shells such as Ubuntu GNOME (`ubuntu-dock` and `ding`) auto-activate
/// `org.freedesktop.FileManager1` on login and screen unlock to probe its properties;
/// running headlessly prevents a QuickFM window from opening until an application
/// actually invokes `ShowFolders`, `ShowItems`, or `ShowItemProperties`.
#[cfg(target_os = "linux")]
pub async fn run_file_manager1_daemon(
    quickfm_bin: PathBuf,
    profile: Option<String>,
) -> Result<(), String> {
    use std::process::Stdio;
    use zbus::fdo::{RequestNameFlags, RequestNameReply};

    let (tx, mut rx) = mpsc::unbounded_channel::<FileManager1Request>();
    let svc = FileManager1Service { tx };
    let conn = zbus::connection::Builder::session()
        .serve_at("/org/freedesktop/FileManager1", svc)
        .build()
        .await
        .map_err(|e| e.to_string())?;

    // Claim ownership without ALLOW_REPLACEMENT so GUI windows opening later do not steal
    // the bus name from the persistent daemon, and duplicate daemons exit cleanly.
    let flags = RequestNameFlags::REPLACE_EXISTING | RequestNameFlags::DO_NOT_QUEUE;
    match conn
        .request_name_with_flags("org.freedesktop.FileManager1", flags)
        .await
    {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
        Ok(RequestNameReply::Exists | RequestNameReply::InQueue) | Err(zbus::Error::NameTaken) => {
            return Ok(());
        }
        Err(e) => return Err(e.to_string()),
    }

    while let Some(req) = rx.recv().await {
        if let Some(ipc_cmd) = build_fm1_ipc_command(&req) {
            let sock = ipc_socket_path(profile.as_deref());
            let forwarded =
                tokio::task::spawn_blocking(move || try_send_ipc_command(&sock, &ipc_cmd))
                    .await
                    .unwrap_or(false);
            if forwarded {
                continue;
            }
        }

        let Some((args, startup_id)) = build_fm1_spawn_args(&req, profile.as_deref()) else {
            continue;
        };

        let mut cmd = tokio::process::Command::new(&quickfm_bin);
        cmd.args(&args).stdin(Stdio::null());
        if let Some(token) = startup_id {
            cmd.env("XDG_ACTIVATION_TOKEN", &token)
                .env("DESKTOP_STARTUP_ID", &token);
        } else {
            cmd.env_remove("XDG_ACTIVATION_TOKEN")
                .env_remove("DESKTOP_STARTUP_ID");
        }

        if let Ok(mut child) = cmd.spawn() {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }

    drop(conn);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub async fn run_file_manager1_daemon(
    _quickfm_bin: PathBuf,
    _profile: Option<String>,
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
            "file:///home/alex/My%20File.txt".to_string(),
            "/tmp/plain.rs".to_string(),
        ];
        assert_eq!(
            decode_uri_list(&uris),
            vec![
                PathBuf::from("/home/alex/My File.txt"),
                PathBuf::from("/tmp/plain.rs"),
            ]
        );
    }

    #[test]
    fn matches_nfs_and_removable_mount_points_in_proc_mounts() {
        let sample = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n\
192.0.2.10:/ /home/alex/nas1 nfs4 rw,relatime 0 0\n\
/dev/sda2 /run/media/alex/My\\040Drive ntfs3 rw 0 0\n";

        assert!(path_matches_proc_mounts(
            std::path::Path::new("/home/alex/nas1"),
            sample
        ));
        assert!(path_matches_proc_mounts(
            std::path::Path::new("/home/alex/nas1/"),
            sample
        ));
        assert!(path_matches_proc_mounts(
            std::path::Path::new("/run/media/alex/My Drive"),
            sample
        ));
        assert!(!path_matches_proc_mounts(std::path::Path::new("/"), sample));
        assert!(!path_matches_proc_mounts(
            std::path::Path::new("/home/alex/Documents"),
            sample
        ));
    }

    #[test]
    fn builds_ipc_commands_and_spawn_args_for_file_manager1_requests() {
        let show_folders = FileManager1Request::ShowFolders {
            paths: vec![PathBuf::from("/tmp/Downloads"), PathBuf::from("trash:///")],
            startup_id: Some("tok-folder".into()),
        };
        assert_eq!(
            build_fm1_ipc_command(&show_folders),
            Some(IpcCommand::WithToken {
                token: "tok-folder".into(),
                command: Box::new(IpcCommand::OpenPaths(vec![
                    PathBuf::from("/tmp/Downloads"),
                    PathBuf::from("trash:///"),
                ])),
            })
        );
        assert_eq!(
            build_fm1_spawn_args(&show_folders, Some("work")),
            Some((
                vec![
                    OsString::from("--profile"),
                    OsString::from("work"),
                    OsString::from("--"),
                    OsString::from("/tmp/Downloads"),
                    OsString::from("trash:///"),
                ],
                Some("tok-folder".into()),
            ))
        );

        let show_items = FileManager1Request::ShowItems {
            paths: vec![PathBuf::from("/tmp/-weird-name.txt")],
            startup_id: None,
        };
        assert_eq!(
            build_fm1_ipc_command(&show_items),
            Some(IpcCommand::ShowItems(vec![PathBuf::from(
                "/tmp/-weird-name.txt"
            )]))
        );
        assert_eq!(
            build_fm1_spawn_args(&show_items, None),
            Some((
                vec![
                    OsString::from("--select"),
                    OsString::from("--"),
                    OsString::from("/tmp/-weird-name.txt"),
                ],
                None,
            ))
        );

        let show_props = FileManager1Request::ShowItemProperties {
            paths: vec![PathBuf::from("/tmp/report.pdf")],
            startup_id: Some("tok-props".into()),
        };
        assert_eq!(
            build_fm1_ipc_command(&show_props),
            Some(IpcCommand::WithToken {
                token: "tok-props".into(),
                command: Box::new(IpcCommand::ShowItemProperties(vec![PathBuf::from(
                    "/tmp/report.pdf"
                )])),
            })
        );
        assert_eq!(
            build_fm1_spawn_args(&show_props, None),
            Some((
                vec![
                    OsString::from("--properties"),
                    OsString::from("--"),
                    OsString::from("/tmp/report.pdf"),
                ],
                Some("tok-props".into()),
            ))
        );

        assert_eq!(
            build_fm1_ipc_command(&FileManager1Request::ShowItems {
                paths: Vec::new(),
                startup_id: None,
            }),
            None
        );
        assert_eq!(
            build_fm1_spawn_args(
                &FileManager1Request::ShowItemProperties {
                    paths: Vec::new(),
                    startup_id: None,
                },
                None
            ),
            None
        );
        assert_eq!(normalize_startup_id("   ".into()), None);
        assert_eq!(
            normalize_startup_id(" token-1 ".into()),
            Some("token-1".into())
        );
    }
}
