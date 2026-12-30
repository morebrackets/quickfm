use std::path::Path;

/// Cross-platform MIME database backed by XDG Shared MIME Info on Unix/Linux.
pub struct MimeDatabase {
    #[cfg(unix)]
    shared: xdg_mime::SharedMimeInfo,
}

impl Default for MimeDatabase {
    fn default() -> Self {
        Self::new()
    }
}

impl MimeDatabase {
    pub fn new() -> Self {
        Self {
            #[cfg(unix)]
            shared: xdg_mime::SharedMimeInfo::new(),
        }
    }

    /// Guesses a MIME type string (e.g. `"image/png"`, `"inode/directory"`, `"text/x-rust"`).
    pub fn guess_mime(&self, path: &Path, is_dir: bool) -> String {
        if is_dir {
            return "inode/directory".to_string();
        }

        #[cfg(unix)]
        {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let guesses = self.shared.get_mime_types_from_file_name(name);
                if let Some(first) = guesses.first() {
                    let s = first.to_string();
                    if s != "application/octet-stream" {
                        return s;
                    }
                }
            }
        }

        fallback_mime_by_ext(path).to_string()
    }

    /// Returns ordered freedesktop icon names for a MIME type.
    pub fn icon_candidates(&self, mime: &str, is_dir: bool) -> Vec<String> {
        if is_dir {
            return vec!["folder".to_string(), "inode-directory".to_string()];
        }

        let mut names = Vec::with_capacity(4);

        #[cfg(unix)]
        {
            if let Ok(parsed) = mime.parse() {
                for icon in self.shared.lookup_icon_names(&parsed) {
                    if !names.contains(&icon) {
                        names.push(icon);
                    }
                }
            }
        }

        let dashed = mime.replace('/', "-");
        if !names.contains(&dashed) {
            names.push(dashed);
        }

        if let Some((major, _)) = mime.split_once('/') {
            let generic = format!("{major}-x-generic");
            if !names.contains(&generic) {
                names.push(generic);
            }
        }

        if !names.iter().any(|n| n == "application-octet-stream") {
            names.push("text-x-generic".to_string());
        }

        names
    }
}

pub fn is_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "svgz" | "bmp" | "ico" | "tif" | "tiff"
    )
}

/// Returns true for images, videos, and PDFs eligible for XDG thumbnail generation.
pub fn is_thumbnailable_path(path: &Path) -> bool {
    if is_image_path(path) {
        return true;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "ogv" | "flv" | "wmv" | "ts" | "pdf"
    )
}

pub fn is_archive_path(path: &Path) -> bool {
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

fn fallback_mime_by_ext(path: &Path) -> &'static str {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return "application/octet-stream";
    };
    match ext.to_ascii_lowercase().as_str() {
        "rs" => "text/x-rust",
        "py" => "text/x-python",
        "js" | "mjs" => "text/javascript",
        "ts" | "tsx" => "text/typescript",
        "c" | "h" => "text/x-csrc",
        "cpp" | "cc" | "hpp" => "text/x-c++src",
        "go" => "text/x-go",
        "md" | "markdown" => "text/markdown",
        "toml" => "application/toml",
        "json" => "application/json",
        "yaml" | "yml" => "application/x-yaml",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "txt" | "log" => "text/plain",
        "sh" | "bash" | "zsh" => "application/x-shellscript",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "svgz" => "image/svg+xml-compressed",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "tar" => "application/x-tar",
        "gz" | "tgz" => "application/gzip",
        "zst" => "application/zstd",
        "xz" => "application/x-xz",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_common_mime_types_and_icons() {
        let db = MimeDatabase::new();
        assert_eq!(
            db.guess_mime(Path::new("/tmp/dir"), true),
            "inode/directory"
        );
        assert!(
            db.guess_mime(Path::new("photo.png"), false)
                .contains("image/png")
        );
        assert!(is_image_path(Path::new("photo.JPG")));
        assert!(is_image_path(Path::new("vector.svg")));
        assert!(is_image_path(Path::new("vector.svgz")));
        assert!(is_image_path(Path::new("banner.webp")));
        assert!(is_archive_path(Path::new("backup.tar.zst")));

        let icons = db.icon_candidates("inode/directory", true);
        assert!(icons.iter().any(|i| i == "folder"));
    }
}
