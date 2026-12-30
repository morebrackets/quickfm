use crate::thumbnail::{PreviewError, decode_raster_image, is_svg_path, render_svg_to_png};
use flate2::read::GzDecoder;
use image::ImageFormat;
use quickfm_core::format_unix_mode;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;
use syntect::easy::HighlightLines;
use syntect::highlighting::ThemeSet;
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

const MAX_TEXT_HEAD_BYTES: usize = 128 * 1024;
const MAX_TEXT_LINES: usize = 350;
const MAX_IMAGE_PREVIEW_BYTES: u64 = 48 * 1024 * 1024;
const MAX_PREVIEW_DIM: u32 = 1600;
const MAX_ARCHIVE_PEEK_ENTRIES: usize = 250;

static SYNTECT_ASSETS: OnceLock<(SyntaxSet, ThemeSet)> = OnceLock::new();

fn syntect_assets() -> &'static (SyntaxSet, ThemeSet) {
    SYNTECT_ASSETS.get_or_init(|| {
        (
            SyntaxSet::load_defaults_newlines(),
            ThemeSet::load_defaults(),
        )
    })
}

#[derive(Debug, Clone)]
pub struct HighlightedSpan {
    pub rgb: (u8, u8, u8),
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct HighlightedLine {
    pub line_number: usize,
    pub spans: Vec<HighlightedSpan>,
}

#[derive(Debug, Clone)]
pub struct ArchivePeekEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub enum PreviewBody {
    Image {
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
        color_info: String,
    },
    Code {
        language: String,
        lines: Vec<HighlightedLine>,
        truncated: bool,
    },
    Archive {
        format: String,
        total_entries: usize,
        total_uncompressed: u64,
        entries: Vec<ArchivePeekEntry>,
    },
    Directory {
        item_count: usize,
        sample_names: Vec<String>,
    },
    Binary {
        hex_head: String,
    },
}

#[derive(Debug, Clone)]
pub struct QuickLookPreview {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub permissions: String,
    pub symlink_target: Option<PathBuf>,
    pub body: PreviewBody,
}

/// Generates a Quick Look / Inspector preview off the UI thread.
pub async fn load_quick_look(
    path: PathBuf,
    dark_theme: bool,
) -> Result<QuickLookPreview, PreviewError> {
    tokio::task::spawn_blocking(move || load_quick_look_sync(&path, dark_theme))
        .await
        .map_err(|e| PreviewError::TaskJoin(e.to_string()))?
}

pub fn load_quick_look_sync(
    path: &Path,
    dark_theme: bool,
) -> Result<QuickLookPreview, PreviewError> {
    let sym_meta = std::fs::symlink_metadata(path)?;
    let is_symlink = sym_meta.file_type().is_symlink();
    let symlink_target = if is_symlink {
        std::fs::read_link(path).ok()
    } else {
        None
    };
    let meta = std::fs::metadata(path).unwrap_or(sym_meta);
    let is_dir = meta.is_dir();
    let size = meta.len();
    let modified = meta.modified().ok();
    let created = meta.created().ok();
    let permissions = unix_perms(&meta, is_dir, is_symlink);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let body = if is_dir {
        preview_directory(path)?
    } else if is_image_ext(path) && size <= MAX_IMAGE_PREVIEW_BYTES {
        preview_image(path).unwrap_or_else(|_| preview_binary_head(path))
    } else if is_archive_ext(path) {
        preview_archive(path).unwrap_or_else(|_| preview_binary_head(path))
    } else {
        preview_text_or_binary(path, size, dark_theme)?
    };

    Ok(QuickLookPreview {
        path: path.to_path_buf(),
        name,
        size,
        modified,
        created,
        permissions,
        symlink_target,
        body,
    })
}

fn preview_directory(path: &Path) -> Result<PreviewBody, PreviewError> {
    let mut names = Vec::new();
    let mut total = 0usize;
    for entry in std::fs::read_dir(path)?.flatten() {
        total += 1;
        if names.len() < 40 {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    Ok(PreviewBody::Directory {
        item_count: total,
        sample_names: names,
    })
}

fn preview_image(path: &Path) -> Result<PreviewBody, PreviewError> {
    if is_svg_path(path) {
        let (png_bytes, _, _, orig_w, orig_h) = render_svg_to_png(path, MAX_PREVIEW_DIM)?;
        return Ok(PreviewBody::Image {
            png_bytes,
            width: orig_w,
            height: orig_h,
            color_info: "SVG Vector".to_string(),
        });
    }

    let (img, color_info) = decode_raster_image(path)?;
    let orig_w = img.width();
    let orig_h = img.height();

    let display = if orig_w > MAX_PREVIEW_DIM || orig_h > MAX_PREVIEW_DIM {
        img.resize(
            MAX_PREVIEW_DIM,
            MAX_PREVIEW_DIM,
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };

    let mut png_bytes = Vec::new();
    display.write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)?;

    Ok(PreviewBody::Image {
        png_bytes,
        width: orig_w,
        height: orig_h,
        color_info,
    })
}

fn preview_archive(path: &Path) -> Result<PreviewBody, PreviewError> {
    let lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if lower.ends_with(".zip") {
        let file = File::open(path)?;
        let mut archive = zip::ZipArchive::new(file).map_err(|_| PreviewError::Unsupported)?;
        let total = archive.len();
        let mut total_uncompressed = 0u64;
        let mut entries = Vec::new();
        for i in 0..total {
            if let Ok(item) = archive.by_index(i) {
                total_uncompressed = total_uncompressed.saturating_add(item.size());
                if entries.len() < MAX_ARCHIVE_PEEK_ENTRIES {
                    let name = item
                        .name()
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(item.name_raw()).into_owned());
                    entries.push(ArchivePeekEntry {
                        name,
                        size: item.size(),
                        is_dir: item.is_dir(),
                    });
                }
            }
        }
        return Ok(PreviewBody::Archive {
            format: "ZIP Archive".to_string(),
            total_entries: total,
            total_uncompressed,
            entries,
        });
    }

    if lower.ends_with(".tar") {
        let file = File::open(path)?;
        return peek_tar(tar::Archive::new(file), "TAR Archive");
    }
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let file = File::open(path)?;
        return peek_tar(tar::Archive::new(GzDecoder::new(file)), "TAR.GZ Archive");
    }
    if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
        let file = File::open(path)?;
        let dec = zstd::stream::read::Decoder::new(file)?;
        return peek_tar(tar::Archive::new(dec), "TAR.ZST Archive");
    }

