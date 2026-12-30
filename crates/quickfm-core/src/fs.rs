use crate::entry::{AccessLevel, EntryKind, FileEntry};
use crate::error::CoreError;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub entries: Vec<FileEntry>,
    pub hidden_count: usize,
}

/// Expands a leading `~` or `~/` using the current user's home directory.
pub fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Asynchronously lists a directory without blocking the caller's thread.
pub async fn list_directory(
    path: PathBuf,
    show_hidden: bool,
) -> Result<DirectoryListing, CoreError> {
    list_directory_filtered(path, show_hidden, true).await
}

/// Asynchronously lists a directory with hidden and backup (`~`) visibility controls.
pub async fn list_directory_filtered(
    path: PathBuf,
    show_hidden: bool,
    show_backup: bool,
) -> Result<DirectoryListing, CoreError> {
    tokio::task::spawn_blocking(move || {
        list_directory_sync_filtered(&path, show_hidden, show_backup)
    })
    .await
    .map_err(|err| CoreError::TaskJoin(err.to_string()))?
}

/// Synchronously reads directory entries with symlink-safe metadata lookup.
pub fn list_directory_sync(path: &Path, show_hidden: bool) -> Result<DirectoryListing, CoreError> {
    list_directory_sync_filtered(path, show_hidden, true)
}

/// Synchronously reads directory entries with hidden & backup filters.
pub fn list_directory_sync_filtered(
    path: &Path,
    show_hidden: bool,
    show_backup: bool,
) -> Result<DirectoryListing, CoreError> {
    if !path.is_dir() {
        return Err(CoreError::NotADirectory(path.to_path_buf()));
    }

    let read_dir = std::fs::read_dir(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let mut entries = Vec::new();
    let mut hidden_count = 0usize;

    for dir_entry in read_dir {
        let Ok(dir_entry) = dir_entry else {
            continue;
        };

        let entry_path = dir_entry.path();
        let name = dir_entry.file_name().to_string_lossy().into_owned();
        let is_hidden = is_hidden_name(&name);
        let is_backup = name.ends_with('~');

        if is_hidden {
            hidden_count += 1;
            if !show_hidden {
                continue;
            }
        }
        if is_backup && !show_backup {
            hidden_count += 1;
            continue;
        }

        // Use DirEntry::file_type() and DirEntry::metadata() which leverage fstatat/d_type
        // on Unix for faster 100k-entry directory scans.
        let file_type = dir_entry.file_type().ok();
        let sym_meta = dir_entry.metadata().ok();
        let is_symlink = file_type.as_ref().is_some_and(|ft| ft.is_symlink())
            || sym_meta
                .as_ref()
                .is_some_and(|m| m.file_type().is_symlink());
        let symlink_target = if is_symlink {
            std::fs::read_link(&entry_path).ok()
        } else {
            None
        };

        // Resolve target metadata when possible so symlinks to directories behave naturally.
        let target_meta = if is_symlink {
            std::fs::metadata(&entry_path).ok()
        } else {
            None
        };

        let effective_meta = target_meta.as_ref().or(sym_meta.as_ref());

        let (kind, is_dir_target) = if is_symlink {
            (
                EntryKind::Symlink,
                target_meta.as_ref().is_some_and(|m| m.is_dir()),
            )
        } else if file_type.as_ref().is_some_and(|ft| ft.is_dir()) {
            (EntryKind::Directory, true)
        } else if file_type.as_ref().is_some_and(|ft| ft.is_file()) {
            (EntryKind::File, false)
        } else {
            (EntryKind::Other, false)
        };

        let size = effective_meta.map(|m| m.len()).unwrap_or(0);
        let modified = effective_meta.and_then(|m| m.modified().ok());
        let created = effective_meta.and_then(|m| m.created().ok());
        let (mode, owner) = extract_unix_meta(effective_meta);
        let access = classify_metadata_access(
            effective_meta,
            kind == EntryKind::Directory || is_dir_target,
        );

        entries.push(FileEntry {
            name,
            path: entry_path,
            kind,
            is_dir_target,
            size,
            modified,
            created,
            is_hidden,
            is_backup,
            is_symlink,
            symlink_target,
            mode,
            owner,
            mime_type: None,
            access,
        });
    }

    Ok(DirectoryListing {
        path: path.to_path_buf(),
        entries,
        hidden_count,
    })
}

/// Builds a `FileEntry` directly from a standalone filesystem path (used by Recent/Starred views).
pub fn entry_from_path_sync(path: &Path) -> Option<FileEntry> {
    let sym_meta = std::fs::symlink_metadata(path).ok()?;
    let is_symlink = sym_meta.file_type().is_symlink();
    let symlink_target = if is_symlink {
        std::fs::read_link(path).ok()
    } else {
        None
    };
    let target_meta = if is_symlink {
        std::fs::metadata(path).ok()
    } else {
        None
    };
    let effective_meta = target_meta.as_ref().unwrap_or(&sym_meta);

    let (kind, is_dir_target) = if is_symlink {
        (
            EntryKind::Symlink,
            target_meta.as_ref().is_some_and(|m| m.is_dir()),
        )
    } else if sym_meta.is_dir() {
        (EntryKind::Directory, true)
    } else if sym_meta.is_file() {
        (EntryKind::File, false)
    } else {
        (EntryKind::Other, false)
    };

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string());
    let is_hidden = is_hidden_name(&name);
    let is_backup = name.ends_with('~');
    let size = effective_meta.len();
    let modified = effective_meta.modified().ok();
    let created = effective_meta.created().ok();
    let (mode, owner) = extract_unix_meta(Some(effective_meta));
    let access = classify_metadata_access(
        Some(effective_meta),
        kind == EntryKind::Directory || is_dir_target,
    );

    Some(FileEntry {
        name,
        path: path.to_path_buf(),
        kind,
        is_dir_target,
        size,
        modified,
        created,
        is_hidden,
        is_backup,
        is_symlink,
        symlink_target,
        mode,
        owner,
        mime_type: None,
        access,
    })
}

