use quickfm_core::{file_uri_to_path, path_to_file_uri};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub name: String,
    pub path: PathBuf,
}

/// Returns the standard shared GTK 3 / Freedesktop bookmarks file path.
pub fn gtk_bookmarks_path() -> Option<PathBuf> {
    dirs::config_dir().map(|c| c.join("gtk-3.0/bookmarks"))
}

pub fn load_gtk_bookmarks() -> Vec<Bookmark> {
    let Some(path) = gtk_bookmarks_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_gtk_bookmarks(&raw)
}

pub fn parse_gtk_bookmarks(raw: &str) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (uri, custom_label) = match trimmed.split_once(char::is_whitespace) {
            Some((u, rest)) => (u, Some(rest.trim()).filter(|s| !s.is_empty())),
            None => (trimmed, None),
        };
        let Some(path) = file_uri_to_path(uri) else {
            continue;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        let name = custom_label
            .map(ToString::to_string)
            .or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty())
            })
            .unwrap_or_else(|| path.display().to_string());

        out.push(Bookmark { name, path });
    }

    out
}

pub fn format_gtk_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut out = String::new();
    for b in bookmarks {
        let uri = path_to_file_uri(&b.path);
        let default_name = b
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if b.name != default_name && !b.name.is_empty() {
            out.push_str(&format!("{uri} {}\n", b.name));
        } else {
            out.push_str(&format!("{uri}\n"));
        }
    }
    out
}

pub fn save_gtk_bookmarks(bookmarks: &[Bookmark]) -> Result<(), std::io::Error> {
    let Some(path) = gtk_bookmarks_path() else {
        return Ok(());
    };
    save_gtk_bookmarks_to(&path, bookmarks)
}

pub fn save_gtk_bookmarks_to(path: &Path, bookmarks: &[Bookmark]) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, format_gtk_bookmarks(bookmarks))
}

/// Adds `dir` to the bookmark list if not already present. Returns `true` if added.
pub fn toggle_bookmark(bookmarks: &mut Vec<Bookmark>, dir: &Path) -> bool {
    if let Some(pos) = bookmarks.iter().position(|b| b.path == dir) {
        bookmarks.remove(pos);
        false
    } else {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| dir.display().to_string());
        bookmarks.push(Bookmark {
            name,
            path: dir.to_path_buf(),
        });
        true
    }
}

/// Renames an existing bookmark matching `dir` (falls back to the folder name if blank).
/// Returns `true` if a matching bookmark was updated.
pub fn rename_bookmark(bookmarks: &mut [Bookmark], dir: &Path, new_name: &str) -> bool {
    let Some(bm) = bookmarks.iter_mut().find(|b| b.path == dir) else {
        return false;
    };
    let trimmed = new_name.trim();
    bm.name = if trimmed.is_empty() {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| dir.display().to_string())
    } else {
        trimmed.to_string()
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_gtk_bookmarks() {
        let sample = "\
file:///home/ninja/Projects
file:///home/ninja/My%20Docs Work Docs
file:///tmp/data
";
        let list = parse_gtk_bookmarks(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name, "Projects");
        assert_eq!(list[1].name, "Work Docs");
        assert_eq!(list[1].path, PathBuf::from("/home/ninja/My Docs"));

        let serialized = format_gtk_bookmarks(&list);
        assert_eq!(parse_gtk_bookmarks(&serialized), list);
    }

    #[test]
    fn toggle_adds_and_removes_bookmark() {
        let mut list = Vec::new();
        assert!(toggle_bookmark(&mut list, Path::new("/tmp/foo")));
        assert_eq!(list.len(), 1);
        assert!(rename_bookmark(&mut list, Path::new("/tmp/foo"), "My Foo"));
        assert_eq!(list[0].name, "My Foo");
        assert!(!toggle_bookmark(&mut list, Path::new("/tmp/foo")));
        assert!(list.is_empty());
    }
}