    Err(PreviewError::Unsupported)
}

fn peek_tar<R: Read>(mut archive: tar::Archive<R>, fmt: &str) -> Result<PreviewBody, PreviewError> {
    let mut total_entries = 0usize;
    let mut total_uncompressed = 0u64;
    let mut entries = Vec::new();

    for entry in archive.entries()?.flatten() {
        total_entries += 1;
        let size = entry.header().size().unwrap_or(0);
        let is_dir = entry.header().entry_type().is_dir();
        total_uncompressed = total_uncompressed.saturating_add(size);
        if entries.len() < MAX_ARCHIVE_PEEK_ENTRIES {
            let name = entry
                .path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "<invalid path>".into());
            entries.push(ArchivePeekEntry { name, size, is_dir });
        }
    }

    Ok(PreviewBody::Archive {
        format: fmt.to_string(),
        total_entries,
        total_uncompressed,
        entries,
    })
}

fn preview_text_or_binary(
    path: &Path,
    total_size: u64,
    dark_theme: bool,
) -> Result<PreviewBody, PreviewError> {
    let file = File::open(path)?;
    let mut buf = Vec::with_capacity(MAX_TEXT_HEAD_BYTES.min(total_size as usize));
    file.take(MAX_TEXT_HEAD_BYTES as u64)
        .read_to_end(&mut buf)?;

    // Treat as binary if NUL bytes appear in sample
    if buf.iter().take(4096).any(|&b| b == 0) {
        return Ok(PreviewBody::Binary {
            hex_head: format_hex_dump(&buf[..buf.len().min(512)]),
        });
    }

    let text = String::from_utf8_lossy(&buf);
    let (ps, ts) = syntect_assets();
    let syntax = ps
        .find_syntax_for_file(path)
        .ok()
        .flatten()
        .unwrap_or_else(|| ps.find_syntax_plain_text());
    let theme_name = if dark_theme {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    let theme = ts
        .themes
        .get(theme_name)
        .or_else(|| ts.themes.values().next())
        .expect("syntect default themes should be non-empty");

    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut lines = Vec::new();
    let mut truncated = total_size > MAX_TEXT_HEAD_BYTES as u64;

    for (idx, line) in LinesWithEndings::from(&text).enumerate() {
        if idx >= MAX_TEXT_LINES {
            truncated = true;
            break;
        }
        let regions = highlighter.highlight_line(line, ps).unwrap_or_default();
        let spans = regions
            .into_iter()
            .map(|(style, chunk)| HighlightedSpan {
                rgb: (style.foreground.r, style.foreground.g, style.foreground.b),
                text: chunk.trim_end_matches(['\r', '\n']).to_string(),
            })
            .collect();
        lines.push(HighlightedLine {
            line_number: idx + 1,
            spans,
        });
    }

    Ok(PreviewBody::Code {
        language: syntax.name.clone(),
        lines,
        truncated,
    })
}

fn preview_binary_head(path: &Path) -> PreviewBody {
    let mut buf = [0u8; 512];
    let n = File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    PreviewBody::Binary {
        hex_head: format_hex_dump(&buf[..n]),
    }
}

fn format_hex_dump(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (row_idx, chunk) in bytes.chunks(16).enumerate() {
        let _ = write!(&mut out, "{:04x}: ", row_idx * 16);
        for b in chunk {
            let _ = write!(&mut out, "{b:02x} ");
        }
        for _ in chunk.len()..16 {
            out.push_str("   ");
        }
        out.push(' ');
        for &b in chunk {
            let ch = if (0x20..=0x7e).contains(&b) {
                b as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "webp"
                    | "svg"
                    | "svgz"
                    | "bmp"
                    | "ico"
                    | "tif"
                    | "tiff"
            )
        })
}

fn is_archive_ext(path: &Path) -> bool {
    let lower = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    lower.ends_with(".zip")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tzst")
}

fn unix_perms(meta: &std::fs::Metadata, is_dir: bool, is_symlink: bool) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format_unix_mode(meta.mode() & 0o7777, is_dir, is_symlink)
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, is_dir, is_symlink);
        "--".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::UNIX_EPOCH;

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-ql-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn highlights_rust_code_and_peeks_zip_archive() {
        let root = tmp_dir("codezip");
        let rs_file = root.join("demo.rs");
        std::fs::write(&rs_file, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();

        let code_preview = load_quick_look_sync(&rs_file, true).unwrap();
        match code_preview.body {
            PreviewBody::Code {
                language, lines, ..
            } => {
                assert!(language.to_lowercase().contains("rust"));
                assert_eq!(lines.len(), 3);
            }
            other => panic!("expected Code preview, got {other:?}"),
        }

        // Create a real ZIP archive and peek into it
        let zip_path = root.join("bundle.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("hello.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"archived content").unwrap();
            writer.finish().unwrap();
        }

        let arc_preview = load_quick_look_sync(&zip_path, true).unwrap();
        match arc_preview.body {
            PreviewBody::Archive {
                total_entries,
                entries,
                ..
            } => {
                assert_eq!(total_entries, 1);
                assert_eq!(entries[0].name, "hello.txt");
            }
            other => panic!("expected Archive preview, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn quick_look_renders_svg_and_webp_as_images() {
        let root = tmp_dir("imgpreview");
        let svg_path = root.join("icon.svg");
        std::fs::write(
            &svg_path,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#2ec27e"/></svg>"##,
        )
        .unwrap();

        let svg_ql = load_quick_look_sync(&svg_path, true).unwrap();
        match svg_ql.body {
            PreviewBody::Image {
                png_bytes,
                width,
                height,
                color_info,
            } => {
                assert!(png_bytes.starts_with(b"\x89PNG"));
                assert_eq!((width, height), (64, 64));
                assert_eq!(color_info, "SVG Vector");
            }
            other => panic!("expected Image preview for SVG, got {other:?}"),
        }

        let webp_path = root.join("shot.webp");
        let img = image::RgbaImage::from_pixel(90, 45, image::Rgba([220, 80, 40, 255]));
        img.save_with_format(&webp_path, ImageFormat::WebP).unwrap();

        let webp_ql = load_quick_look_sync(&webp_path, true).unwrap();
        match webp_ql.body {
            PreviewBody::Image {
                png_bytes,
                width,
                height,
                ..
            } => {
                assert!(png_bytes.starts_with(b"\x89PNG"));
                assert_eq!((width, height), (90, 45));
            }
            other => panic!("expected Image preview for WebP, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
