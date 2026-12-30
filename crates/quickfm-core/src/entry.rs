use chrono::{DateTime, Local};
use humansize::{BINARY, format_size};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
    Symlink,
    Other,
}

/// Effective access level of the current user for a filesystem entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessLevel {
    /// Normal read and write/modify permissions.
    #[default]
    Full,
    /// Readable/browsable, but cannot be modified or written to.
    ReadOnly,
    /// Cannot read or enter this entry (`EACCES`).
    NoAccess,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    /// True if this entry is a directory or a symlink resolving to a directory.
    pub is_dir_target: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub is_hidden: bool,
    pub is_backup: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<PathBuf>,
    /// Unix mode bits (e.g. `0o755`), if available.
    pub mode: Option<u32>,
    /// Unix owner identifier (username or uid).
    pub owner: Option<String>,
    /// Optional resolved MIME type or description (populated on demand / Linux MIME db).
    pub mime_type: Option<String>,
    /// Effective read/write permission level for the current process user.
    pub access: AccessLevel,
}

impl FileEntry {
    pub fn is_directory(&self) -> bool {
        self.kind == EntryKind::Directory || self.is_dir_target
    }

    pub fn matches_filter(&self, query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        self.name.to_lowercase().contains(&trimmed.to_lowercase())
    }

    pub fn extension_lower(&self) -> String {
        if self.is_directory() {
            return String::new();
        }
        self.path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    pub fn type_label(&self) -> String {
        if let Some(mime) = &self.mime_type {
            return mime.clone();
        }
        if self.is_directory() {
            return "Folder".to_string();
        }
        if self.is_symlink {
            return "Symlink".to_string();
        }
        let ext = self.extension_lower();
        if ext.is_empty() {
            "File".to_string()
        } else {
            format!("{} file", ext.to_uppercase())
        }
    }

    pub fn formatted_size(&self) -> String {
        if self.is_directory() {
            "--".to_string()
        } else {
            format_size(self.size, BINARY)
        }
    }

    pub fn formatted_modified(&self) -> String {
        match self.modified {
            Some(ts) => {
                let dt: DateTime<Local> = ts.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            }
            None => "--".to_string(),
        }
    }

    pub fn formatted_created(&self) -> String {
        match self.created {
            Some(ts) => {
                let dt: DateTime<Local> = ts.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            }
            None => "--".to_string(),
        }
    }

    pub fn formatted_permissions(&self) -> String {
        match self.mode {
            Some(mode) => format_unix_mode(mode, self.is_directory(), self.is_symlink),
            None => "--".to_string(),
        }
    }

    pub fn formatted_owner(&self) -> &str {
        self.owner.as_deref().unwrap_or("--")
    }
}

pub fn format_unix_mode(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_symlink {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    });
    let flags = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    for (bit, ch) in flags {
        s.push(if (mode & bit) != 0 { ch } else { '-' });
    }
    s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    Name,
    Size,
    Type,
    Modified,
    Created,
    Owner,
    Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    pub fn toggle(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortSpec {
    pub column: SortColumn,
    pub order: SortOrder,
    pub dirs_first: bool,
    pub natural: bool,
    #[serde(default)]
    pub hidden_last: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            column: SortColumn::Name,
            order: SortOrder::Ascending,
            dirs_first: true,
            natural: true,
            hidden_last: false,
        }
    }
}

impl SortSpec {
    pub fn toggle_column(&mut self, column: SortColumn) {
        if self.column == column {
            self.order = self.order.toggle();
        } else {
            self.column = column;
            self.order = SortOrder::Ascending;
        }
    }
}

fn compare_names(a: &FileEntry, b: &FileEntry, natural: bool) -> Ordering {
    if natural {
        natord::compare_ignore_case(&a.name, &b.name).then_with(|| a.name.cmp(&b.name))
    } else {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    }
}

