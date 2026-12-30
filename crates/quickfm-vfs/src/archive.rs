use crate::location::Location;
use crate::provider::{BoxAsyncRead, ListOptions, VfsError, VfsProvider};
use async_trait::async_trait;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use quickfm_core::{DirectoryListing, EntryKind, FileEntry};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarZst,
    SevenZ,
}

impl ArchiveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let lower = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())?;
        if lower.ends_with(".zip") {
            Some(Self::Zip)
        } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
            Some(Self::TarZst)
        } else if lower.ends_with(".tar") {
            Some(Self::Tar)
        } else if lower.ends_with(".7z") {
            Some(Self::SevenZ)
        } else {
            None
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarZst => "tar.zst",
            Self::SevenZ => "7z",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::Tar => ".tar",
            Self::TarGz => ".tar.gz",
            Self::TarZst => ".tar.zst",
            Self::SevenZ => ".7z",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ)
    }

    pub fn is_browsable(self) -> bool {
        !matches!(self, Self::SevenZ)
    }
}

pub fn is_browsable_archive(path: &Path) -> bool {
    ArchiveFormat::from_path(path).is_some_and(ArchiveFormat::is_browsable)
}

/// Returns `true` for archives QuickFM can extract natively or via external `7z`/`unrar`/`tar`.
pub fn is_extractable_archive(path: &Path) -> bool {
    let Some(lower) = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
    else {
        return false;
    };
    [
        ".zip", ".tar", ".tar.gz", ".tgz", ".tar.zst", ".tzst", ".tar.xz", ".txz", ".tar.bz2",
        ".tbz2", ".7z", ".rar",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Detects whether an archive tool or library error indicates a missing or wrong password.
pub fn is_password_error_msg(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("encrypted")
        || lower.contains("passphrase")
        || lower.contains("decrypt")
}

#[derive(Default)]
pub struct ArchiveProvider;

#[derive(Debug, Clone)]
struct RawArchiveItem {
    rel_path: String,
    size: u64,
    is_dir: bool,
}

#[async_trait]
impl VfsProvider for ArchiveProvider {
    async fn list(&self, loc: &Location, opts: ListOptions) -> Result<DirectoryListing, VfsError> {
        let Location::Archive { archive, inner } = loc else {
            return Err(VfsError::Unsupported("Not an archive location".into()));
        };
        let archive = archive.clone();
        let inner = inner.clone();
        tokio::task::spawn_blocking(move || list_archive_dir_sync(&archive, &inner, opts))
            .await
            .map_err(|e| VfsError::Archive(e.to_string()))?
    }

    async fn metadata(&self, loc: &Location) -> Result<FileEntry, VfsError> {
        let Location::Archive { archive, inner } = loc else {
            return Err(VfsError::Unsupported("Not an archive location".into()));
        };
        let parent = loc.parent().unwrap_or_else(|| Location::Archive {
            archive: archive.clone(),
            inner: PathBuf::new(),
        });
        let listing = self
            .list(
                &parent,
                ListOptions {
                    show_hidden: true,
                    show_backup: true,
                },
            )
            .await?;
        let target_name = inner
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        listing
            .entries
            .into_iter()
            .find(|e| e.name == target_name)
            .ok_or_else(|| VfsError::NotFound(loc.to_uri()))
    }

    async fn read_stream(&self, loc: &Location) -> Result<BoxAsyncRead, VfsError> {
        let Location::Archive { archive, inner } = loc else {
            return Err(VfsError::Unsupported("Not an archive location".into()));
        };
        let archive = archive.clone();
        let inner = inner.clone();
        let bytes = tokio::task::spawn_blocking(move || read_archive_entry_bytes(&archive, &inner))
            .await
            .map_err(|e| VfsError::Archive(e.to_string()))??;
        Ok(Box::pin(Cursor::new(bytes)))
    }

    async fn create_dir(&self, _parent: &Location, _name: &str) -> Result<Location, VfsError> {
        Err(VfsError::Unsupported(
            "Archives are browsed read-only; extract to modify".into(),
        ))
    }

    async fn rename(&self, _from: &Location, _to: &Location) -> Result<(), VfsError> {
        Err(VfsError::Unsupported(
            "Archives are browsed read-only; extract to modify".into(),
        ))
    }

    async fn remove(&self, _loc: &Location, _permanent: bool) -> Result<(), VfsError> {
        Err(VfsError::Unsupported(
            "Archives are browsed read-only; extract to modify".into(),
        ))
    }
}

fn collect_raw_items(archive: &Path) -> Result<Vec<RawArchiveItem>, VfsError> {
    let format = ArchiveFormat::from_path(archive)
        .ok_or_else(|| VfsError::Archive(format!("Unsupported archive: {}", archive.display())))?;

    match format {
        ArchiveFormat::Zip => {
            let file = File::open(archive)?;
            let mut zip =
                zip::ZipArchive::new(file).map_err(|e| VfsError::Archive(e.to_string()))?;
            let mut items = Vec::with_capacity(zip.len());
            for i in 0..zip.len() {
                if let Ok(entry) = zip.by_index(i) {
                    let name = entry
                        .name()
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(entry.name_raw()).into_owned());
                    items.push(RawArchiveItem {
                        rel_path: name,
                        size: entry.size(),
                        is_dir: entry.is_dir(),
                    });
                }
            }
            Ok(items)
        }
        ArchiveFormat::Tar => collect_tar_items(tar::Archive::new(File::open(archive)?)),
        ArchiveFormat::TarGz => {
            collect_tar_items(tar::Archive::new(GzDecoder::new(File::open(archive)?)))
        }
        ArchiveFormat::TarZst => {
            let dec = zstd::stream::read::Decoder::new(File::open(archive)?)?;
            collect_tar_items(tar::Archive::new(dec))
        }
        ArchiveFormat::SevenZ => Err(VfsError::Unsupported(
            "7z archives cannot be browsed inline; extract to inspect".into(),
        )),
    }
}

fn collect_tar_items<R: Read>(mut tar: tar::Archive<R>) -> Result<Vec<RawArchiveItem>, VfsError> {
    let mut items = Vec::new();
    for entry in tar
        .entries()
        .map_err(|e| VfsError::Archive(e.to_string()))?
        .flatten()
    {
        let rel_path = entry
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = entry.header().size().unwrap_or(0);
        let is_dir = entry.header().entry_type().is_dir();
        items.push(RawArchiveItem {
            rel_path,
            size,
            is_dir,
        });
    }
    Ok(items)
}

pub fn list_archive_dir_sync(
    archive: &Path,
    inner: &Path,
    opts: ListOptions,
) -> Result<DirectoryListing, VfsError> {
    let raw_items = collect_raw_items(archive)?;
    let prefix = normalize_inner(&inner.to_string_lossy());

    // Map immediate child name -> (is_dir, size)
    let mut children: BTreeMap<String, (bool, u64)> = BTreeMap::new();

    for item in raw_items {
        let norm = normalize_inner(&item.rel_path);
        if norm.is_empty() {
            continue;
        }
        let remainder = if prefix.is_empty() {
            norm.as_str()
        } else if let Some(rest) = norm.strip_prefix(&format!("{prefix}/")) {
            rest
        } else {
            continue;
        };

        if remainder.is_empty() {
            continue;
        }

        match remainder.split_once('/') {
            Some((dir_name, _)) => {
                children.entry(dir_name.to_string()).or_insert((true, 0));
            }
            None => {
                children
                    .entry(remainder.to_string())
                    .and_modify(|(is_d, sz)| {
                        *is_d = *is_d || item.is_dir;
                        *sz = (*sz).max(item.size);
                    })
                    .or_insert((item.is_dir, item.size));
            }
        }
    }

    let mut entries = Vec::new();
    let mut hidden_count = 0usize;

    for (name, (is_dir, size)) in children {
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
        let child_inner = if prefix.is_empty() {
            PathBuf::from(&name)
        } else {
            PathBuf::from(format!("{prefix}/{name}"))
        };
        let virtual_path = PathBuf::from(
            Location::Archive {
                archive: archive.to_path_buf(),
                inner: child_inner,
            }
            .to_uri(),
        );

        entries.push(FileEntry {
            name,
            path: virtual_path,
            kind: if is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            is_dir_target: is_dir,
            size,
            modified: None,
            created: None,
            is_hidden,
            is_backup,
            is_symlink: false,
            symlink_target: None,
            mode: None,
            owner: None,
            mime_type: None,
            access: quickfm_core::AccessLevel::ReadOnly,
        });
    }

    Ok(DirectoryListing {
        path: archive.to_path_buf(),
        entries,
        hidden_count,
    })
}

fn read_archive_entry_bytes(archive: &Path, inner: &Path) -> Result<Vec<u8>, VfsError> {
    let target = normalize_inner(&inner.to_string_lossy());
    let format = ArchiveFormat::from_path(archive)
        .ok_or_else(|| VfsError::Archive(format!("Unsupported archive: {}", archive.display())))?;

    match format {
        ArchiveFormat::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive)?)
                .map_err(|e| VfsError::Archive(e.to_string()))?;
            for i in 0..zip.len() {
                if let Ok(mut entry) = zip.by_index(i) {
                    let name = entry
                        .name()
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(entry.name_raw()).into_owned());
                    if normalize_inner(&name) == target {
                        let mut buf = Vec::new();
                        entry.read_to_end(&mut buf)?;
                        return Ok(buf);
                    }
                }
            }
            Err(VfsError::NotFound(target))
        }
        ArchiveFormat::Tar => {
            read_tar_entry_bytes(tar::Archive::new(File::open(archive)?), &target)
        }
        ArchiveFormat::TarGz => read_tar_entry_bytes(
            tar::Archive::new(GzDecoder::new(File::open(archive)?)),
            &target,
        ),
        ArchiveFormat::TarZst => {
            let dec = zstd::stream::read::Decoder::new(File::open(archive)?)?;
            read_tar_entry_bytes(tar::Archive::new(dec), &target)
        }
        ArchiveFormat::SevenZ => Err(VfsError::Unsupported(
            "7z archives cannot be streamed inline; extract first".into(),
        )),
    }
}

