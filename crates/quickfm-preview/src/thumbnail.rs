use flate2::read::GzDecoder;
use image::imageops::FilterType;
use image::{ImageDecoder, ImageFormat, ImageReader};
use md5::{Digest, Md5};
use quickfm_core::path_to_file_uri;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use thiserror::Error;
use tokio::sync::Semaphore;

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image decode error: {0}")]
    Image(#[from] image::ImageError),
    #[error("SVG render error: {0}")]
    Svg(String),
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

pub(crate) fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "svg" | "svgz"))
}

fn shared_svg_fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    static FONTDB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    Arc::clone(FONTDB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }))
}

/// Rasterizes an `.svg` or `.svgz` file into PNG bytes scaled cleanly to fit within `max_dim`.
/// Returns `(png_bytes, out_width, out_height, intrinsic_width, intrinsic_height)`.
pub(crate) fn render_svg_to_png(
    path: &Path,
    max_dim: u32,
) -> Result<(Vec<u8>, u32, u32, u32, u32), PreviewError> {
    let raw = std::fs::read(path)?;
    let xml_bytes = if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut dec = GzDecoder::new(&raw[..]);
        let mut out = Vec::new();
        dec.read_to_end(&mut out)?;
        out
    } else {
        raw
    };

    let opt = resvg::usvg::Options {
        resources_dir: path.parent().map(Path::to_path_buf),
        fontdb: shared_svg_fontdb(),
        ..resvg::usvg::Options::default()
    };

    let tree = resvg::usvg::Tree::from_data(&xml_bytes, &opt)
        .map_err(|e| PreviewError::Svg(e.to_string()))?;
    let svg_size = tree.size();
    let src_w = svg_size.width().max(1.0);
    let src_h = svg_size.height().max(1.0);

    let max_f = max_dim.max(1) as f32;
    let scale = (max_f / src_w).min(max_f / src_h);
    let out_w = (src_w * scale).round().clamp(1.0, max_f) as u32;
    let out_h = (src_h * scale).round().clamp(1.0, max_f) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| PreviewError::Svg("Failed to allocate SVG pixmap".into()))?;
    let sx = out_w as f32 / src_w;
    let sy = out_h as f32 / src_h;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    let png_bytes = pixmap
        .encode_png()
        .map_err(|e| PreviewError::Svg(e.to_string()))?;

    Ok((
        png_bytes,
        out_w,
        out_h,
        src_w.round().max(1.0) as u32,
        src_h.round().max(1.0) as u32,
    ))
}

/// Decodes a raster image (PNG, JPEG, WebP, GIF, BMP, ICO) with EXIF orientation support
/// and graceful fallback if a format decoder rejects orientation metadata queries.
pub(crate) fn decode_raster_image(
    path: &Path,
) -> Result<(image::DynamicImage, String), PreviewError> {
    let try_with_decoder = || -> Result<(image::DynamicImage, String), image::ImageError> {
        let mut decoder = ImageReader::open(path)?
            .with_guessed_format()?
            .into_decoder()?;
        let color_info = format!("{:?}", decoder.color_type());
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(decoder)?;
        img.apply_orientation(orientation);
        Ok((img, color_info))
    };

    match try_with_decoder() {
        Ok(res) => Ok(res),
        Err(first_err) => {
            if let Ok(reader) = ImageReader::open(path)
                && let Ok(img) = reader
                    .with_guessed_format()
                    .map_err(image::ImageError::IoError)
                    .and_then(|r| r.decode())
            {
                let color_info = format!("{:?}", img.color());
                return Ok((img, color_info));
            }
            Err(PreviewError::Image(first_err))
        }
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
        && w > 0
        && h > 0
    {
        return Ok(ThumbnailResult {
            source_path: path.to_path_buf(),
            cache_path,
            png_bytes: bytes,
            width: w,
            height: h,
        });
    }

    let max_dim = config.size.max_dimension();
    let (png_bytes, width, height) = if is_svg_path(path) {
        let (bytes, w, h, _, _) = render_svg_to_png(path, max_dim)?;
        (bytes, w, h)
    } else {
        let (img, _) = decode_raster_image(path)?;
        let thumb = if img.width() > max_dim || img.height() > max_dim {
            img.resize(max_dim, max_dim, FilterType::Triangle)
        } else {
            img
        };
        let (w, h) = (thumb.width(), thumb.height());
        let mut bytes = Vec::new();
        thumb.write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)?;
        (bytes, w, h)
    };

    // Atomic write into shared ~/.cache/thumbnails/{normal,large}/
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp_name = format!(
        "{}.{}.tmp",
        cache_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("thumb.png"),
        std::process::id()
    );
    let tmp_path = cache_path.with_file_name(tmp_name);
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

/// Encodes raw sRGB RGBA8 pixels into a PNG file (used by headless/automated window capture).
pub fn save_rgba_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), PreviewError> {
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| PreviewError::Svg("Invalid RGBA buffer dimensions".into()))?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    img.save_with_format(path, ImageFormat::Png)?;
    Ok(())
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

    #[tokio::test]
    async fn generates_svg_svgz_and_webp_thumbnails() {
        let root = tmp_dir("svg-webp");
        let cache_root = root.join("cache");
        let cfg = ThumbnailConfig {
            size: ThumbnailSize::Large,
            cache_root: Some(cache_root),
            ..ThumbnailConfig::default()
        };
        let pool = ThumbnailPool::new(2);

        // 1. SVG vector image
        let svg_path = root.join("logo.svg");
        let svg_doc = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="200" height="100">
            <rect width="200" height="100" rx="12" fill="#3584e4"/>
            <circle cx="100" cy="50" r="32" fill="#f5c211"/>
        </svg>"##;
        std::fs::write(&svg_path, svg_doc).unwrap();

        let svg_thumb = pool.generate(svg_path, cfg.clone()).await.unwrap();
        assert_eq!(svg_thumb.width, 256);
        assert_eq!(svg_thumb.height, 128);
        assert!(svg_thumb.png_bytes.starts_with(b"\x89PNG"));

        // 2. Gzip-compressed SVGZ
        let svgz_path = root.join("compressed.svgz");
        {
            use flate2::Compression;
            use flate2::write::GzEncoder;
            use std::io::Write;
            let f = std::fs::File::create(&svgz_path).unwrap();
            let mut enc = GzEncoder::new(f, Compression::default());
            enc.write_all(svg_doc).unwrap();
            enc.finish().unwrap();
        }
        let svgz_thumb = pool.generate(svgz_path, cfg.clone()).await.unwrap();
        assert_eq!(svgz_thumb.width, 256);
        assert_eq!(svgz_thumb.height, 128);

        // 3. WebP image (with alpha)
        let webp_path = root.join("banner.webp");
        let img = RgbaImage::from_pixel(320, 160, Rgba([40, 200, 140, 220]));
        img.save_with_format(&webp_path, ImageFormat::WebP).unwrap();

        let webp_thumb = pool.generate(webp_path, cfg).await.unwrap();
        assert_eq!(webp_thumb.width, 256);
        assert_eq!(webp_thumb.height, 128);
        assert!(webp_thumb.png_bytes.starts_with(b"\x89PNG"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
