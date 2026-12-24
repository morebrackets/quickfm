use chrono::{DateTime, Local};
use humansize::{BINARY, format_size};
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    /// True if this entry is a directory or a symlink resolving to a directory.
    pub is_dir_target: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_hidden: bool,
    pub is_symlink: bool,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Size,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    pub column: SortColumn,
    pub order: SortOrder,
    pub dirs_first: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            column: SortColumn::Name,
            order: SortOrder::Ascending,
            dirs_first: true,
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

fn compare_names(a: &FileEntry, b: &FileEntry) -> Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then_with(|| a.name.cmp(&b.name))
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

        let ordering = match spec.column {
            SortColumn::Name => compare_names(a, b),
            SortColumn::Size => a.size.cmp(&b.size).then_with(|| compare_names(a, b)),
            SortColumn::Modified => a
                .modified
                .cmp(&b.modified)
                .then_with(|| compare_names(a, b)),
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
            is_hidden: name.starts_with('.'),
            is_symlink: false,
        }
    }

    #[test]
    fn sorts_directories_first_then_case_insensitive_name() {
        let mut entries = vec![
            make_entry("zebra.txt", false, 10, 100),
            make_entry("Alpha.txt", false, 20, 200),
            make_entry("docs", true, 0, 50),
            make_entry("Bin", true, 0, 300),
        ];

        sort_entries(&mut entries, SortSpec::default());

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Bin", "docs", "Alpha.txt", "zebra.txt"]);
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
            },
        );

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["folder", "big.bin", "small.bin"]);
    }

    #[test]
    fn filter_is_case_insensitive() {
        let entry = make_entry("Cargo.toml", false, 42, 10);
        assert!(entry.matches_filter(""));
        assert!(entry.matches_filter("cargo"));
        assert!(entry.matches_filter("TOML"));
        assert!(!entry.matches_filter("readme"));
    }
}