fn read_tar_entry_bytes<R: Read>(
    mut tar: tar::Archive<R>,
    target: &str,
) -> Result<Vec<u8>, VfsError> {
    for entry in tar
        .entries()
        .map_err(|e| VfsError::Archive(e.to_string()))?
        .flatten()
    {
        let mut entry = entry;
        let norm = entry
            .path()
            .map(|p| normalize_inner(&p.to_string_lossy()))
            .unwrap_or_default();
        if norm == target {
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(VfsError::NotFound(target.to_string()))
}

/// Extracts `.zip`, `.tar`, `.tar.gz`, `.tar.zst` natively (with zip-slip protection),
/// and falls back to external `7z` / `unrar` / `tar` for `.7z` / `.rar` / `.tar.xz` / `.tar.bz2`.
pub async fn extract_archive(archive: PathBuf, dest_dir: PathBuf) -> Result<usize, VfsError> {
    extract_archive_with_password(archive, dest_dir, None).await
}

/// Extracts an archive with an optional password (used for encrypted `.zip`, `.7z`, `.rar`).
/// Returns `VfsError::PasswordRequired` when an encrypted archive lacks or rejects a password.
pub async fn extract_archive_with_password(
    archive: PathBuf,
    dest_dir: PathBuf,
    password: Option<String>,
) -> Result<usize, VfsError> {
    tokio::task::spawn_blocking(move || {
        extract_archive_with_password_sync(&archive, &dest_dir, password.as_deref())
    })
    .await
    .map_err(|e| VfsError::Archive(e.to_string()))?
}

pub fn extract_archive_sync(archive: &Path, dest_dir: &Path) -> Result<usize, VfsError> {
    extract_archive_with_password_sync(archive, dest_dir, None)
}

pub fn extract_archive_with_password_sync(
    archive: &Path,
    dest_dir: &Path,
    password: Option<&str>,
) -> Result<usize, VfsError> {
    std::fs::create_dir_all(dest_dir)?;
    let pw = password.filter(|s| !s.is_empty());

    if let Some(format) = ArchiveFormat::from_path(archive) {
        return match format {
            ArchiveFormat::Zip => {
                if let Some(pass) = pw {
                    extract_encrypted_zip_external(archive, dest_dir, pass)
                } else {
                    extract_zip_safe(archive, dest_dir)
                }
            }
            ArchiveFormat::Tar => {
                extract_tar_safe(tar::Archive::new(File::open(archive)?), dest_dir)
            }
            ArchiveFormat::TarGz => extract_tar_safe(
                tar::Archive::new(GzDecoder::new(File::open(archive)?)),
                dest_dir,
            ),
            ArchiveFormat::TarZst => {
                let dec = zstd::stream::read::Decoder::new(File::open(archive)?)?;
                extract_tar_safe(tar::Archive::new(dec), dest_dir)
            }
            ArchiveFormat::SevenZ => extract_with_7z(archive, dest_dir, pw),
        };
    }

    let lower = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if lower.ends_with(".rar") {
        return extract_rar_external(archive, dest_dir, pw);
    }

    if lower.ends_with(".tar.xz")
        || lower.ends_with(".txz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tbz2")
    {
        let output = Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(dest_dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| VfsError::Archive(format!("tar tool not found: {e}")))?;
        return if output.status.success() {
            Ok(1)
        } else {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(VfsError::Archive(if err.is_empty() {
                "tar extraction failed".into()
            } else {
                err
            }))
        };
    }

    Err(VfsError::Archive(format!(
        "Unsupported archive format: {}",
        archive.display()
    )))
}

fn extract_with_7z(
    archive: &Path,
    dest_dir: &Path,
    password: Option<&str>,
) -> Result<usize, VfsError> {
    let mut cmd = Command::new("7z");
    cmd.arg("x").arg("-y").arg("-bd");
    match password {
        Some(pw) => {
            cmd.arg(format!("-p{pw}"));
        }
        None => {
            // Empty `-p` prevents 7z from blocking on an interactive TTY password prompt.
            cmd.arg("-p");
        }
    }
    cmd.arg(format!("-o{}", dest_dir.display()))
        .arg("--")
        .arg(archive)
        .stdin(Stdio::null());

    let output = cmd
        .output()
        .map_err(|e| VfsError::Archive(format!("7z tool not found (install p7zip/7zip): {e}")))?;
    if output.status.success() {
        return Ok(1);
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if is_password_error_msg(&combined) {
        return Err(VfsError::PasswordRequired(if password.is_some() {
            "Incorrect archive password".into()
        } else {
            "This archive is password-protected".into()
        }));
    }
    let snippet = combined
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .unwrap_or("7z extraction failed")
        .trim()
        .to_string();
    Err(VfsError::Archive(snippet))
}

fn extract_encrypted_zip_external(
    archive: &Path,
    dest_dir: &Path,
    password: &str,
) -> Result<usize, VfsError> {
    // Prefer 7z because it handles both AES-256 and legacy ZipCrypto reliably.
    if let Ok(res) = try_7z_if_installed(archive, dest_dir, Some(password)) {
        return res;
    }
    let output = Command::new("unzip")
        .args(["-o", "-P", password])
        .arg(archive)
        .arg("-d")
        .arg(dest_dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            VfsError::Archive(format!(
                "Install '7z' (7zip/p7zip) or 'unzip' to extract password-protected ZIPs: {e}"
            ))
        })?;
    if output.status.success() {
        return Ok(1);
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if is_password_error_msg(&combined) {
        return Err(VfsError::PasswordRequired(
            "Incorrect archive password".into(),
        ));
    }
    Err(VfsError::Archive("unzip extraction failed".into()))
}

fn try_7z_if_installed(
    archive: &Path,
    dest_dir: &Path,
    password: Option<&str>,
) -> Result<Result<usize, VfsError>, ()> {
    let probe = Command::new("7z")
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if probe.is_ok() {
        Ok(extract_with_7z(archive, dest_dir, password))
    } else {
        Err(())
    }
}

fn extract_rar_external(
    archive: &Path,
    dest_dir: &Path,
    password: Option<&str>,
) -> Result<usize, VfsError> {
    let mut cmd = Command::new("unrar");
    cmd.args(["x", "-o+", "-y"]);
    match password {
        Some(pw) => {
            cmd.arg(format!("-p{pw}"));
        }
        None => {
            // `-p-` disables interactive prompts so encrypted RARs fail cleanly.
            cmd.arg("-p-");
        }
    }
    cmd.arg(archive).arg(dest_dir).stdin(Stdio::null());

    match cmd.output() {
        Ok(output) => {
            if output.status.success() {
                return Ok(1);
            }
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if is_password_error_msg(&combined) {
                return Err(VfsError::PasswordRequired(if password.is_some() {
                    "Incorrect archive password".into()
                } else {
                    "This RAR archive is password-protected".into()
                }));
            }
            Err(VfsError::Archive("unrar extraction failed".into()))
        }
        Err(_) => {
            if let Ok(res) = try_7z_if_installed(archive, dest_dir, password) {
                return res;
            }
            Err(VfsError::Archive(
                "Install 'unrar' or '7z' to extract .rar archives".into(),
            ))
        }
    }
}

fn extract_zip_safe(archive: &Path, dest_dir: &Path) -> Result<usize, VfsError> {
    let mut zip =
        zip::ZipArchive::new(File::open(archive)?).map_err(|e| VfsError::Archive(e.to_string()))?;
    let mut count = 0usize;

    for i in 0..zip.len() {
        let mut entry = match zip.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                let msg = e.to_string();
                if is_password_error_msg(&msg) {
                    return Err(VfsError::PasswordRequired(
                        "This ZIP archive is password-protected".into(),
                    ));
                }
                return Err(VfsError::Archive(msg));
            }
        };
        if entry.encrypted() {
            return Err(VfsError::PasswordRequired(
                "This ZIP archive is password-protected".into(),
            ));
        }
        let raw_name = entry
            .name()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(entry.name_raw()).into_owned());
        let Some(safe_rel) = sanitize_archive_rel_path(&raw_name) else {
            continue;
        };
        let out_path = dest_dir.join(safe_rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
        }
        count += 1;
    }

    Ok(count)
}

