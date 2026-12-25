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
}
