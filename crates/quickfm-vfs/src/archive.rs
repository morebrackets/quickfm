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
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarZst,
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
        }
    }
}

pub fn is_browsable_archive(path: &Path) -> bool {
    ArchiveFormat::from_path(path).is_some()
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
/// and falls back to external `7z` / `unrar` for `.7z` / `.rar`.
pub async fn extract_archive(archive: PathBuf, dest_dir: PathBuf) -> Result<usize, VfsError> {
    tokio::task::spawn_blocking(move || extract_archive_sync(&archive, &dest_dir))
        .await
        .map_err(|e| VfsError::Archive(e.to_string()))?
}

pub fn extract_archive_sync(archive: &Path, dest_dir: &Path) -> Result<usize, VfsError> {
    std::fs::create_dir_all(dest_dir)?;

    if let Some(format) = ArchiveFormat::from_path(archive) {
        return match format {
            ArchiveFormat::Zip => extract_zip_safe(archive, dest_dir),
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
        };
    }

    // External fallback for 7z / RAR
    let lower = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if lower.ends_with(".7z") {
        let status = Command::new("7z")
            .arg("x")
            .arg(archive)
            .arg(format!("-o{}", dest_dir.display()))
            .arg("-y")
            .status()
            .map_err(|e| VfsError::Archive(format!("7z tool not found: {e}")))?;
        return if status.success() {
            Ok(1)
        } else {
            Err(VfsError::Archive("7z extraction failed".into()))
        };
    }
    if lower.ends_with(".rar") {
        let status = Command::new("unrar")
            .args(["x", "-o+"])
            .arg(archive)
            .arg(dest_dir)
            .status()
            .map_err(|e| VfsError::Archive(format!("unrar tool not found: {e}")))?;
        return if status.success() {
            Ok(1)
        } else {
            Err(VfsError::Archive("unrar extraction failed".into()))
        };
    }

    Err(VfsError::Archive(format!(
        "Unsupported archive format: {}",
        archive.display()
    )))
}

fn extract_zip_safe(archive: &Path, dest_dir: &Path) -> Result<usize, VfsError> {
    let mut zip =
        zip::ZipArchive::new(File::open(archive)?).map_err(|e| VfsError::Archive(e.to_string()))?;
    let mut count = 0usize;

    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| VfsError::Archive(e.to_string()))?;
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

/// Compresses `sources` into a `.zip`, `.tar`, `.tar.gz`, or `.tar.zst` archive natively.
pub async fn compress_paths(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormat,
) -> Result<PathBuf, VfsError> {
    tokio::task::spawn_blocking(move || {
        compress_paths_sync(&sources, &output, format).map(|()| output)
    })
    .await
    .map_err(|e| VfsError::Archive(e.to_string()))?
}

pub fn compress_paths_sync(
    sources: &[PathBuf],
    output: &Path,
    format: ArchiveFormat,
) -> Result<(), VfsError> {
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
}
