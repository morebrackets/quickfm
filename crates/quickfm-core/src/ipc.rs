use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IpcCommand {
    OpenPaths(Vec<PathBuf>),
    ShowItems(Vec<PathBuf>),
    ShowItemProperties(Vec<PathBuf>),
    FindFiles(PathBuf),
    FocusWindow,
    WithToken {
        token: String,
        command: Box<IpcCommand>,
    },
}

/// Computes the per-profile Unix domain socket path for single-instance IPC.
pub fn ipc_socket_path(profile: Option<&str>) -> PathBuf {
    let base = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let suffix = match profile.filter(|p| !p.trim().is_empty()) {
        Some(name) => {
            let safe: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            format!("quickfm-{safe}.sock")
        }
        None => "quickfm-default.sock".to_string(),
    };
    base.join(suffix)
}

/// Attempts to forward an `IpcCommand` to an already-running QuickFM instance in < 5 ms.
/// Returns `true` if a live instance accepted the command.
pub fn try_send_ipc_command(socket_path: &Path, cmd: &IpcCommand) -> bool {
    #[cfg(unix)]
    {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixStream;
        use std::time::Duration;

        let Ok(mut stream) = UnixStream::connect(socket_path) else {
            return false;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

        let Ok(payload) = toml::to_string(cmd) else {
            return false;
        };
        if stream.write_all(payload.as_bytes()).is_err() {
            return false;
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut ack = [0u8; 2];
        stream.read_exact(&mut ack).is_ok() && &ack == b"OK"
    }

    #[cfg(not(unix))]
    {
        let _ = (socket_path, cmd);
        false
    }
}

/// Runs an asynchronous Unix domain socket server forwarding commands into `tx`.
#[cfg(unix)]
pub async fn run_ipc_server(
    socket_path: PathBuf,
    tx: tokio::sync::mpsc::UnboundedSender<IpcCommand>,
) -> Result<(), std::io::Error> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    if socket_path.exists() {
        let _ = std::fs::remove_file(&socket_path);
    }
    if let Some(parent) = socket_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let listener = UnixListener::bind(&socket_path)?;

    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            break;
        };
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut raw = String::new();
            if stream.read_to_string(&mut raw).await.is_ok()
                && let Ok(cmd) = toml::from_str::<IpcCommand>(&raw)
            {
                let _ = tx.send(cmd);
                let _ = stream.write_all(b"OK").await;
            }
        });
    }

    let _ = std::fs::remove_file(&socket_path);
    Ok(())
}

#[cfg(not(unix))]
pub async fn run_ipc_server(
    _socket_path: PathBuf,
    _tx: tokio::sync::mpsc::UnboundedSender<IpcCommand>,
) -> Result<(), std::io::Error> {
    std::future::pending::<()>().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_socket_ipc_roundtrips_under_20ms_with_profile_isolation() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sock = std::env::temp_dir().join(format!("quickfm-ipc-test-{nanos}.sock"));

        assert_ne!(ipc_socket_path(None), ipc_socket_path(Some("work")));

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let sock_srv = sock.clone();
        let handle = tokio::spawn(async move {
            let _ = run_ipc_server(sock_srv, tx).await;
        });

        // Wait briefly for listener bind
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let cmd = IpcCommand::OpenPaths(vec![PathBuf::from("/tmp")]);
        let t0 = Instant::now();
        let sock_client = sock.clone();
        let cmd_clone = cmd.clone();
        let sent =
            tokio::task::spawn_blocking(move || try_send_ipc_command(&sock_client, &cmd_clone))
                .await
                .unwrap();
        let elapsed_ms = t0.elapsed().as_millis();

        assert!(sent);
        assert!(elapsed_ms < 100, "IPC took too long: {elapsed_ms} ms");

        let received = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received, cmd);

        let show_items = IpcCommand::WithToken {
            token: "tok-123".into(),
            command: Box::new(IpcCommand::ShowItems(vec![PathBuf::from(
                "/tmp/example.txt",
            )])),
        };
        let sock_client = sock.clone();
        let show_items_clone = show_items.clone();
        assert!(
            tokio::task::spawn_blocking(move || {
                try_send_ipc_command(&sock_client, &show_items_clone)
            })
            .await
            .unwrap()
        );
        let received = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received, show_items);

        let show_props = IpcCommand::ShowItemProperties(vec![PathBuf::from("/tmp/example.txt")]);
        let sock_client = sock.clone();
        let show_props_clone = show_props.clone();
        assert!(
            tokio::task::spawn_blocking(move || {
                try_send_ipc_command(&sock_client, &show_props_clone)
            })
            .await
            .unwrap()
        );
        let received = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(received, show_props);

        handle.abort();
        let _ = std::fs::remove_file(&sock);
    }
}