fn extract_tar_safe<R: Read>(mut tar: tar::Archive<R>, dest_dir: &Path) -> Result<usize, VfsError> {
    let mut count = 0usize;
    for entry in tar
        .entries()
        .map_err(|e| VfsError::Archive(e.to_string()))?
    {
        let mut entry = entry.map_err(|e| VfsError::Archive(e.to_string()))?;
        let rel = entry
            .path()
            .map_err(|e| VfsError::Archive(e.to_string()))?
            .to_string_lossy()
            .into_owned();
        let Some(safe_rel) = sanitize_archive_rel_path(&rel) else {
            continue;
        };
        let out_path = dest_dir.join(safe_rel);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else if entry.header().entry_type().is_file() {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out)?;
        }
        count += 1;
    }
    Ok(count)
}

/// Compresses `sources` into a `.zip`, `.tar`, `.tar.gz`, `.tar.zst`, or `.7z` archive.
pub async fn compress_paths(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormat,
) -> Result<PathBuf, VfsError> {
    compress_paths_with_password(sources, output, format, None).await
}

/// Compresses `sources` with an optional password (supported for `.zip` and `.7z`).
pub async fn compress_paths_with_password(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormat,
    password: Option<String>,
) -> Result<PathBuf, VfsError> {
    tokio::task::spawn_blocking(move || {
        compress_paths_with_password_sync(&sources, &output, format, password.as_deref())
            .map(|()| output)
    })
    .await
    .map_err(|e| VfsError::Archive(e.to_string()))?
}

