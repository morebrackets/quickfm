use crate::location::Location;
use crate::provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider};
use async_trait::async_trait;
use quickfm_core::{DirectoryListing, FileEntry, expand_user_path, glob_match};
use std::path::PathBuf;

#[cfg(feature = "sftp")]
use quickfm_core::EntryKind;
#[cfg(feature = "sftp")]
use russh::client;
#[cfg(feature = "sftp")]
use russh_sftp::client::SftpSession;
#[cfg(feature = "sftp")]
use std::io::Cursor;
#[cfg(feature = "sftp")]
use std::sync::Arc;
#[cfg(feature = "sftp")]
use std::time::{Duration, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshHostConfig {
    pub host_pattern: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub path: String,
    pub identity_file: Option<PathBuf>,
}

/// Parses `~/.ssh/config` host blocks.
pub fn parse_ssh_config(raw: &str) -> Vec<SshHostConfig> {
    let mut blocks = Vec::new();
    let mut current: Option<SshHostConfig> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let (Some(key), Some(val)) = (parts.next(), parts.next()) else {
            continue;
        };
        let key_lower = key.trim().to_ascii_lowercase();
        let val = val.trim().trim_matches('"');

        if key_lower == "host" {
            if let Some(prev) = current.take() {
                blocks.push(prev);
            }
            current = Some(SshHostConfig {
                host_pattern: val.to_string(),
                hostname: None,
                user: None,
                port: None,
                identity_file: None,
            });
            continue;
        }

        if let Some(cfg) = &mut current {
            match key_lower.as_str() {
                "hostname" => cfg.hostname = Some(val.to_string()),
                "user" => cfg.user = Some(val.to_string()),
                "port" => cfg.port = val.parse::<u16>().ok(),
                "identityfile" => cfg.identity_file = Some(expand_user_path(val)),
                _ => {}
            }
        }
    }

    if let Some(last) = current {
        blocks.push(last);
    }
    blocks
}

/// Resolves an `sftp://` authority string against `~/.ssh/config` defaults.
pub fn resolve_sftp_target(
    authority: &str,
    path: &str,
    ssh_config: &[SshHostConfig],
) -> SftpTarget {
    let (explicit_user, host_port) = match authority.split_once('@') {
        Some((u, hp)) => (Some(u.to_string()), hp),
        None => (None, authority),
    };
    let (alias, explicit_port) = match host_port.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => {
            (h.to_string(), p.parse::<u16>().ok())
        }
        _ => (host_port.to_string(), None),
    };

    let matched = ssh_config.iter().find(|block| {
        block
            .host_pattern
            .split_whitespace()
            .any(|pat| glob_match(&pat.to_lowercase(), &alias.to_lowercase()))
    });

    let host = matched.and_then(|m| m.hostname.clone()).unwrap_or(alias);
    let port = explicit_port
        .or_else(|| matched.and_then(|m| m.port))
        .unwrap_or(22);
    let user = explicit_user
        .or_else(|| matched.and_then(|m| m.user.clone()))
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "root".to_string());
    let identity_file = matched.and_then(|m| m.identity_file.clone());

    SftpTarget {
        host,
        port,
        user,
        path: if path.is_empty() {
            "/".to_string()
        } else {
            path.to_string()
        },
        identity_file,
    }
}

#[cfg(feature = "sftp")]
struct SimpleSshHandler;

#[cfg(feature = "sftp")]
impl client::Handler for SimpleSshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

#[derive(Default)]
pub struct SftpProvider;