fn extract_unix_meta(meta: Option<&std::fs::Metadata>) -> (Option<u32>, Option<String>) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(m) = meta {
            return (Some(m.mode() & 0o7777), Some(m.uid().to_string()));
        }
    }
    let _ = meta;
    (None, None)
}

/// Evaluates effective Unix access (`Full`, `ReadOnly`, or `NoAccess`) using mode bits,
/// owner UID/GID, and the current user's effective UID & supplementary groups.
pub fn classify_unix_access(
    mode: u32,
    file_uid: u32,
    file_gid: u32,
    is_dir: bool,
    euid: u32,
    gids: &[u32],
) -> AccessLevel {
    if euid == 0 {
        return AccessLevel::Full;
    }

    let bits = if file_uid == euid {
        (mode >> 6) & 0o7
    } else if gids.contains(&file_gid) {
        (mode >> 3) & 0o7
    } else {
        mode & 0o7
    };

    if is_dir {
        if (bits & 0o5) != 0o5 {
            AccessLevel::NoAccess
        } else if (bits & 0o2) == 0 {
            AccessLevel::ReadOnly
        } else {
            AccessLevel::Full
        }
    } else if (bits & 0o4) == 0 {
        AccessLevel::NoAccess
    } else if (bits & 0o2) == 0 {
        AccessLevel::ReadOnly
    } else {
        AccessLevel::Full
    }
}

/// Classifies effective access for a local `Metadata` without issuing any extra syscalls.
pub fn classify_metadata_access(meta: Option<&std::fs::Metadata>, is_dir: bool) -> AccessLevel {
    let Some(m) = meta else {
        return AccessLevel::Full;
    };

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some((euid, gids)) = process_linux_credentials() {
            return classify_unix_access(m.mode(), m.uid(), m.gid(), is_dir, *euid, gids);
        }
    }

    let _ = is_dir;
    if m.permissions().readonly() {
        AccessLevel::ReadOnly
    } else {
        AccessLevel::Full
    }
}

