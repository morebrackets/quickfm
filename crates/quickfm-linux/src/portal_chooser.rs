use quickfm_core::{glob_match, path_to_file_uri};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChooserMode {
    OpenFile,
    SaveFile,
    SaveFiles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ChooserFilter {
    pub name: String,
    #[serde(default)]
    pub globs: Vec<String>,
    #[serde(default)]
    pub mime_types: Vec<String>,
}

impl ChooserFilter {
    /// Returns true if a file with `name` / `mime` matches this filter.
    /// Directories always match so the user can browse into subfolders.
    pub fn matches(&self, name: &str, mime: &str, is_dir: bool) -> bool {
        if is_dir {
            return true;
        }
        if self.globs.is_empty() && self.mime_types.is_empty() {
            return true;
        }
        let lower_name = name.to_ascii_lowercase();
        for g in &self.globs {
            if g == "*" || g == "*.*" || glob_match(&g.to_ascii_lowercase(), &lower_name) {
                return true;
            }
        }
        let lower_mime = mime.to_ascii_lowercase();
        for m in &self.mime_types {
            let pat = m.to_ascii_lowercase();
            if pat == "*/*" || pat == lower_mime || glob_match(&pat, &lower_mime) {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooserRequest {
    pub mode: ChooserMode,
    pub title: String,
    #[serde(default)]
    pub accept_label: Option<String>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub directory: bool,
    #[serde(default)]
    pub current_folder: Option<PathBuf>,
    #[serde(default)]
    pub current_name: Option<String>,
    #[serde(default)]
    pub save_files: Vec<String>,
    #[serde(default)]
    pub filters: Vec<ChooserFilter>,
}

impl ChooserRequest {
    pub fn default_accept_label(&self) -> String {
        if let Some(custom) = &self.accept_label {
            let clean = custom.replace('_', "");
            if !clean.trim().is_empty() {
                return clean;
            }
        }
        match self.mode {
            ChooserMode::OpenFile if self.directory => "Select Folder".to_string(),
            ChooserMode::OpenFile => "Open".to_string(),
            ChooserMode::SaveFile => "Save".to_string(),
            ChooserMode::SaveFiles => "Save Here".to_string(),
        }
    }

    pub fn initial_directory(&self) -> PathBuf {
        if let Some(dir) = &self.current_folder
            && dir.is_dir()
        {
            return dir.clone();
        }
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooserResponse {
    pub accepted: bool,
    #[serde(default)]
    pub paths: Vec<PathBuf>,
}

impl ChooserResponse {
    pub fn cancelled() -> Self {
        Self {
            accepted: false,
            paths: Vec::new(),
        }
    }

    pub fn accepted(paths: Vec<PathBuf>) -> Self {
        Self {
            accepted: true,
            paths,
        }
    }

    pub fn to_file_uris(&self) -> Vec<String> {
        self.paths.iter().map(|p| path_to_file_uri(p)).collect()
    }
}

pub fn save_chooser_request(path: &Path, req: &ChooserRequest) -> Result<(), String> {
    let body = toml::to_string_pretty(req).map_err(|e| e.to_string())?;
    std::fs::write(path, body).map_err(|e| e.to_string())
}

pub fn load_chooser_request(path: &Path) -> Result<ChooserRequest, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&raw).map_err(|e| e.to_string())
}

pub fn save_chooser_response(path: &Path, resp: &ChooserResponse) -> Result<(), String> {
    let body = toml::to_string_pretty(resp).map_err(|e| e.to_string())?;
    std::fs::write(path, body).map_err(|e| e.to_string())
}

pub fn load_chooser_response(path: &Path) -> Result<ChooserResponse, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&raw).map_err(|e| e.to_string())
}

/// Decodes a NUL-terminated XDG FileChooser portal byte-array path into a `PathBuf`.
pub fn decode_portal_byte_path(raw: &[u8]) -> Option<PathBuf> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = &raw[..end];
    if slice.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(OsString::from_vec(slice.to_vec())))
    }
    #[cfg(not(unix))]
    {
        Some(PathBuf::from(String::from_utf8_lossy(slice).into_owned()))
    }
}

