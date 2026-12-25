use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardOp {
    Copy,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardPayload {
    pub op: ClipboardOp,
    pub paths: Vec<PathBuf>,
}

/// Encodes a filesystem path as a `file://` URI, preserving arbitrary raw bytes on Unix.
pub fn path_to_file_uri(path: &Path) -> String {
    #[cfg(unix)]
    let bytes: &[u8] = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes()
    };

    #[cfg(not(unix))]
    let owned = path.to_string_lossy().into_owned();
    #[cfg(not(unix))]
    let bytes: &[u8] = owned.as_bytes();

    let mut out = String::from("file://");
    for &b in bytes {
        if is_uri_path_unreserved(b) || b == b'/' {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0f));
        }
    }
    out
}

/// Decodes a `file://` URI back into a `PathBuf`, preserving arbitrary Unix bytes.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let trimmed = uri.trim();
    let rest = trimmed.strip_prefix("file://")?;
    // Handle `file://localhost/path` or `file:///path`
    let encoded_path = if let Some(after_local) = rest.strip_prefix("localhost/") {
        format!("/{after_local}")
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        return None;
    };

    let raw = percent_decode(encoded_path.as_bytes())?;

    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(OsString::from_vec(raw)))
    }

    #[cfg(not(unix))]
    {
        String::from_utf8(raw).ok().map(PathBuf::from)
    }
}

/// Formats `x-special/gnome-copied-files` payload (understood by Freedesktop file managers).
pub fn format_gnome_copied_files(payload: &ClipboardPayload) -> String {
    let verb = match payload.op {
        ClipboardOp::Copy => "copy",
        ClipboardOp::Cut => "cut",
    };
    let mut lines = Vec::with_capacity(payload.paths.len() + 1);
    lines.push(verb.to_string());
    for p in &payload.paths {
        lines.push(path_to_file_uri(p));
    }
    lines.join("\n")
}

/// Parses `x-special/gnome-copied-files` payload.
pub fn parse_gnome_copied_files(raw: &str) -> Option<ClipboardPayload> {
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next()?.trim();
    let op = match first {
        "copy" => ClipboardOp::Copy,
        "cut" => ClipboardOp::Cut,
        _ => return None,
    };

    let paths: Vec<PathBuf> = lines.filter_map(file_uri_to_path).collect();
    if paths.is_empty() {
        return None;
    }

    Some(ClipboardPayload { op, paths })
}

/// Formats RFC 2483 `text/uri-list` payload.
pub fn format_uri_list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| format!("{}\r\n", path_to_file_uri(p)))
        .collect()
}

/// Parses RFC 2483 `text/uri-list` payload (ignoring `#` comment lines).
pub fn parse_uri_list(raw: &str) -> Vec<PathBuf> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

/// Best-effort sync of file clipboard to the desktop clipboard (Freedesktop MIME + plain paths).
pub fn write_files_to_system_clipboard(payload: &ClipboardPayload) {
    let gnome_data = format_gnome_copied_files(payload);
    let plain_paths = payload
        .paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");

    // Attempt Linux MIME-typed clipboard first (Wayland wl-copy or X11 xclip).
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && pipe_to_cmd(
                "wl-copy",
                &["--type", "x-special/gnome-copied-files"],
                gnome_data.as_bytes(),
            )
        {
            return;
        }
        if std::env::var_os("DISPLAY").is_some()
            && pipe_to_cmd(
                "xclip",
                &[
                    "-selection",
                    "clipboard",
                    "-t",
                    "x-special/gnome-copied-files",
                ],
                gnome_data.as_bytes(),
            )
        {
            return;
        }
    }

    // Portable fallback via arboard (plain path list so external terminals/editors can paste).
    let _ = gnome_data;
    let _ = copy_text_to_system_clipboard(&plain_paths);
}

