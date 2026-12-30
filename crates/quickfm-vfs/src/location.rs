use quickfm_core::{expand_user_path, file_uri_to_path};
use std::path::{Path, PathBuf};

/// Unified Virtual File System location across local disk, archives, trash, remote hosts, and searches.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    Local(PathBuf),
    Archive {
        archive: PathBuf,
        inner: PathBuf,
    },
    Trash,
    Recent,
    Starred,
    Remote {
        scheme: String,
        authority: String,
        path: String,
    },
    Search {
        query_id: u64,
        root: PathBuf,
    },
}

impl Location {
    /// Parses a user-entered location string or URI into a `Location`.
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower == "trash:" || lower.starts_with("trash://") {
            return Self::Trash;
        }
        if lower == "recent:" || lower.starts_with("recent://") {
            return Self::Recent;
        }
        if lower == "starred:" || lower.starts_with("starred://") {
            return Self::Starred;
        }

        if lower.starts_with("file://")
            && let Some(path) = file_uri_to_path(trimmed)
        {
            return Self::Local(path);
        }

        if let Some(rest) = trimmed.strip_prefix("archive://") {
            if let Some((arc, inner)) = rest.split_once('!') {
                let inner_clean = inner.trim_start_matches('/');
                return Self::Archive {
                    archive: PathBuf::from(arc),
                    inner: PathBuf::from(inner_clean),
                };
            }
            return Self::Archive {
                archive: PathBuf::from(rest),
                inner: PathBuf::new(),
            };
        }

        for scheme in ["sftp", "smb", "dav", "davs", "mtp", "admin"] {
            let prefix = format!("{scheme}://");
            if let Some(rest) = trimmed.strip_prefix(&prefix) {
                let (authority, path) = match rest.find('/') {
                    Some(idx) => (&rest[..idx], &rest[idx..]),
                    None => (rest, "/"),
                };
                return Self::Remote {
                    scheme: scheme.to_string(),
                    authority: authority.to_string(),
                    path: path.to_string(),
                };
            }
        }

        Self::Local(expand_user_path(trimmed))
    }

    pub fn to_uri(&self) -> String {
        match self {
            Self::Local(p) => p.display().to_string(),
            Self::Archive { archive, inner } => {
                let inner_str = inner.display().to_string();
                if inner_str.is_empty() {
                    format!("archive://{}!/", archive.display())
                } else {
                    format!(
                        "archive://{}!/{}",
                        archive.display(),
                        inner_str.trim_start_matches('/')
                    )
                }
            }
            Self::Trash => "trash:///".to_string(),
            Self::Recent => "recent:///".to_string(),
            Self::Starred => "starred:///".to_string(),
            Self::Remote {
                scheme,
                authority,
                path,
            } => {
                let clean = if path.starts_with('/') {
                    path.clone()
                } else {
                    format!("/{path}")
                };
                format!("{scheme}://{authority}{clean}")
            }
            Self::Search { root, .. } => format!("search://{}", root.display()),
        }
    }

    pub fn display_title(&self) -> String {
        match self {
            Self::Local(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| p.display().to_string()),
            Self::Archive { archive, inner } => {
                let arc_name = archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "archive".into());
                let inner_str = inner.to_string_lossy();
                if inner_str.is_empty() {
                    arc_name
                } else {
                    format!(
                        "{arc_name}: {}",
                        inner
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| inner_str.into_owned())
                    )
                }
            }
            Self::Trash => "Trash".to_string(),
            Self::Recent => "Recent".to_string(),
            Self::Starred => "Starred".to_string(),
            Self::Remote {
                scheme,
                authority,
                path,
            } => {
                let leaf = Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| authority.clone());
                format!("{scheme}://{leaf}")
            }
            Self::Search { root, .. } => format!("Search: {}", root.display()),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Local(p) => p.parent().map(|par| Self::Local(par.to_path_buf())),
            Self::Archive { archive, inner } => {
                if inner.as_os_str().is_empty() {
                    archive.parent().map(|par| Self::Local(par.to_path_buf()))
                } else {
                    let par = inner.parent().map(Path::to_path_buf).unwrap_or_default();
                    Some(Self::Archive {
                        archive: archive.clone(),
                        inner: par,
                    })
                }
            }
            Self::Trash | Self::Recent | Self::Starred => None,
            Self::Remote {
                scheme,
                authority,
                path,
            } => {
                let p = Path::new(path);
                let par = p.parent()?;
                let par_str = par.to_string_lossy().into_owned();
                if par_str == *path {
                    return None;
                }
                Some(Self::Remote {
                    scheme: scheme.clone(),
                    authority: authority.clone(),
                    path: if par_str.is_empty() {
                        "/".to_string()
                    } else {
                        par_str
                    },
                })
            }
            Self::Search { root, .. } => Some(Self::Local(root.clone())),
        }
    }

    pub fn as_local(&self) -> Option<&Path> {
        match self {
            Self::Local(p) => Some(p.as_path()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_navigates_virtual_locations() {
        assert_eq!(Location::parse("trash:///"), Location::Trash);
        assert_eq!(Location::parse("trash://"), Location::Trash);
        assert_eq!(Location::parse("trash:"), Location::Trash);
        assert_eq!(Location::parse("TRASH:///"), Location::Trash);
        assert_eq!(Location::Trash.to_uri(), "trash:///");
        assert_eq!(Location::parse("recent:///"), Location::Recent);
        assert_eq!(Location::Recent.to_uri(), "recent:///");
        assert_eq!(Location::parse("starred:///"), Location::Starred);
        assert_eq!(Location::Starred.to_uri(), "starred:///");
        assert_eq!(
            Location::parse("file:///tmp/my%20folder"),
            Location::Local(PathBuf::from("/tmp/my folder"))
        );

        let arc = Location::parse("archive:///tmp/pkg.zip!/src/lib");
        assert_eq!(
            arc,
            Location::Archive {
                archive: PathBuf::from("/tmp/pkg.zip"),
                inner: PathBuf::from("src/lib"),
            }
        );
        let par1 = arc.parent().unwrap();
        assert_eq!(par1.to_uri(), "archive:///tmp/pkg.zip!/src");
        let par2 = par1.parent().unwrap();
        assert_eq!(par2.to_uri(), "archive:///tmp/pkg.zip!/");
        let par3 = par2.parent().unwrap();
        assert_eq!(par3, Location::Local(PathBuf::from("/tmp")));

        let sftp = Location::parse("sftp://alice@example.com:2222/var/www");
        assert_eq!(
            sftp,
            Location::Remote {
                scheme: "sftp".into(),
                authority: "alice@example.com:2222".into(),
                path: "/var/www".into(),
            }
        );
        assert_eq!(
            sftp.parent().unwrap().to_uri(),
            "sftp://alice@example.com:2222/var"
        );

        let admin = Location::parse("admin:///etc/systemd");
        assert_eq!(
            admin,
            Location::Remote {
                scheme: "admin".into(),
                authority: String::new(),
                path: "/etc/systemd".into(),
            }
        );
        assert_eq!(admin.to_uri(), "admin:///etc/systemd");
        assert_eq!(admin.parent().unwrap().to_uri(), "admin:///etc");
    }
}
