use image::imageops::FilterType;
use image::{ImageDecoder, ImageFormat, ImageReader};
use md5::{Digest, Md5};
use quickfm_core::path_to_file_uri;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image decode error: {0}")]
    Image(#[from] image::ImageError),
    #[error("File exceeds configured thumbnail size limit")]
    TooLarge,
    #[error("Skipping non-local path when local_only is enabled")]
    RemoteSkipped,
    #[error("Unsupported file type for preview")]
    Unsupported,
    #[error("Worker task join error: {0}")]
    TaskJoin(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbnailSize {
    /// 128x128px (`~/.cache/thumbnails/normal/`)
    Normal,
    /// 256x256px (`~/.cache/thumbnails/large/`)
    Large,
}

impl ThumbnailSize {
    pub fn max_dimension(self) -> u32 {
        match self {
            Self::Normal => 128,
            Self::Large => 256,
        }
    }

    pub fn subdir(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Large => "large",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThumbnailConfig {
    pub max_file_size_bytes: u64,
    pub local_only: bool,
    pub size: ThumbnailSize,
    pub cache_root: Option<PathBuf>,
}

impl Default for ThumbnailConfig {
    fn default() -> Self {
        Self {
            max_file_size_bytes: 32 * 1024 * 1024,
            local_only: true,
            size: ThumbnailSize::Normal,
            cache_root: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThumbnailResult {
    pub source_path: PathBuf,
    pub cache_path: PathBuf,
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Computes the XDG Thumbnail Managing Standard MD5 filename (`<md5>.png`) for a local path.
pub fn xdg_thumbnail_filename(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let uri = path_to_file_uri(&canonical);
    let digest = Md5::digest(uri.as_bytes());
    let mut hex = String::with_capacity(36);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex.push_str(".png");
    hex
}

pub fn xdg_thumbnail_cache_path(
    path: &Path,
    size: ThumbnailSize,
    override_root: Option<&Path>,
) -> PathBuf {
    let root = override_root
        .map(Path::to_path_buf)
        .or_else(|| dirs::cache_dir().map(|c| c.join("thumbnails")))
        .unwrap_or_else(|| std::env::temp_dir().join("quickfm-thumbnails"));
    root.join(size.subdir()).join(xdg_thumbnail_filename(path))
}

fn looks_like_remote_mount(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.contains("/gvfs/") || s.starts_with("/net/")
}

/// Bounded asynchronous thumbnail pool backed by a Tokio semaphore.
#[derive(Clone)]
pub struct ThumbnailPool {
    semaphore: Arc<Semaphore>,
}

impl ThumbnailPool {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(max_concurrent.max(1))),
        }
    }

    pub async fn generate(
        &self,
        path: PathBuf,
        config: ThumbnailConfig,
    ) -> Result<ThumbnailResult, PreviewError> {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|e| PreviewError::TaskJoin(e.to_string()))?;

        tokio::task::spawn_blocking(move || generate_thumbnail_sync(&path, &config))
            .await
            .map_err(|e| PreviewError::TaskJoin(e.to_string()))?
    }
}

impl Default for ThumbnailPool {
    fn default() -> Self {
        Self::new(4)
    }
}

/// Generates or loads a cached XDG thumbnail synchronously (intended for blocking worker threads).
pub fn generate_thumbnail_sync(
    path: &Path,
    config: &ThumbnailConfig,
) -> Result<ThumbnailResult, PreviewError> {
    if config.local_only && looks_like_remote_mount(path) {
        return Err(PreviewError::RemoteSkipped);
    }

    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(PreviewError::Unsupported);
    }
    if meta.len() > config.max_file_size_bytes {
        return Err(PreviewError::TooLarge);
    }

    let cache_path = xdg_thumbnail_cache_path(path, config.size, config.cache_root.as_deref());

    // Reuse existing XDG cached thumbnail if fresh (>= source mtime).
    if let (Ok(src_mtime), Ok(cache_meta)) = (meta.modified(), std::fs::metadata(&cache_path))
        && let Ok(cache_mtime) = cache_meta.modified()
        && cache_mtime >= src_mtime
        && let Ok(bytes) = std::fs::read(&cache_path)
        && let Ok(reader) = ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()
        && let Ok((w, h)) = reader.into_dimensions()
    {
        return Ok(ThumbnailResult {
            source_path: path.to_path_buf(),
            cache_path,
            png_bytes: bytes,
            width: w,
            height: h,
        });
    }

    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);

    let max_dim = config.size.max_dimension();
    let thumb = if img.width() > max_dim || img.height() > max_dim {
        img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        img
    };

    let (width, height) = (thumb.width(), thumb.height());
    let mut png_bytes = Vec::new();
    thumb.write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)?;

    // Atomic write into shared ~/.cache/thumbnails/{normal,large}/
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp_path = cache_path.with_extension("png.tmp");
    if std::fs::write(&tmp_path, &png_bytes).is_ok() {
        let _ = std::fs::rename(&tmp_path, &cache_path);
    }

    Ok(ThumbnailResult {
        source_path: path.to_path_buf(),
        cache_path,
        png_bytes,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-thumb-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn generates_and_caches_xdg_thumbnail() {
        let root = tmp_dir("cache");
        let img_path = root.join("sample.png");
        let cache_root = root.join("cache");

        // Create a 400x200 image
        let img = RgbaImage::from_pixel(400, 200, Rgba([60, 140, 220, 255]));
        img.save(&img_path).unwrap();

        let cfg = ThumbnailConfig {
            size: ThumbnailSize::Normal,
            cache_root: Some(cache_root.clone()),
            ..ThumbnailConfig::default()
        };

        let pool = ThumbnailPool::new(2);
        let first = pool.generate(img_path.clone(), cfg.clone()).await.unwrap();
        assert_eq!(first.width, 128);
        assert_eq!(first.height, 64);
        assert!(first.cache_path.is_file());

        // Second call hits the XDG disk cache
        let second = pool.generate(img_path.clone(), cfg).await.unwrap();
        assert_eq!(second.width, 128);
        assert_eq!(second.height, 64);
        assert_eq!(first.cache_path, second.cache_path);

        let _ = std::fs::remove_dir_all(&root);
    }
}