/// Best-effort read of file URIs from the desktop clipboard (supports copying from Dolphin/Nautilus/etc.).
pub fn read_files_from_system_clipboard() -> Option<ClipboardPayload> {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(raw) = read_from_cmd(
                "wl-paste",
                &["--no-newline", "--type", "x-special/gnome-copied-files"],
            ) && let Some(payload) = parse_gnome_copied_files(&raw)
            {
                return Some(payload);
            }
            if let Some(raw) =
                read_from_cmd("wl-paste", &["--no-newline", "--type", "text/uri-list"])
            {
                let paths = parse_uri_list(&raw);
                if !paths.is_empty() {
                    return Some(ClipboardPayload {
                        op: ClipboardOp::Copy,
                        paths,
                    });
                }
            }
        }
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(raw) = read_from_cmd(
                "xclip",
                &[
                    "-selection",
                    "clipboard",
                    "-o",
                    "-t",
                    "x-special/gnome-copied-files",
                ],
            ) && let Some(payload) = parse_gnome_copied_files(&raw)
            {
                return Some(payload);
            }
            if let Some(raw) = read_from_cmd(
                "xclip",
                &["-selection", "clipboard", "-o", "-t", "text/uri-list"],
            ) {
                let paths = parse_uri_list(&raw);
                if !paths.is_empty() {
                    return Some(ClipboardPayload {
                        op: ClipboardOp::Copy,
                        paths,
                    });
                }
            }
        }
    }

    None
}

/// Copies arbitrary text (e.g., file paths or checksums) to the system clipboard.
pub fn copy_text_to_system_clipboard(text: &str) -> Result<(), String> {
    if let Ok(mut cb) = arboard::Clipboard::new()
        && cb.set_text(text.to_string()).is_ok()
    {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && pipe_to_cmd("wl-copy", &[], text.as_bytes())
        {
            return Ok(());
        }
        if std::env::var_os("DISPLAY").is_some()
            && pipe_to_cmd("xclip", &["-selection", "clipboard"], text.as_bytes())
        {
            return Ok(());
        }
    }

    Err("Clipboard backend unavailable".to_string())
}

/// Reads plain text from the system clipboard (used e.g. for checksum verification).
pub fn read_text_from_system_clipboard() -> Option<String> {
    if let Ok(mut cb) = arboard::Clipboard::new()
        && let Ok(text) = cb.get_text()
    {
        return Some(text);
    }

    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && let Some(text) = read_from_cmd("wl-paste", &["--no-newline"])
        {
            return Some(text);
        }
        if std::env::var_os("DISPLAY").is_some()
            && let Some(text) = read_from_cmd("xclip", &["-selection", "clipboard", "-o"])
        {
            return Some(text);
        }
    }

    None
}

#[cfg(target_os = "linux")]
fn pipe_to_cmd(bin: &str, args: &[&str], data: &[u8]) -> bool {
    use std::io::Write;
    let Ok(mut child) = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(data);
    }
    // Note: wl-copy / xclip fork into background to serve selection, so wait returns quickly or succeeds.
    child.wait().is_ok_and(|s| s.success())
}

#[cfg(target_os = "linux")]
fn read_from_cmd(bin: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn is_uri_path_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b':' | b'@')
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_spaces_and_special_chars() {
        let path = PathBuf::from("/home/user/My Docs/report #1 (final) 100%.pdf");
        let uri = path_to_file_uri(&path);
        assert_eq!(
            uri,
            "file:///home/user/My%20Docs/report%20%231%20%28final%29%20100%25.pdf"
        );
        assert_eq!(file_uri_to_path(&uri), Some(path));
    }

    #[cfg(unix)]
    #[test]
    fn roundtrips_non_utf8_unix_path() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let raw = PathBuf::from(OsString::from_vec(b"/tmp/bad-\xff-name".to_vec()));
        let uri = path_to_file_uri(&raw);
        assert_eq!(uri, "file:///tmp/bad-%FF-name");
        assert_eq!(file_uri_to_path(&uri), Some(raw));
    }

    #[test]
    fn parses_gnome_copied_files_and_uri_list() {
        let payload = ClipboardPayload {
            op: ClipboardOp::Cut,
            paths: vec![
                PathBuf::from("/tmp/a file.txt"),
                PathBuf::from("/tmp/dir/b.rs"),
            ],
        };
        let encoded = format_gnome_copied_files(&payload);
        assert_eq!(parse_gnome_copied_files(&encoded), Some(payload.clone()));

        let uri_list = format!("# comment\r\n{}", format_uri_list(&payload.paths));
        assert_eq!(parse_uri_list(&uri_list), payload.paths);
    }
}