pub fn sort_entries(entries: &mut [FileEntry], spec: SortSpec) {
    entries.sort_by(|a, b| {
        if spec.dirs_first {
            match (a.is_directory(), b.is_directory()) {
                (true, false) => return Ordering::Less,
                (false, true) => return Ordering::Greater,
                _ => {}
            }
        }

        if spec.hidden_last {
            match (a.is_hidden, b.is_hidden) {
                (false, true) => return Ordering::Less,
                (true, false) => return Ordering::Greater,
                _ => {}
            }
        }

        let ordering = match spec.column {
            SortColumn::Name => compare_names(a, b, spec.natural),
            SortColumn::Size => a
                .size
                .cmp(&b.size)
                .then_with(|| compare_names(a, b, spec.natural)),
            SortColumn::Type => a
                .type_label()
                .to_lowercase()
                .cmp(&b.type_label().to_lowercase())
                .then_with(|| compare_names(a, b, spec.natural)),
            SortColumn::Modified => a
                .modified
                .cmp(&b.modified)
                .then_with(|| compare_names(a, b, spec.natural)),
            SortColumn::Created => a
                .created
                .cmp(&b.created)
                .then_with(|| compare_names(a, b, spec.natural)),
            SortColumn::Owner => a
                .formatted_owner()
                .cmp(b.formatted_owner())
                .then_with(|| compare_names(a, b, spec.natural)),
            SortColumn::Permissions => a
                .mode
                .cmp(&b.mode)
                .then_with(|| compare_names(a, b, spec.natural)),
        };

        match spec.order {
            SortOrder::Ascending => ordering,
            SortOrder::Descending => ordering.reverse(),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn make_entry(name: &str, is_dir: bool, size: u64, secs: u64) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            kind: if is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            is_dir_target: is_dir,
            size,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            created: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            is_hidden: name.starts_with('.'),
            is_backup: name.ends_with('~'),
            is_symlink: false,
            symlink_target: None,
            mode: Some(0o644),
            owner: Some("1000".into()),
            mime_type: None,
            access: AccessLevel::Full,
        }
    }

    #[test]
    fn sorts_directories_first_then_natural_name() {
        let mut entries = vec![
            make_entry("file10.txt", false, 10, 100),
            make_entry("file2.txt", false, 20, 200),
            make_entry("Alpha.txt", false, 20, 200),
            make_entry("docs", true, 0, 50),
            make_entry("Bin", true, 0, 300),
        ];

        sort_entries(&mut entries, SortSpec::default());

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Bin", "docs", "Alpha.txt", "file2.txt", "file10.txt"]
        );
    }

    #[test]
    fn sorts_by_size_descending_keeping_dirs_first() {
        let mut entries = vec![
            make_entry("small.bin", false, 100, 10),
            make_entry("big.bin", false, 5000, 10),
            make_entry("folder", true, 0, 10),
        ];

        sort_entries(
            &mut entries,
            SortSpec {
                column: SortColumn::Size,
                order: SortOrder::Descending,
                dirs_first: true,
                natural: true,
                hidden_last: false,
            },
        );

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["folder", "big.bin", "small.bin"]);
    }

    #[test]
    fn sorts_hidden_files_last_when_enabled() {
        let mut entries = vec![
            make_entry(".bashrc", false, 10, 10),
            make_entry("alpha.txt", false, 10, 10),
            make_entry(".config", true, 0, 10),
            make_entry("docs", true, 0, 10),
        ];

        sort_entries(
            &mut entries,
            SortSpec {
                hidden_last: true,
                ..SortSpec::default()
            },
        );

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["docs", ".config", "alpha.txt", ".bashrc"]);
    }

    #[test]
    fn filter_is_case_insensitive() {
        let entry = make_entry("Cargo.toml", false, 42, 10);
        assert!(entry.matches_filter(""));
        assert!(entry.matches_filter("cargo"));
        assert!(entry.matches_filter("TOML"));
        assert!(!entry.matches_filter("readme"));
    }

    #[test]
    fn formats_unix_permissions() {
        assert_eq!(format_unix_mode(0o755, true, false), "drwxr-xr-x");
        assert_eq!(format_unix_mode(0o644, false, false), "-rw-r--r--");
        assert_eq!(format_unix_mode(0o777, false, true), "lrwxrwxrwx");
    }
}