#[cfg(target_os = "linux")]
fn process_linux_credentials() -> Option<&'static (u32, Vec<u32>)> {
    static CREDS: OnceLock<Option<(u32, Vec<u32>)>> = OnceLock::new();
    CREDS
        .get_or_init(|| {
            let status = std::fs::read_to_string("/proc/self/status").ok()?;
            let mut euid: Option<u32> = None;
            let mut gids = Vec::new();
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    // Format: real effective saved fs
                    euid = rest.split_whitespace().nth(1).and_then(|s| s.parse().ok());
                } else if let Some(rest) = line.strip_prefix("Gid:") {
                    if let Some(egid) = rest.split_whitespace().nth(1).and_then(|s| s.parse().ok())
                        && !gids.contains(&egid)
                    {
                        gids.push(egid);
                    }
                } else if let Some(rest) = line.strip_prefix("Groups:") {
                    for token in rest.split_whitespace() {
                        if let Ok(g) = token.parse::<u32>()
                            && !gids.contains(&g)
                        {
                            gids.push(g);
                        }
                    }
                }
            }
            Some((euid?, gids))
        })
        .as_ref()
}

/// Returns `true` when the current process is running with effective UID 0 (root).
/// Cached after the first check on Linux via `OnceLock`.
pub fn is_running_as_root() -> bool {
    #[cfg(target_os = "linux")]
    {
        process_linux_credentials().is_some_and(|(euid, _)| *euid == 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::var("EUID").ok().as_deref() == Some("0")
    }
}

fn sanitize_desktop_value(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect::<String>()
        .trim()
        .to_string()
}

/// Formats a Freedesktop `.desktop` application launcher file.
pub fn format_desktop_launcher(
    name: &str,
    exec: &str,
    comment: &str,
    icon: &str,
    categories: &str,
    terminal: bool,
) -> String {
    let clean_name = sanitize_desktop_value(name);
    let clean_exec = sanitize_desktop_value(exec);
    let clean_comment = sanitize_desktop_value(comment);
    let clean_icon = sanitize_desktop_value(icon);
    let clean_cats = sanitize_desktop_value(categories);

    let mut out = String::from("[Desktop Entry]\nType=Application\nVersion=1.0\n");
    out.push_str(&format!("Name={clean_name}\n"));
    out.push_str(&format!("Exec={clean_exec}\n"));
    if !clean_comment.is_empty() {
        out.push_str(&format!("Comment={clean_comment}\n"));
    }
    if !clean_icon.is_empty() {
        out.push_str(&format!("Icon={clean_icon}\n"));
    }
    if !clean_cats.is_empty() {
        let with_semi = if clean_cats.ends_with(';') {
            clean_cats
        } else {
            format!("{clean_cats};")
        };
        out.push_str(&format!("Categories={with_semi}\n"));
    }
    out.push_str(&format!(
        "Terminal={}\n",
        if terminal { "true" } else { "false" }
    ));
    out
}

/// Creates an executable `.desktop` launcher file inside `dir`.
#[allow(clippy::too_many_arguments)]
pub fn create_desktop_launcher(
    dir: &Path,
    name: &str,
    exec: &str,
    comment: &str,
    icon: &str,
    categories: &str,
    terminal: bool,
) -> Result<PathBuf, CoreError> {
    let clean_name = sanitize_desktop_value(name);
    let clean_exec = sanitize_desktop_value(exec);
    if clean_name.is_empty() {
        return Err(CoreError::InvalidName(
            "Launcher name cannot be empty".into(),
        ));
    }
    if clean_exec.is_empty() {
        return Err(CoreError::InvalidName(
            "Command (Exec) cannot be empty".into(),
        ));
    }

    let safe_stem: String = clean_name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == '\0' {
                '-'
            } else {
                c
            }
        })
        .collect();
    let filename = if safe_stem.to_ascii_lowercase().ends_with(".desktop") {
        safe_stem
    } else {
        format!("{safe_stem}.desktop")
    };
    validate_entry_name(&filename)?;

    let target = dir.join(&filename);
    if target.exists() {
        return Err(CoreError::AlreadyExists(target));
    }

    let body = format_desktop_launcher(
        &clean_name,
        &clean_exec,
        comment,
        icon,
        categories,
        terminal,
    );
    std::fs::write(&target, body).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
    }

    Ok(target)
}

