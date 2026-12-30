use chrono::{DateTime, Utc};
use quickfm_core::{file_uri_to_path, path_to_file_uri};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_XBEL_ENTRIES: usize = 300;

/// Entry parsed from the Freedesktop `~/.local/share/recently-used.xbel` bookmark store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFileEntry {
    pub path: PathBuf,
    pub visited: Option<SystemTime>,
    pub mime_type: Option<String>,
}

/// Returns the standard Freedesktop `recently-used.xbel` path (`$XDG_DATA_HOME/recently-used.xbel`).
pub fn recently_used_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("recently-used.xbel"))
}

/// Parses XBEL XML contents into deduplicated local `RecentFileEntry` items ordered newest-first.
pub fn parse_recently_used_xbel(raw: &str) -> Vec<RecentFileEntry> {
    let mut entries = Vec::new();
    let mut pos = 0usize;

    while let Some(start_rel) = raw[pos..].find("<bookmark ") {
        let start = pos + start_rel;
        let Some(tag_end_rel) = raw[start..].find('>') else {
            break;
        };
        let tag_end = start + tag_end_rel;
        let open_tag = &raw[start..=tag_end];

        let block_end = if open_tag.ends_with("/>") {
            tag_end + 1
        } else if let Some(close_rel) = raw[tag_end + 1..].find("</bookmark>") {
            tag_end + 1 + close_rel + "</bookmark>".len()
        } else {
            tag_end + 1
        };
        let block = &raw[start..block_end];
        pos = block_end;

        let Some(href_raw) = extract_xml_attr(open_tag, "href") else {
            continue;
        };
        let href = xml_unescape(&href_raw);
        let Some(path) = file_uri_to_path(&href) else {
            continue;
        };

        let ts_str = extract_xml_attr(open_tag, "visited")
            .or_else(|| extract_xml_attr(open_tag, "modified"))
            .or_else(|| extract_xml_attr(open_tag, "added"));
        let visited = ts_str
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(SystemTime::from);

        let mime_type = block.find("mime:mime-type").and_then(|m_pos| {
            let rest = &block[m_pos..];
            let end = rest.find('>')?;
            extract_xml_attr(&rest[..=end], "type").map(|v| xml_unescape(&v))
        });

        entries.push(RecentFileEntry {
            path,
            visited,
            mime_type,
        });
    }

    // Newest first, deduplicating by path.
    entries.sort_by_key(|a| std::cmp::Reverse(a.visited));
    let mut seen = HashSet::with_capacity(entries.len());
    entries.retain(|e| seen.insert(e.path.clone()));
    entries
}

/// Loads up to `limit` existing local files from `~/.local/share/recently-used.xbel`.
pub fn load_recent_files(limit: usize) -> Vec<RecentFileEntry> {
    let Some(path) = recently_used_path() else {
        return Vec::new();
    };
    load_recent_files_from(&path, limit)
}

pub fn load_recent_files_from(xbel_path: &Path, limit: usize) -> Vec<RecentFileEntry> {
    let Ok(raw) = std::fs::read_to_string(xbel_path) else {
        return Vec::new();
    };
    parse_recently_used_xbel(&raw)
        .into_iter()
        .filter(|e| std::fs::symlink_metadata(&e.path).is_ok())
        .take(limit)
        .collect()
}

/// Records an opened file in `~/.local/share/recently-used.xbel` (shared with Nautilus/GTK/KDE).
pub fn record_recent_file(target: &Path, mime_type: &str) {
    let Some(xbel_path) = recently_used_path() else {
        return;
    };
    let _ = record_recent_file_in(&xbel_path, target, mime_type);
}

pub fn record_recent_file_in(
    xbel_path: &Path,
    target: &Path,
    mime_type: &str,
) -> std::io::Result<()> {
    if !target.is_absolute() {
        return Ok(());
    }
    let mut entries = std::fs::read_to_string(xbel_path)
        .map(|s| parse_recently_used_xbel(&s))
        .unwrap_or_default();

    entries.retain(|e| e.path != target);
    entries.insert(
        0,
        RecentFileEntry {
            path: target.to_path_buf(),
            visited: Some(SystemTime::now()),
            mime_type: Some(mime_type.to_string()),
        },
    );
    entries.truncate(MAX_XBEL_ENTRIES);
    write_xbel(xbel_path, &entries)
}

/// Removes a single path from `~/.local/share/recently-used.xbel`.
pub fn remove_recent_file(target: &Path) -> std::io::Result<()> {
    let Some(xbel_path) = recently_used_path() else {
        return Ok(());
    };
    remove_recent_file_in(&xbel_path, target)
}