#[cfg(feature = "sftp")]
impl SftpProvider {
    async fn connect(
        &self,
        authority: &str,
        path: &str,
    ) -> Result<(SftpSession, SftpTarget), VfsError> {
        let ssh_cfg = load_user_ssh_config();
        let target = resolve_sftp_target(authority, path, &ssh_cfg);

        let config = Arc::new(client::Config::default());
        let addr = format!("{}:{}", target.host, target.port);
        let mut session = client::connect(config, addr.as_str(), SimpleSshHandler)
            .await
            .map_err(|e| VfsError::Remote(format!("SSH connect failed ({addr}): {e}")))?;

        let mut authenticated = false;

        let mut candidate_keys = Vec::new();
        if let Some(id) = &target.identity_file {
            candidate_keys.push(id.clone());
        }
        candidate_keys.push(expand_user_path("~/.ssh/id_ed25519"));
        candidate_keys.push(expand_user_path("~/.ssh/id_rsa"));

        for key_path in candidate_keys {
            if !key_path.is_file() {
                continue;
            }
            if let Ok(key_pair) = russh::keys::load_secret_key(&key_path, None) {
                let hash_alg = session
                    .best_supported_rsa_hash()
                    .await
                    .ok()
                    .flatten()
                    .flatten();
                let key_with_alg =
                    russh::keys::PrivateKeyWithHashAlg::new(Arc::new(key_pair), hash_alg);
                if let Ok(res) = session
                    .authenticate_publickey(&target.user, key_with_alg)
                    .await
                    && res.success()
                {
                    authenticated = true;
                    break;
                }
            }
        }

        #[cfg(unix)]
        if !authenticated
            && let Ok(mut agent) = russh::keys::agent::client::AgentClient::connect_env().await
            && let Ok(identities) = agent.request_identities().await
        {
            let hash_alg = session
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten();
            for ident in identities {
                if let russh::keys::agent::AgentIdentity::PublicKey { key, .. } = ident
                    && let Ok(res) = session
                        .authenticate_publickey_with(&target.user, key, hash_alg, &mut agent)
                        .await
                    && res.success()
                {
                    authenticated = true;
                    break;
                }
            }
        }

        if !authenticated {
            return Err(VfsError::Remote(format!(
                "SFTP authentication failed for {}@{}:{} (add key to ssh-agent or ~/.ssh/config)",
                target.user, target.host, target.port
            )));
        }

        let channel = session
            .channel_open_session()
            .await
            .map_err(|e| VfsError::Remote(format!("SSH channel error: {e}")))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| VfsError::Remote(format!("SFTP subsystem error: {e}")))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| VfsError::Remote(format!("SFTP session init error: {e}")))?;

        Ok((sftp, target))
    }
}

#[cfg(feature = "sftp")]
#[async_trait]
impl VfsProvider for SftpProvider {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        let Location::Remote {
            scheme,
            authority,
            path,
        } = loc
        else {
            return Err(VfsError::Unsupported("Not an SFTP location".into()));
        };

        let (sftp, target) = self.connect(authority, path).await?;
        let read_dir = sftp
            .read_dir(&target.path)
            .await
            .map_err(|e| VfsError::Remote(e.to_string()))?;

        let mut entries = Vec::new();
        let mut hidden_count = 0usize;

        for item in read_dir {
            let name = item.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let is_hidden = name.starts_with('.');
            let is_backup = name.ends_with('~');
            if is_hidden {
                hidden_count += 1;
                if !opts.show_hidden {
                    continue;
                }
            }
            if is_backup && !opts.show_backup {
                hidden_count += 1;
                continue;
            }

            let meta = item.metadata();
            let is_dir = meta.is_dir();
            let is_symlink = meta.is_symlink();
            let child_remote = format!("{}/{}", target.path.trim_end_matches('/'), name);
            let uri = Location::Remote {
                scheme: scheme.clone(),
                authority: authority.clone(),
                path: child_remote,
            }
            .to_uri();

            let modified = meta
                .mtime
                .map(|secs| UNIX_EPOCH + Duration::from_secs(secs as u64));

            entries.push(FileEntry {
                name,
                path: PathBuf::from(uri),
                kind: if is_symlink {
                    EntryKind::Symlink
                } else if is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                is_dir_target: is_dir,
                size: meta.size.unwrap_or(0),
                modified,
                created: None,
                is_hidden,
                is_backup,
                is_symlink,
                symlink_target: None,
                mode: meta.permissions,
                owner: meta.uid.map(|u| u.to_string()),
                mime_type: None,
                access: quickfm_core::AccessLevel::Full,
            });
        }

        let _ = sftp.close().await;

        Ok(DirectoryListing {
            path: PathBuf::from(loc.to_uri()),
            entries,
            hidden_count,
        })
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        let Location::Remote {
            authority, path, ..
        } = loc
        else {
            return Err(VfsError::Unsupported("Not an SFTP location".into()));
        };
        let (sftp, target) = self.connect(authority, path).await?;
        let meta = sftp
            .metadata(&target.path)
            .await
            .map_err(|e| VfsError::Remote(e.to_string()))?;
        let _ = sftp.close().await;

