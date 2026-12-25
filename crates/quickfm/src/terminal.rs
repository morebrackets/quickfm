use std::path::Path;

/// Feature-gated embedded PTY terminal drawer (`--features terminal`).
/// In default minimal builds this compiles down to a zero-overhead stub.
#[cfg(feature = "terminal")]
pub struct EmbeddedTerminal {
    writer: Box<dyn std::io::Write + Send>,
    pub output_buf: String,
    pub input_line: String,
    output_rx: std::sync::mpsc::Receiver<String>,
}

#[cfg(feature = "terminal")]
impl EmbeddedTerminal {
    pub fn spawn(cwd: &Path) -> Result<Self, String> {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        use std::io::Read;

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 16,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let mut cmd = CommandBuilder::new(shell);
        cmd.cwd(cwd);
        let _child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;

        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("quickfm-pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let chunk = strip_ansi(&String::from_utf8_lossy(&buf[..n]));
                    if tx.send(chunk).is_err() {
                        break;
                    }
                }
            })
            .ok();

        Ok(Self {
            writer,
            output_buf: String::new(),
            input_line: String::new(),
            output_rx: rx,
        })
    }

    pub fn poll_output(&mut self) {
        while let Ok(chunk) = self.output_rx.try_recv() {
            self.output_buf.push_str(&chunk);
            if self.output_buf.len() > 32_768 {
                let trim = self.output_buf.len() - 16_384;
                self.output_buf.drain(..trim);
            }
        }
    }

    pub fn send_command(&mut self, cmd: &str) {
        let _ = writeln!(self.writer, "{cmd}");
        let _ = self.writer.flush();
    }

    pub fn sync_cwd(&mut self, dir: &Path) {
        let escaped = dir.display().to_string().replace('\'', "'\\''");
        self.send_command(&format!("cd '{escaped}'"));
    }
}

#[cfg(feature = "terminal")]
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                let _ = chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(not(feature = "terminal"))]
pub struct EmbeddedTerminal {
    pub output_buf: String,
    pub input_line: String,
}

#[cfg(not(feature = "terminal"))]
impl EmbeddedTerminal {
    pub fn spawn(_cwd: &Path) -> Result<Self, String> {
        Err("Rebuild QuickFM with `--features terminal` to enable the embedded PTY drawer".into())
    }

    pub fn poll_output(&mut self) {}
    pub fn send_command(&mut self, _cmd: &str) {}
    pub fn sync_cwd(&mut self, _dir: &Path) {}
}