pub fn compress_paths_sync(
    sources: &[PathBuf],
    output: &Path,
    format: ArchiveFormat,
) -> Result<(), VfsError> {
    compress_paths_with_password_sync(sources, output, format, None)
}

pub fn compress_paths_with_password_sync(
    sources: &[PathBuf],
    output: &Path,
    format: ArchiveFormat,
    password: Option<&str>,
) -> Result<(), VfsError> {
    let pw = password.filter(|s| !s.is_empty());
    if pw.is_some() && !format.supports_password() {
        return Err(VfsError::Archive(format!(
            "Password encryption is only supported for .zip and .7z (not {})",
            format.label()
        )));
    }

    if let Some(pass) = pw {
        return match format {
            ArchiveFormat::Zip => compress_encrypted_zip_external(sources, output, pass),
            ArchiveFormat::SevenZ => compress_with_7z(sources, output, Some(pass)),
            _ => unreachable!(),
        };
    }

    match format {
        ArchiveFormat::Zip => {
            let file = File::create(output)?;
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for src in sources {
                let base_name = src
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "item".into());
                add_zip_recursive(&mut writer, src, Path::new(&base_name), opts)?;
            }
            writer
                .finish()
                .map_err(|e| VfsError::Archive(e.to_string()))?;
            Ok(())
        }
        ArchiveFormat::Tar => {
            let mut builder = tar::Builder::new(File::create(output)?);
            add_tar_sources(&mut builder, sources)?;
            builder.finish()?;
            Ok(())
        }
        ArchiveFormat::TarGz => {
            let enc = GzEncoder::new(File::create(output)?, Compression::default());
            let mut builder = tar::Builder::new(enc);
            add_tar_sources(&mut builder, sources)?;
            let enc = builder.into_inner()?;
            enc.finish()?;
            Ok(())
        }
        ArchiveFormat::TarZst => {
            let enc = zstd::stream::write::Encoder::new(File::create(output)?, 3)?;
            let mut builder = tar::Builder::new(enc);
            add_tar_sources(&mut builder, sources)?;
            let enc = builder.into_inner()?;
            enc.finish()?;
            Ok(())
        }
        ArchiveFormat::SevenZ => compress_with_7z(sources, output, None),
    }
}