        let name = std::path::Path::new(&target.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| target.path.clone());
        let is_dir = meta.is_dir();
        Ok(FileEntry {
            is_hidden: name.starts_with('.'),
            is_backup: name.ends_with('~'),
            name,
            path: PathBuf::from(loc.to_uri()),
            kind: if is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            is_dir_target: is_dir,
            size: meta.size.unwrap_or(0),
            modified: meta
                .mtime
                .map(|s| UNIX_EPOCH + Duration::from_secs(s as u64)),
            created: None,
            is_symlink: meta.is_symlink(),
            symlink_target: None,
            mode: meta.permissions,
            owner: meta.uid.map(|u| u.to_string()),
            mime_type: None,
            access: quickfm_core::AccessLevel::Full,
        })
    }

    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        let Location::Remote {
            authority, path, ..
        } = loc
        else {
            return Err(VfsError::Unsupported("Not an SFTP location".into()));
        };
        let (sftp, target) = self.connect(authority, path).await?;
        let bytes = sftp
            .read(&target.path)
            .await
            .map_err(|e| VfsError::Remote(e.to_string()))?;
        let _ = sftp.close().await;
        Ok(Box::pin(Cursor::new(bytes)))
    }

    async fn create_dir(&self, parent: &Location, name: &str) -> Result<Location, VfsError> {
        let Location::Remote {
            scheme,
            authority,
            path,
        } = parent
        else {
            return Err(VfsError::Unsupported("Not an SFTP location".into()));
        };
        let (sftp, target) = self.connect(authority, path).await?;
        let new_path = format!("{}/{}", target.path.trim_end_matches('/'), name);
        sftp.create_dir(&new_path)
            .await
            .map_err(|e| VfsError::Remote(e.to_string()))?;
        let _ = sftp.close().await;
        Ok(Location::Remote {
            scheme: scheme.clone(),
            authority: authority.clone(),
            path: new_path,
        })
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<(), VfsError> {
        let (
            Location::Remote {
                authority,
                path: from_path,
                ..
            },
            Location::Remote { path: to_path, .. },
        ) = (from, to)
        else {
            return Err(VfsError::Unsupported(
                "Cross-provider rename unsupported".into(),
            ));
        };
        let (sftp, _) = self.connect(authority, from_path).await?;
        sftp.rename(from_path, to_path)
            .await
            .map_err(|e| VfsError::Remote(e.to_string()))?;
        let _ = sftp.close().await;
        Ok(())
    }

    async fn remove(&self, loc: &Location, _permanent: bool) -> Result<(), VfsError> {
        let Location::Remote {
            authority, path, ..
        } = loc
        else {
            return Err(VfsError::Unsupported("Not an SFTP location".into()));
        };
        let (sftp, target) = self.connect(authority, path).await?;
        let is_dir = sftp
            .metadata(&target.path)
            .await
            .map(|m| m.is_dir())
            .unwrap_or(false);
        let res = if is_dir {
            sftp.remove_dir(&target.path).await
        } else {
            sftp.remove_file(&target.path).await
        };
        let _ = sftp.close().await;
        res.map_err(|e| VfsError::Remote(e.to_string()))
    }
}

#[cfg(not(feature = "sftp"))]
#[async_trait]
impl VfsProvider for SftpProvider {
    async fn list(&self, loc: &Location, _opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        Err(VfsError::Unsupported(format!(
            "SFTP support for {} requires building with `--features sftp` (or use GVfs mount)",
            loc.to_uri()
        )))
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        Err(VfsError::Unsupported(format!(
            "SFTP support for {} requires `--features sftp`",
            loc.to_uri()
        )))
    }

    async fn read_stream(&self, _loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        Err(VfsError::Unsupported(
            "SFTP support requires `--features sftp`".into(),
        ))
    }

    async fn create_dir(&self, _parent: &Location, _name: &str) -> Result<Location, VfsError> {
        Err(VfsError::Unsupported(
            "SFTP support requires `--features sftp`".into(),
        ))
    }

    async fn rename(&self, _from: &Location, _to: &Location) -> Result<(), VfsError> {
        Err(VfsError::Unsupported(
            "SFTP support requires `--features sftp`".into(),
        ))
    }

    async fn remove(&self, _loc: &Location, _permanent: bool) -> Result<(), VfsError> {
        Err(VfsError::Unsupported(
            "SFTP support requires `--features sftp`".into(),
        ))
    }
}

#[cfg(feature = "sftp")]
fn load_user_ssh_config() -> Vec<SshHostConfig> {
    let path = expand_user_path("~/.ssh/config");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_ssh_config(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_config_and_resolves_alias() {
        let sample = "\
Host prod
    HostName 10.0.0.42
    User deploy
    Port 2222
    IdentityFile ~/.ssh/prod_ed25519
";
        let blocks = parse_ssh_config(sample);
        assert_eq!(blocks.len(), 1);

        let target = resolve_sftp_target("prod", "/srv/app", &blocks);
        assert_eq!(target.host, "10.0.0.42");
        assert_eq!(target.user, "deploy");
        assert_eq!(target.port, 2222);
        assert_eq!(target.path, "/srv/app");
        assert!(target.identity_file.is_some());
    }
}