pub fn create_directory(parent: &Path, name: &str) -> Result<PathBuf, CoreError> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(CoreError::AlreadyExists(target));
    }
    std::fs::create_dir(&target).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(target)
}

pub fn create_empty_file(parent: &Path, name: &str) -> Result<PathBuf, CoreError> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(CoreError::AlreadyExists(target));
    }
    std::fs::File::create(&target).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(target)
}

pub fn create_from_template(
    parent: &Path,
    name: &str,
    template: &Path,
) -> Result<PathBuf, CoreError> {
    validate_entry_name(name)?;
    let target = parent.join(name);
    if target.exists() {
        return Err(CoreError::AlreadyExists(target));
    }
    std::fs::copy(template, &target).map_err(|source| CoreError::Io {
        path: target.clone(),
        source,
    })?;
    Ok(target)
}

pub fn create_symlink(target: &Path, link_path: &Path) -> Result<(), CoreError> {
    if std::fs::symlink_metadata(link_path).is_ok() {
        return Err(CoreError::AlreadyExists(link_path.to_path_buf()));
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link_path).map_err(|source| CoreError::Io {
            path: link_path.to_path_buf(),
            source,
        })
    }
    #[cfg(windows)]
    {
        let res = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link_path)
        } else {
            std::os::windows::fs::symlink_file(target, link_path)
        };
        res.map_err(|source| CoreError::Io {
            path: link_path.to_path_buf(),
            source,
        })
    }
}

pub fn rename_entry(from: &Path, new_name: &str) -> Result<PathBuf, CoreError> {
    validate_entry_name(new_name)?;
    let parent = from
        .parent()
        .ok_or_else(|| CoreError::InvalidName(from.display().to_string()))?;
    let to = parent.join(new_name);
    if to == from {
        return Ok(to);
    }
    if std::fs::symlink_metadata(&to).is_ok() {
        return Err(CoreError::AlreadyExists(to));
    }
    std::fs::rename(from, &to).map_err(|source| CoreError::Io {
        path: from.to_path_buf(),
        source,
    })?;
    Ok(to)
}