fn common_parent_and_rel_args(sources: &[PathBuf]) -> (Option<PathBuf>, Vec<PathBuf>) {
    let first_parent = sources
        .first()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf);
    if let Some(ref parent) = first_parent
        && sources.iter().all(|s| s.parent() == Some(parent.as_path()))
    {
        let rels: Vec<PathBuf> = sources
            .iter()
            .filter_map(|s| s.file_name().map(PathBuf::from))
            .collect();
        if rels.len() == sources.len() {
            return (Some(parent.clone()), rels);
        }
    }
    (None, sources.to_vec())
}

fn compress_with_7z(
    sources: &[PathBuf],
    output: &Path,
    password: Option<&str>,
) -> Result<(), VfsError> {
    let (cwd, items) = common_parent_and_rel_args(sources);
    let mut cmd = Command::new("7z");
    cmd.args(["a", "-t7z", "-y", "-bd"]);
    if let Some(pw) = password {
        cmd.arg("-mhe=on").arg(format!("-p{pw}"));
    }
    cmd.arg("--").arg(output).args(&items).stdin(Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd
        .output()
        .map_err(|e| VfsError::Archive(format!("7z tool not found (install p7zip/7zip): {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(VfsError::Archive("7z compression failed".into()))
    }
}

fn compress_encrypted_zip_external(
    sources: &[PathBuf],
    output: &Path,
    password: &str,
) -> Result<(), VfsError> {
    let (cwd, items) = common_parent_and_rel_args(sources);

    // Prefer 7z (AES-256 encryption) when available, otherwise fall back to `zip -r -P`.
    let mut cmd7z = Command::new("7z");
    cmd7z
        .args(["a", "-tzip", "-mem=AES256", "-y", "-bd"])
        .arg(format!("-p{password}"))
        .arg("--")
        .arg(output)
        .args(&items)
        .stdin(Stdio::null());
    if let Some(ref dir) = cwd {
        cmd7z.current_dir(dir);
    }
    if let Ok(out) = cmd7z.output() {
        return if out.status.success() {
            Ok(())
        } else {
            Err(VfsError::Archive("7z encrypted ZIP creation failed".into()))
        };
    }

    let mut cmd_zip = Command::new("zip");
    cmd_zip
        .args(["-r", "-q", "-P", password])
        .arg(output)
        .args(&items)
        .stdin(Stdio::null());
    if let Some(dir) = cwd {
        cmd_zip.current_dir(dir);
    }
    let out = cmd_zip.output().map_err(|e| {
        VfsError::Archive(format!(
            "Install '7z' or 'zip' to create password-protected ZIP archives: {e}"
        ))
    })?;
    if out.status.success() {
        Ok(())
    } else {
        Err(VfsError::Archive("zip encryption failed".into()))
    }
}

fn add_zip_recursive<W: Write + std::io::Seek>(
    writer: &mut zip::ZipWriter<W>,
    disk_path: &Path,
    archive_rel: &Path,
    opts: zip::write::SimpleFileOptions,
) -> Result<(), VfsError> {
    if disk_path.is_dir() {
        let dir_label = format!("{}/", archive_rel.to_string_lossy().trim_end_matches('/'));
        writer
            .add_directory(dir_label, opts)
            .map_err(|e| VfsError::Archive(e.to_string()))?;
        for entry in std::fs::read_dir(disk_path)?.flatten() {
            add_zip_recursive(
                writer,
                &entry.path(),
                &archive_rel.join(entry.file_name()),
                opts,
            )?;
        }
    } else if disk_path.is_file() {
        writer
            .start_file(archive_rel.to_string_lossy().into_owned(), opts)
            .map_err(|e| VfsError::Archive(e.to_string()))?;
        let mut f = File::open(disk_path)?;
        std::io::copy(&mut f, writer)?;
    }
    Ok(())
}

fn add_tar_sources<W: Write>(
    builder: &mut tar::Builder<W>,
    sources: &[PathBuf],
) -> Result<(), VfsError> {
    for src in sources {
        let base_name = src
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("item"));
        if src.is_dir() {
            builder.append_dir_all(&base_name, src)?;
        } else if src.is_file() {
            builder.append_path_with_name(src, &base_name)?;
        }
    }
    Ok(())
}

fn normalize_inner(raw: &str) -> String {
    raw.replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string()
}

/// Prevents zip-slip directory traversal by stripping root/parent components.
fn sanitize_archive_rel_path(raw: &str) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in Path::new(&raw.replace('\\', "/")).components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::AsyncReadExt;

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-vfs-arc-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn compress_browse_read_and_extract_zip_and_tar_zst() {
        let root = tmp_dir("roundtrip");
        let src = root.join("project");
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::write(src.join("hello.txt"), b"hello zip!").unwrap();
        std::fs::write(src.join("nested/deep.txt"), b"deep zst!").unwrap();

        let provider = ArchiveProvider;

        for (filename, fmt) in [
            ("bundle.zip", ArchiveFormat::Zip),
            ("bundle.tar.zst", ArchiveFormat::TarZst),
            ("bundle.tar.gz", ArchiveFormat::TarGz),
        ] {
            let arc_path = root.join(filename);
            compress_paths(vec![src.clone()], arc_path.clone(), fmt)
                .await
                .unwrap();

            // Browse root inside archive
            let top = provider
                .list(
                    &Location::Archive {
                        archive: arc_path.clone(),
                        inner: PathBuf::new(),
                    },
                    ListOptions::default(),
                )
                .await
                .unwrap();
            assert_eq!(top.entries.len(), 1);
            assert_eq!(top.entries[0].name, "project");
            assert!(top.entries[0].is_directory());

            // Browse nested folder inside archive
            let sub = provider
                .list(
                    &Location::Archive {
                        archive: arc_path.clone(),
                        inner: PathBuf::from("project/nested"),
                    },
                    ListOptions::default(),
                )
                .await
                .unwrap();
            assert_eq!(sub.entries.len(), 1);
            assert_eq!(sub.entries[0].name, "deep.txt");

            // Stream inner file bytes
            let mut stream = provider
                .read_stream(&Location::Archive {
                    archive: arc_path.clone(),
                    inner: PathBuf::from("project/nested/deep.txt"),
                })
                .await
                .unwrap();
            let mut content = String::new();
            stream.read_to_string(&mut content).await.unwrap();
            assert_eq!(content, "deep zst!");

            // Extract archive to fresh folder
            let out_dir = root.join(format!("out-{filename}"));
            extract_archive(arc_path, out_dir.clone()).await.unwrap();
            assert_eq!(
                std::fs::read_to_string(out_dir.join("project/hello.txt")).unwrap(),
                "hello zip!"
            );
        }

        // Verify zip-slip protection rejects `../`
        assert!(sanitize_archive_rel_path("../../etc/passwd").is_none());
        assert_eq!(
            sanitize_archive_rel_path("a/b/c.txt"),
            Some(PathBuf::from("a/b/c.txt"))
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_extractable_browsable_and_password_errors() {
        assert!(is_browsable_archive(Path::new("/tmp/a.zip")));
        assert!(is_browsable_archive(Path::new("/tmp/a.tar.zst")));
        assert!(!is_browsable_archive(Path::new("/tmp/a.7z")));
        assert!(!is_browsable_archive(Path::new("/tmp/a.rar")));

        assert!(is_extractable_archive(Path::new("/tmp/a.7z")));
        assert!(is_extractable_archive(Path::new("/tmp/a.rar")));
        assert!(is_extractable_archive(Path::new("/tmp/a.tar.xz")));
        assert!(is_extractable_archive(Path::new("/tmp/a.txz")));
        assert!(!is_extractable_archive(Path::new("/tmp/readme.txt")));

        assert!(is_password_error_msg(
            "Wrong password? Cannot open encrypted file"
        ));
        assert!(is_password_error_msg("Password required to decrypt file"));
        assert!(!is_password_error_msg("No space left on device"));

        assert!(ArchiveFormat::Zip.supports_password());
        assert!(ArchiveFormat::SevenZ.supports_password());
        assert!(!ArchiveFormat::TarGz.supports_password());

        let err = compress_paths_with_password_sync(
            &[],
            Path::new("/tmp/out.tar.gz"),
            ArchiveFormat::TarGz,
            Some("secret"),
        )
        .unwrap_err();
        assert!(err.to_string().contains("only supported for .zip and .7z"));
    }
}