/// Runs the `org.freedesktop.impl.portal.desktop.quickfm` D-Bus service implementing
/// `org.freedesktop.impl.portal.FileChooser` (`OpenFile`, `SaveFile`, `SaveFiles`).
///
/// For each incoming portal dialog request, spawns `quickfm_bin --chooser` so the
/// background portal daemon remains tiny and multiple apps can open independent dialogs.
#[cfg(target_os = "linux")]
pub async fn run_file_chooser_portal_daemon(quickfm_bin: PathBuf) -> Result<(), String> {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::sync::{Mutex, oneshot};
    use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

    struct PortalRequestObject {
        cancel_tx: Mutex<Option<oneshot::Sender<()>>>,
    }

    #[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
    impl PortalRequestObject {
        async fn close(&self) {
            if let Some(tx) = self.cancel_tx.lock().await.take() {
                let _ = tx.send(());
            }
        }
    }

    struct QuickFmFileChooserPortal {
        quickfm_bin: PathBuf,
        seq: Arc<AtomicU64>,
    }

    impl QuickFmFileChooserPortal {
        async fn invoke_chooser(
            &self,
            conn: &zbus::Connection,
            handle: OwnedObjectPath,
            req: ChooserRequest,
        ) -> (u32, HashMap<String, OwnedVariant>) {
            let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
            let req_obj = PortalRequestObject {
                cancel_tx: Mutex::new(Some(cancel_tx)),
            };
            let handle_path: ObjectPath<'_> = handle.as_ref();
            let _ = conn.object_server().at(handle_path, req_obj).await;

            let id = self.seq.fetch_add(1, Ordering::Relaxed);
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir();
            let req_file = dir.join(format!("quickfm-portal-req-{id}-{ts}.toml"));
            let resp_file = dir.join(format!("quickfm-portal-resp-{id}-{ts}.toml"));

            let mut results: HashMap<String, OwnedVariant> = HashMap::new();
            let mut code = 1u32; // Cancelled by default

            if save_chooser_request(&req_file, &req).is_ok() {
                let child = tokio::process::Command::new(&self.quickfm_bin)
                    .arg("--chooser-request")
                    .arg(&req_file)
                    .arg("--chooser-response")
                    .arg(&resp_file)
                    .spawn();

                if let Ok(mut child) = child {
                    let exited_ok = tokio::select! {
                        status = child.wait() => status.is_ok(),
                        _ = &mut cancel_rx => {
                            let _ = child.kill().await;
                            false
                        }
                    };

                    if exited_ok
                        && let Ok(resp) = load_chooser_response(&resp_file)
                        && resp.accepted
                        && !resp.paths.is_empty()
                    {
                        let uris = resp.to_file_uris();
                        if let Ok(var) = OwnedVariant::try_from(Variant::from(uris)) {
                            results.insert("uris".to_string(), var);
                            code = 0;
                        }
                    }
                }
            }

            let _ = std::fs::remove_file(&req_file);
            let _ = std::fs::remove_file(&resp_file);
            let _ = conn
                .object_server()
                .remove::<PortalRequestObject, _>(handle.as_ref())
                .await;

            (code, results)
        }
    }

    fn opt_bool(opts: &HashMap<String, OwnedVariant>, key: &str) -> bool {
        opts.get(key)
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false)
    }

    fn opt_string(opts: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
        opts.get(key)
            .and_then(|v| <&str>::try_from(v).ok().map(ToString::to_string))
    }

    fn opt_path(opts: &HashMap<String, OwnedVariant>, key: &str) -> Option<PathBuf> {
        let val = opts.get(key)?;
        if let Ok(bytes) = Vec::<u8>::try_from(val.clone()) {
            return decode_portal_byte_path(&bytes);
        }
        if let Ok(s) = <&str>::try_from(val) {
            return (!s.is_empty()).then(|| PathBuf::from(s));
        }
        None
    }

    fn opt_filters(opts: &HashMap<String, OwnedVariant>) -> Vec<ChooserFilter> {
        let Some(val) = opts.get("filters") else {
            return Vec::new();
        };
        let Ok(raw) = Vec::<(String, Vec<(u32, String)>)>::try_from(val.clone()) else {
            return Vec::new();
        };
        raw.into_iter()
            .map(|(name, rules)| {
                let mut globs = Vec::new();
                let mut mime_types = Vec::new();
                for (kind, pattern) in rules {
                    if kind == 0 {
                        globs.push(pattern);
                    } else if kind == 1 {
                        mime_types.push(pattern);
                    }
                }
                ChooserFilter {
                    name,
                    globs,
                    mime_types,
                }
            })
            .collect()
    }

    fn opt_save_files(opts: &HashMap<String, OwnedVariant>) -> Vec<String> {
        let Some(val) = opts.get("files") else {
            return Vec::new();
        };
        let Ok(raw) = Vec::<Vec<u8>>::try_from(val.clone()) else {
            return Vec::new();
        };
        raw.into_iter()
            .filter_map(|b| decode_portal_byte_path(&b).map(|p| p.to_string_lossy().into_owned()))
            .collect()
    }

    #[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
    impl QuickFmFileChooserPortal {
        async fn open_file(
            &self,
            #[zbus(connection)] conn: &zbus::Connection,
            handle: OwnedObjectPath,
            _app_id: String,
            _parent_window: String,
            title: String,
            options: HashMap<String, OwnedVariant>,
        ) -> (u32, HashMap<String, OwnedVariant>) {
            let req = ChooserRequest {
                mode: ChooserMode::OpenFile,
                title: if title.trim().is_empty() {
                    "Open File".to_string()
                } else {
                    title
                },
                accept_label: opt_string(&options, "accept_label"),
                multiple: opt_bool(&options, "multiple"),
                directory: opt_bool(&options, "directory"),
                current_folder: opt_path(&options, "current_folder"),
                current_name: None,
                save_files: Vec::new(),
                filters: opt_filters(&options),
            };
            self.invoke_chooser(conn, handle, req).await
        }

        async fn save_file(
            &self,
            #[zbus(connection)] conn: &zbus::Connection,
            handle: OwnedObjectPath,
            _app_id: String,
            _parent_window: String,
            title: String,
            options: HashMap<String, OwnedVariant>,
        ) -> (u32, HashMap<String, OwnedVariant>) {
            let current_file = opt_path(&options, "current_file");
            let current_folder = opt_path(&options, "current_folder").or_else(|| {
                current_file
                    .as_deref()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            });
            let current_name = opt_string(&options, "current_name").or_else(|| {
                current_file
                    .as_deref()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            });

            let req = ChooserRequest {
                mode: ChooserMode::SaveFile,
                title: if title.trim().is_empty() {
                    "Save File".to_string()
                } else {
                    title
                },
                accept_label: opt_string(&options, "accept_label"),
                multiple: false,
                directory: false,
                current_folder,
                current_name,
                save_files: Vec::new(),
                filters: opt_filters(&options),
            };
            self.invoke_chooser(conn, handle, req).await
        }

        async fn save_files(
            &self,
            #[zbus(connection)] conn: &zbus::Connection,
            handle: OwnedObjectPath,
            _app_id: String,
            _parent_window: String,
            title: String,
            options: HashMap<String, OwnedVariant>,
        ) -> (u32, HashMap<String, OwnedVariant>) {
            let req = ChooserRequest {
                mode: ChooserMode::SaveFiles,
                title: if title.trim().is_empty() {
                    "Save Files".to_string()
                } else {
                    title
                },
                accept_label: opt_string(&options, "accept_label"),
                multiple: false,
                directory: true,
                current_folder: opt_path(&options, "current_folder"),
                current_name: None,
                save_files: opt_save_files(&options),
                filters: Vec::new(),
            };
            self.invoke_chooser(conn, handle, req).await
        }
    }

    let portal = QuickFmFileChooserPortal {
        quickfm_bin,
        seq: Arc::new(AtomicU64::new(1)),
    };

    let conn = zbus::connection::Builder::session()
        .serve_at("/org/freedesktop/portal/desktop", portal)
        .build()
        .await
        .map_err(|e| e.to_string())?;

    conn.request_name("org.freedesktop.impl.portal.desktop.quickfm")
        .await
        .map_err(|e| e.to_string())?;

    // Keep the portal backend alive serving incoming Open/Save dialog requests.
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub async fn run_file_chooser_portal_daemon(_quickfm_bin: PathBuf) -> Result<(), String> {
    Err("XDG FileChooser portal backend is Linux-only".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn decodes_nul_terminated_portal_paths() {
        assert_eq!(
            decode_portal_byte_path(b"/home/ninja/Downloads\0"),
            Some(PathBuf::from("/home/ninja/Downloads"))
        );
        assert_eq!(decode_portal_byte_path(b"\0"), None);
    }

    #[test]
    fn matches_glob_and_mime_filters_while_keeping_directories_visible() {
        let filter = ChooserFilter {
            name: "Images".into(),
            globs: vec!["*.png".into(), "*.jpg".into()],
            mime_types: vec!["image/webp".into()],
        };
        assert!(filter.matches("Subfolder", "inode/directory", true));
        assert!(filter.matches("photo.PNG", "image/png", false));
        assert!(filter.matches("banner.webp", "image/webp", false));
        assert!(!filter.matches("notes.pdf", "application/pdf", false));
    }

    #[test]
    fn roundtrips_chooser_request_and_response_toml() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let req_path = std::env::temp_dir().join(format!("quickfm-req-{nanos}.toml"));
        let resp_path = std::env::temp_dir().join(format!("quickfm-resp-{nanos}.toml"));

        let req = ChooserRequest {
            mode: ChooserMode::SaveFile,
            title: "Save Screenshot".into(),
            accept_label: Some("_Save".into()),
            multiple: false,
            directory: false,
            current_folder: Some(PathBuf::from("/tmp")),
            current_name: Some("capture.png".into()),
            save_files: Vec::new(),
            filters: vec![ChooserFilter {
                name: "PNG Images".into(),
                globs: vec!["*.png".into()],
                mime_types: vec!["image/png".into()],
            }],
        };
        assert_eq!(req.default_accept_label(), "Save");
        save_chooser_request(&req_path, &req).unwrap();
        assert_eq!(load_chooser_request(&req_path).unwrap(), req);

        let resp = ChooserResponse::accepted(vec![PathBuf::from("/tmp/capture.png")]);
        save_chooser_response(&resp_path, &resp).unwrap();
        let loaded = load_chooser_response(&resp_path).unwrap();
        assert_eq!(loaded, resp);
        assert_eq!(loaded.to_file_uris(), vec!["file:///tmp/capture.png"]);

        let _ = std::fs::remove_file(&req_path);
        let _ = std::fs::remove_file(&resp_path);
    }
}
