use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitFileStatus {
    Modified,
    Staged,
    Untracked,
    Ignored,
    Conflicted,
}

impl GitFileStatus {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "[M]",
            Self::Staged => "[A]",
            Self::Untracked => "[?]",
            Self::Ignored => "[!]",
            Self::Conflicted => "[U]",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GitRepoStatus {
    pub repo_root: PathBuf,
    pub branch: String,
    pub files: HashMap<PathBuf, GitFileStatus>,
}

/// Fast check walking up ancestors for `.git` — zero subprocess overhead outside Git repos.
pub fn find_git_root(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        if p.join(".git").exists() {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

/// Queries Git branch & file badges asynchronously off the UI thread.
pub async fn query_git_status(dir: PathBuf) -> Option<GitRepoStatus> {
    tokio::task::spawn_blocking(move || query_git_status_sync(&dir))
        .await
        .ok()
        .flatten()
}

pub fn query_git_status_sync(dir: &Path) -> Option<GitRepoStatus> {
    let repo_root = find_git_root(dir)?;
    let output = Command::new("git")
        .args(["status", "--porcelain=v1", "-b", "--ignored=matching", "-z"])
        .current_dir(&repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    Some(parse_porcelain_z(&repo_root, &raw))
}

pub fn parse_porcelain_z(repo_root: &Path, raw: &str) -> GitRepoStatus {
    let mut branch = String::new();
    let mut files = HashMap::new();

    let mut records = raw.split('\0').filter(|s| !s.is_empty());
    while let Some(rec) = records.next() {
        if let Some(hdr) = rec.strip_prefix("## ") {
            branch = hdr.split("...").next().unwrap_or(hdr).trim().to_string();
            if branch.starts_with("No commits yet on ") {
                branch = branch.trim_start_matches("No commits yet on ").to_string();
            }
            continue;
        }
        if rec.len() < 4 {
            continue;
        }
        let bytes = rec.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let rel = &rec[3..];
        let full = repo_root.join(rel.trim_end_matches('/'));

        // Renamed/copied records carry an extra NUL-separated source path in `-z` mode
        if matches!(x, 'R' | 'C') {
            let _ = records.next();
        }

        let status = match (x, y) {
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => GitFileStatus::Conflicted,
            ('?', '?') => GitFileStatus::Untracked,
            ('!', '!') => GitFileStatus::Ignored,
            (_, 'M' | 'D') => GitFileStatus::Modified,
            ('A' | 'M' | 'R' | 'C' | 'D', _) => GitFileStatus::Staged,
            _ => continue,
        };
        files.insert(full, status);
    }

    GitRepoStatus {
        repo_root: repo_root.to_path_buf(),
        branch,
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_porcelain_z_output() {
        let root = PathBuf::from("/repo");
        let sample = "## main...origin/main\0 M src/app.rs\0A  src/new.rs\0?? untracked.txt\0!! target/\0UU conflict.rs\0";
        let status = parse_porcelain_z(&root, sample);
        assert_eq!(status.branch, "main");
        assert_eq!(
            status.files.get(&root.join("src/app.rs")),
            Some(&GitFileStatus::Modified)
        );
        assert_eq!(
            status.files.get(&root.join("src/new.rs")),
            Some(&GitFileStatus::Staged)
        );
        assert_eq!(
            status.files.get(&root.join("untracked.txt")),
            Some(&GitFileStatus::Untracked)
        );
        assert_eq!(
            status.files.get(&root.join("target")),
            Some(&GitFileStatus::Ignored)
        );
        assert_eq!(
            status.files.get(&root.join("conflict.rs")),
            Some(&GitFileStatus::Conflicted)
        );
    }
}