pub fn remove_recent_file_in(xbel_path: &Path, target: &Path) -> std::io::Result<()> {
    let Ok(raw) = std::fs::read_to_string(xbel_path) else {
        return Ok(());
    };
    let mut entries = parse_recently_used_xbel(&raw);
    let before = entries.len();
    entries.retain(|e| e.path != target);
    if entries.len() != before {
        write_xbel(xbel_path, &entries)?;
    }
    Ok(())
}

/// Clears all entries from `~/.local/share/recently-used.xbel`.
pub fn clear_recent_files() -> std::io::Result<()> {
    let Some(xbel_path) = recently_used_path() else {
        return Ok(());
    };
    write_xbel(&xbel_path, &[])
}

fn write_xbel(xbel_path: &Path, entries: &[RecentFileEntry]) -> std::io::Result<()> {
    if let Some(parent) = xbel_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = String::with_capacity(entries.len() * 256 + 256);
    out.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <xbel version=\"1.0\"\n\
               xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n\
               xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\">\n",
    );

    for entry in entries {
        let uri = xml_escape(&path_to_file_uri(&entry.path));
        let ts = entry
            .visited
            .map(|t| {
                DateTime::<Utc>::from(t)
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string()
            })
            .unwrap_or_else(|| Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string());
        let mime = xml_escape(
            entry
                .mime_type
                .as_deref()
                .unwrap_or("application/octet-stream"),
        );

        out.push_str(&format!(
            "  <bookmark href=\"{uri}\" added=\"{ts}\" modified=\"{ts}\" visited=\"{ts}\">\n\
             \x20   <info>\n\
             \x20     <metadata owner=\"http://freedesktop.org\">\n\
             \x20       <mime:mime-type type=\"{mime}\"/>\n\
             \x20       <bookmark:applications>\n\
             \x20         <bookmark:application name=\"QuickFM\" exec=\"&apos;quickfm %u&apos;\" modified=\"{ts}\" count=\"1\"/>\n\
             \x20       </bookmark:applications>\n\
             \x20     </metadata>\n\
             \x20   </info>\n\
             \x20 </bookmark>\n"
        ));
    }
    out.push_str("</xbel>\n");

    let tmp = xbel_path.with_extension(format!("xbel.{}.tmp", std::process::id()));
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, xbel_path)?;
    Ok(())
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let double_pat = format!("{attr}=\"");
    if let Some(pos) = tag.find(&double_pat) {
        let rest = &tag[pos + double_pat.len()..];
        let end = rest.find('"')?;
        return Some(rest[..end].to_string());
    }
    let single_pat = format!("{attr}='");
    if let Some(pos) = tag.find(&single_pat) {
        let rest = &tag[pos + single_pat.len()..];
        let end = rest.find('\'')?;
        return Some(rest[..end].to_string());
    }
    None
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn parses_and_roundtrips_recently_used_xbel() {
        let sample = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">
  <bookmark href="file:///tmp/older%20doc.pdf" added="2025-01-01T10:00:00Z" modified="2025-01-01T10:00:00Z" visited="2025-01-01T10:00:00Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="application/pdf"/></metadata></info>
  </bookmark>
  <bookmark href="file:///tmp/rock%20&amp;%20roll.png" added="2026-05-01T12:00:00Z" modified="2026-05-01T12:00:00Z" visited="2026-05-01T12:00:00Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="image/png"/></metadata></info>
  </bookmark>
</xbel>"#;

        let parsed = parse_recently_used_xbel(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, PathBuf::from("/tmp/rock & roll.png"));
        assert_eq!(parsed[0].mime_type.as_deref(), Some("image/png"));
        assert_eq!(parsed[1].path, PathBuf::from("/tmp/older doc.pdf"));
        assert_eq!(parsed[1].mime_type.as_deref(), Some("application/pdf"));

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_xbel = std::env::temp_dir().join(format!("quickfm_recent_{nanos}.xbel"));
        record_recent_file_in(&tmp_xbel, Path::new("/tmp/a & b.txt"), "text/plain").unwrap();
        record_recent_file_in(&tmp_xbel, Path::new("/tmp/c.rs"), "text/rust").unwrap();

        let reread = parse_recently_used_xbel(&std::fs::read_to_string(&tmp_xbel).unwrap());
        assert_eq!(reread.len(), 2);
        assert_eq!(reread[0].path, PathBuf::from("/tmp/c.rs"));
        assert_eq!(reread[1].path, PathBuf::from("/tmp/a & b.txt"));

        remove_recent_file_in(&tmp_xbel, Path::new("/tmp/c.rs")).unwrap();
        let after_rm = parse_recently_used_xbel(&std::fs::read_to_string(&tmp_xbel).unwrap());
        assert_eq!(after_rm.len(), 1);
        assert_eq!(after_rm[0].path, PathBuf::from("/tmp/a & b.txt"));

        let _ = std::fs::remove_file(&tmp_xbel);
    }
}