pub fn delete_entry(path: &Path) -> Result<(), CoreError> {
    let meta = std::fs::symlink_metadata(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    if meta.file_type().is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Computes the character range `[0..end]` of the filename stem before its extension
/// for smart inline rename pre-selection (handles directories, dotfiles, and compound
/// extensions such as `.tar.gz`, `.tar.zst`, `.tar.xz`, `.tar.bz2`).
pub fn filename_stem_range(name: &str, is_dir: bool) -> (usize, usize) {
    let total_chars = name.chars().count();
    if is_dir || total_chars == 0 {
        return (0, total_chars);
    }

    // Compound archive extensions
    let lower = name.to_lowercase();
    for compound in [".tar.gz", ".tar.zst", ".tar.xz", ".tar.bz2", ".tar.lz4"] {
        if lower.ends_with(compound) && name.len() > compound.len() {
            let prefix_len = name.len() - compound.len();
            if prefix_len > 0 && !(prefix_len == 1 && name.starts_with('.')) {
                let char_end = name[..prefix_len].chars().count();
                return (0, char_end);
            }
        }
    }

    // Leading dot alone (e.g. ".bashrc") is not an extension.
    if let Some(dot_byte) = name.rfind('.')
        && dot_byte > 0
    {
        return (0, name[..dot_byte].chars().count());
    }

    (0, total_chars)
}

/// Walks up `path.ancestors()` to find the nearest existing directory,
/// falling back to the user's home directory or filesystem root.
pub fn nearest_existing_ancestor(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if !ancestor.as_os_str().is_empty() && ancestor.is_dir() {
            return ancestor.to_path_buf();
        }
    }
    dirs::home_dir()
        .filter(|h| h.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Generates a non-colliding sibling path like `file (1).txt`, `file (2).txt`, preserving extensions.
pub fn unique_auto_rename_path(dest: &Path) -> PathBuf {
    let parent = dest.parent().unwrap_or_else(|| Path::new(""));
    let file_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_string());

    let is_dir = std::fs::symlink_metadata(dest).is_ok_and(|m| m.is_dir());
    let (_, stem_chars) = filename_stem_range(&file_name, is_dir);
    let stem: String = file_name.chars().take(stem_chars).collect();
    let ext: String = file_name.chars().skip(stem_chars).collect();

    for n in 1..10_000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }

    parent.join(format!("{stem} (copy){ext}"))
}

/// Returns candidate path completions for the editable location bar's Tab auto-complete.
pub fn complete_path_prefix(raw: &str) -> Vec<PathBuf> {
    let expanded = expand_user_path(raw);
    let raw_str = raw.trim();
    let (dir, prefix) = if raw_str.ends_with('/')
        || expanded.is_dir() && raw_str.ends_with(std::path::MAIN_SEPARATOR)
    {
        (expanded, String::new())
    } else {
        let dir = expanded
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"));
        let prefix = expanded
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        (dir, prefix)
    };

    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut matches: Vec<PathBuf> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(&prefix) {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    matches.sort();
    matches
}

fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

pub fn validate_entry_name(name: &str) -> Result<(), CoreError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(CoreError::InvalidName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-test-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_visible_hidden_and_backup_entries() {
        let root = make_temp_dir("list");
        std::fs::write(root.join("visible.txt"), b"hello").unwrap();
        std::fs::write(root.join("note.txt~"), b"backup").unwrap();
        std::fs::write(root.join(".secret"), b"shh").unwrap();
        std::fs::create_dir(root.join("subdir")).unwrap();

        let visible_only = list_directory_sync_filtered(&root, false, false).unwrap();
        assert_eq!(visible_only.entries.len(), 2);
        assert_eq!(visible_only.hidden_count, 2);

        let all = list_directory_sync_filtered(&root, true, true).unwrap();
        assert_eq!(all.entries.len(), 4);
        assert_eq!(all.hidden_count, 1);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn creates_renames_and_deletes_entries() {
        let root = make_temp_dir("ops");
        let created = create_directory(&root, "alpha").unwrap();
        assert!(created.is_dir());

        let renamed = rename_entry(&created, "beta").unwrap();
        assert!(!created.exists());
        assert!(renamed.is_dir());

        let file = create_empty_file(&root, "empty.txt").unwrap();
        assert!(file.is_file());

        let link = root.join("link.txt");
        create_symlink(&file, &link).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        delete_entry(&link).unwrap();
        delete_entry(&file).unwrap();
        delete_entry(&renamed).unwrap();
        assert!(!renamed.exists());

        assert!(create_directory(&root, "../escape").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn smart_stem_range_handles_extensions_dotfiles_and_tarballs() {
        assert_eq!(filename_stem_range("report.pdf", false), (0, 6));
        assert_eq!(filename_stem_range("archive.tar.gz", false), (0, 7));
        assert_eq!(filename_stem_range("backup.tar.zst", false), (0, 6));
        assert_eq!(filename_stem_range(".bashrc", false), (0, 7));
        assert_eq!(filename_stem_range(".config.toml", false), (0, 7));
        assert_eq!(filename_stem_range("my.dir.v2", true), (0, 9));
    }

    #[test]
    fn auto_rename_generates_unique_numbered_paths() {
        let root = make_temp_dir("autorename");
        let orig = root.join("archive.tar.gz");
        std::fs::write(&orig, b"1").unwrap();
        let next1 = unique_auto_rename_path(&orig);
        assert_eq!(next1, root.join("archive (1).tar.gz"));
        std::fs::write(&next1, b"2").unwrap();
        let next2 = unique_auto_rename_path(&orig);
        assert_eq!(next2, root.join("archive (2).tar.gz"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn handles_non_utf8_and_broken_symlinks_without_panicking() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let root = make_temp_dir("edge");
        let mut expected = 1;
        // APFS on macOS rejects non-UTF-8 filenames (EILSEQ); test non-UTF-8 where supported.
        let raw_file = root.join(OsString::from_vec(b"weird-\xff-file.txt".to_vec()));
        if std::fs::write(&raw_file, b"ok").is_ok() {
            expected += 1;
        }

        let broken_link = root.join("broken_link");
        std::os::unix::fs::symlink(root.join("does-not-exist"), &broken_link).unwrap();

        let listing = list_directory_sync(&root, true).unwrap();
        assert_eq!(listing.entries.len(), expected);
        assert!(
            listing
                .entries
                .iter()
                .any(|e| e.is_symlink && !e.is_dir_target)
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nearest_existing_ancestor_climbs_deleted_hierarchy() {
        let root = make_temp_dir("ancestor");
        let deep = root.join("level1").join("level2").join("deleted_leaf");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(nearest_existing_ancestor(&deep), deep);

        // Remove leaf directory -> lands on level2
        std::fs::remove_dir_all(&deep).unwrap();
        assert_eq!(
            nearest_existing_ancestor(&deep),
            root.join("level1").join("level2")
        );

        // Remove level1 subtree -> climbs all the way to root
        std::fs::remove_dir_all(root.join("level1")).unwrap();
        assert_eq!(nearest_existing_ancestor(&deep), root);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn classifies_unix_access_for_dirs_and_files() {
        let user_groups = [1000, 998];
        // Root-owned 0700 dir (e.g. /4tb/docker) -> NoAccess
        assert_eq!(
            classify_unix_access(0o700, 0, 0, true, 1000, &user_groups),
            AccessLevel::NoAccess
        );
        // Root-owned 0755 dir (e.g. /etc) -> ReadOnly
        assert_eq!(
            classify_unix_access(0o755, 0, 0, true, 1000, &user_groups),
            AccessLevel::ReadOnly
        );
        // Group-accessible 0750 dir -> ReadOnly when member, NoAccess when not
        assert_eq!(
            classify_unix_access(0o750, 0, 998, true, 1000, &user_groups),
            AccessLevel::ReadOnly
        );
        assert_eq!(
            classify_unix_access(0o750, 0, 123, true, 1000, &user_groups),
            AccessLevel::NoAccess
        );
        // Root-owned 0600 file -> NoAccess; 0644 file -> ReadOnly
        assert_eq!(
            classify_unix_access(0o600, 0, 0, false, 1000, &user_groups),
            AccessLevel::NoAccess
        );
        assert_eq!(
            classify_unix_access(0o644, 0, 0, false, 1000, &user_groups),
            AccessLevel::ReadOnly
        );
        // Owner read/write -> Full
        assert_eq!(
            classify_unix_access(0o755, 1000, 1000, true, 1000, &user_groups),
            AccessLevel::Full
        );
        assert_eq!(
            classify_unix_access(0o644, 1000, 1000, false, 1000, &user_groups),
            AccessLevel::Full
        );
        // Root user always has Full access
        assert_eq!(
            classify_unix_access(0o000, 1000, 1000, true, 0, &[0]),
            AccessLevel::Full
        );
    }

    #[test]
    fn creates_executable_desktop_launcher() {
        let root = make_temp_dir("launcher");
        let path = create_desktop_launcher(
            &root,
            "My Tool\nInjected",
            "/usr/bin/env bash",
            "Quick helper",
            "utilities-terminal",
            "Utility",
            true,
        )
        .unwrap();

        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("My ToolInjected.desktop")
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[Desktop Entry]\nType=Application\n"));
        assert!(text.contains("Name=My ToolInjected\n"));
        assert!(text.contains("Exec=/usr/bin/env bash\n"));
        assert!(text.contains("Categories=Utility;\n"));
        assert!(text.contains("Terminal=true\n"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        // Duplicate creation fails cleanly
        assert!(
            create_desktop_launcher(&root, "My ToolInjected", "true", "", "", "", false).is_err()
        );

        std::fs::remove_dir_all(&root).unwrap();
    }
}
