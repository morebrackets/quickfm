use ignore::{WalkBuilder, WalkState};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use quickfm_core::{EntryKind, FileEntry, glob_match};
use regex::RegexBuilder;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::mpsc;

const MAX_GREP_FILE_BYTES: u64 = 4 * 1024 * 1024;
const STREAM_BATCH_SIZE: usize = 32;
const STREAM_FLUSH_INTERVAL: Duration = Duration::from_millis(50);

/// High-level file category filter for recursive Find Files searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileTypeCategory {
    Images,
    Videos,
    Audio,
    Documents,
    Archives,
    Code,
}

impl FileTypeCategory {
    pub const ALL: &'static [Self] = &[
        Self::Images,
        Self::Videos,
        Self::Audio,
        Self::Documents,
        Self::Archives,
        Self::Code,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Images => "Images",
            Self::Videos => "Videos",
            Self::Audio => "Audio",
            Self::Documents => "Documents",
            Self::Archives => "Archives",
            Self::Code => "Code",
        }
    }

    pub fn matches_path(self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let list: &[&str] = match self {
            Self::Images => &[
                "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "tif", "tiff", "avif",
                "heic", "heif", "jxl",
            ],
            Self::Videos => &[
                "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "flv", "mpeg", "mpg", "ogv",
                "ts", "3gp",
            ],
            Self::Audio => &[
                "mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "aiff", "mid", "midi",
            ],
            Self::Documents => &[
                "pdf", "doc", "docx", "odt", "rtf", "txt", "md", "rst", "tex", "csv", "xls",
                "xlsx", "ods", "ppt", "pptx", "odp", "epub",
            ],
            Self::Archives => &[
                "zip", "tar", "gz", "tgz", "zst", "tzst", "xz", "txz", "bz2", "tbz2", "7z", "rar",
                "iso", "deb", "rpm",
            ],
            Self::Code => &[
                "rs", "py", "js", "ts", "jsx", "tsx", "c", "h", "cc", "cpp", "hpp", "go", "java",
                "kt", "swift", "rb", "php", "sh", "bash", "zsh", "fish", "html", "css", "scss",
                "json", "toml", "yaml", "yml", "xml", "sql", "lua", "zig", "nim", "nix", "cmake",
            ],
        };
        list.iter().any(|cand| ext.eq_ignore_ascii_case(cand))
    }
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub root: PathBuf,
    pub name_pattern: String,
    pub content_regex: Option<String>,
    pub file_types: Vec<FileTypeCategory>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub modified_within_days: Option<u64>,
    pub respect_gitignore: bool,
    pub include_hidden: bool,
    pub max_results: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            root: PathBuf::from("."),
            name_pattern: String::new(),
            content_regex: None,
            file_types: Vec::new(),
            min_size: None,
            max_size: None,
            modified_within_days: None,
            respect_gitignore: true,
            include_hidden: false,
            max_results: 2_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub entry: FileEntry,
    pub score: u32,
    pub matched_line: Option<(usize, String)>,
}

/// Incremental streaming events emitted by [`spawn_search_stream`].
#[derive(Debug, Clone)]
pub enum SearchStreamEvent {
    Batch(Vec<SearchHit>),
    Done { total: usize, cancelled: bool },
    Error(String),
}

/// Spawns a parallel recursive search on Tokio's blocking pool that streams hit batches
/// incrementally over an unbounded channel so results appear live in the UI.
pub fn spawn_search_stream(
    query: SearchQuery,
    cancel: Arc<AtomicBool>,
) -> mpsc::UnboundedReceiver<SearchStreamEvent> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::task::spawn_blocking(move || {
        search_files_streaming_sync(&query, &cancel, &tx);
    });
    rx
}

/// Runs a multi-threaded recursive search powered by `ignore` + `nucleo-matcher` + optional `regex`.
pub async fn search_files(
    query: SearchQuery,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<SearchHit>, String> {
    tokio::task::spawn_blocking(move || search_files_sync(&query, &cancel))
        .await
        .map_err(|e| e.to_string())?
}

fn search_files_streaming_sync(
    query: &SearchQuery,
    cancel: &Arc<AtomicBool>,
    tx: &mpsc::UnboundedSender<SearchStreamEvent>,
) {
    let pending: Arc<Mutex<(Vec<SearchHit>, Instant)>> = Arc::new(Mutex::new((
        Vec::with_capacity(STREAM_BATCH_SIZE),
        Instant::now(),
    )));
    let total_sent = Arc::new(AtomicUsize::new(0));

    let pending_cb = Arc::clone(&pending);
    let total_cb = Arc::clone(&total_sent);
    let tx_cb = tx.clone();

    let res = walk_search(query, cancel, move |hit| {
        if let Ok(mut guard) = pending_cb.lock() {
            guard.0.push(hit);
            if guard.0.len() >= STREAM_BATCH_SIZE || guard.1.elapsed() >= STREAM_FLUSH_INTERVAL {
                let batch = std::mem::replace(&mut guard.0, Vec::with_capacity(STREAM_BATCH_SIZE));
                guard.1 = Instant::now();
                let n = batch.len();
                total_cb.fetch_add(n, Ordering::Relaxed);
                let _ = tx_cb.send(SearchStreamEvent::Batch(batch));
            }
        }
    });

    match res {
        Ok(()) => {
            if let Ok(mut guard) = pending.lock()
                && !guard.0.is_empty()
            {
                let batch = std::mem::take(&mut guard.0);
                total_sent.fetch_add(batch.len(), Ordering::Relaxed);
                let _ = tx.send(SearchStreamEvent::Batch(batch));
            }
            let _ = tx.send(SearchStreamEvent::Done {
                total: total_sent.load(Ordering::Relaxed),
                cancelled: cancel.load(Ordering::Relaxed),
            });
        }
        Err(err) => {
            let _ = tx.send(SearchStreamEvent::Error(err));
        }
    }
}

pub fn search_files_sync(
    query: &SearchQuery,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<SearchHit>, String> {
    let hits: Arc<Mutex<Vec<SearchHit>>> = Arc::new(Mutex::new(Vec::new()));
    let hits_cb = Arc::clone(&hits);
    walk_search(query, cancel, move |hit| {
        if let Ok(mut guard) = hits_cb.lock() {
            guard.push(hit);
        }
    })?;

    let mut results = Arc::try_unwrap(hits)
        .map(|m| m.into_inner().unwrap_or_default())
        .unwrap_or_else(|arc| arc.lock().map(|g| g.clone()).unwrap_or_default());

    results.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.entry.path.cmp(&b.entry.path))
    });
    Ok(results)
}

fn walk_search<F>(query: &SearchQuery, cancel: &Arc<AtomicBool>, on_hit: F) -> Result<(), String>
where
    F: Fn(SearchHit) + Send + Sync + 'static,
{
    if !query.root.is_dir() {
        return Err(format!(
            "Search root is not a directory: {}",
            query.root.display()
        ));
    }

    let content_re = match query
        .content_regex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(expr) => Some(
            RegexBuilder::new(expr)
                .case_insensitive(true)
                .build()
                .map_err(|e| format!("Invalid content regex: {e}"))?,
        ),
        None => None,
    };

    let cutoff_time = query
        .modified_within_days
        .and_then(|days| SystemTime::now().checked_sub(Duration::from_secs(days * 86_400)));

    let name_trimmed = query.name_pattern.trim().to_string();
    let is_glob = name_trimmed.contains('*') || name_trimmed.contains('?');
    let glob_lower = name_trimmed.to_lowercase();
    let max_results = query.max_results.max(1);
    let file_types = Arc::new(query.file_types.clone());
    let on_hit = Arc::new(on_hit);

    let hit_count = Arc::new(AtomicUsize::new(0));

    let mut builder = WalkBuilder::new(&query.root);
    builder
        .hidden(!query.include_hidden)
        .git_ignore(query.respect_gitignore)
        .git_global(query.respect_gitignore)
        .git_exclude(query.respect_gitignore)
        .ignore(query.respect_gitignore)
        .follow_links(false);

    let walker = builder.build_parallel();

    walker.run(|| {
        let cancel = Arc::clone(cancel);
        let hit_count = Arc::clone(&hit_count);
        let name_trimmed = name_trimmed.clone();
        let glob_lower = glob_lower.clone();
        let content_re = content_re.clone();
        let file_types = Arc::clone(&file_types);
        let on_hit = Arc::clone(&on_hit);
        let min_size = query.min_size;
        let max_size = query.max_size;
        let root = query.root.clone();

        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let pattern = if !name_trimmed.is_empty() && !is_glob {
            Some(Pattern::parse(
                &name_trimmed,
                CaseMatching::Smart,
                Normalization::Smart,
            ))
        } else {
            None
        };
        let mut utf32_buf = Vec::new();

        Box::new(move |entry_res| {
            if cancel.load(Ordering::Relaxed) || hit_count.load(Ordering::Relaxed) >= max_results {
                return WalkState::Quit;
            }

            let Ok(dent) = entry_res else {
                return WalkState::Continue;
            };
            let path = dent.path();
            if path == root {
                return WalkState::Continue;
            }

            if !file_types.is_empty() {
                let is_dir_fast = dent.file_type().is_some_and(|ft| ft.is_dir());
                if is_dir_fast || !file_types.iter().any(|cat| cat.matches_path(path)) {
                    return WalkState::Continue;
                }
            }

            let file_name = dent.file_name().to_string_lossy().into_owned();
            let score = if name_trimmed.is_empty() {
                1
            } else if is_glob {
                if glob_match(&glob_lower, &file_name.to_lowercase()) {
                    100
                } else {
                    return WalkState::Continue;
                }
            } else if let Some(ref pat) = pattern {
                let hay = Utf32Str::new(&file_name, &mut utf32_buf);
                match pat.score(hay, &mut matcher) {
                    Some(s) => s,
                    None => return WalkState::Continue,
                }
            } else {
                1
            };

            let Ok(meta) = dent.metadata() else {
                return WalkState::Continue;
            };
            let is_dir = meta.is_dir();
            if !file_types.is_empty() && is_dir {
                return WalkState::Continue;
            }
            let size = meta.len();
            let modified = meta.modified().ok();

            // If content search is specified, skip directories and oversized files
            if content_re.is_some() && (is_dir || size > MAX_GREP_FILE_BYTES) {
                return WalkState::Continue;
            }
            if let Some(min) = min_size
                && (is_dir || size < min)
            {
                return WalkState::Continue;
            }
            if let Some(max) = max_size
                && (is_dir || size > max)
            {
                return WalkState::Continue;
            }
            if let Some(cutoff) = cutoff_time
                && modified.is_none_or(|m| m < cutoff)
            {
                return WalkState::Continue;
            }

            let matched_line = if let Some(ref re) = content_re {
                match grep_first_match(path, re) {
                    Some(m) => Some(m),
                    None => return WalkState::Continue,
                }
            } else {
                None
            };

            let prev = hit_count.fetch_add(1, Ordering::Relaxed);
            if prev >= max_results {
                return WalkState::Quit;
            }

            let entry = FileEntry {
                name: file_name.clone(),
                path: path.to_path_buf(),
                kind: if meta.file_type().is_symlink() {
                    EntryKind::Symlink
                } else if is_dir {
                    EntryKind::Directory
                } else if meta.is_file() {
                    EntryKind::File
                } else {
                    EntryKind::Other
                },
                is_dir_target: is_dir,
                size,
                modified,
                created: meta.created().ok(),
                is_hidden: file_name.starts_with('.'),
                is_backup: file_name.ends_with('~'),
                is_symlink: meta.file_type().is_symlink(),
                symlink_target: None,
                mode: None,
                owner: None,
                mime_type: None,
                access: quickfm_core::classify_metadata_access(Some(&meta), is_dir),
            };

            on_hit(SearchHit {
                entry,
                score,
                matched_line,
            });

            WalkState::Continue
        })
    });

    Ok(())
}

fn grep_first_match(path: &Path, re: &regex::Regex) -> Option<(usize, String)> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    let mut line_no = 0usize;

    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).ok()?;
        if n == 0 {
            break;
        }
        line_no += 1;
        // Skip binary files quickly if NUL byte appears in the first line
        if line_no == 1 && buf.contains(&0) {
            return None;
        }
        let line = String::from_utf8_lossy(&buf);
        if re.is_match(&line) {
            let trimmed = line.trim().chars().take(120).collect();
            return Some((line_no, trimmed));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[tokio::test]
    async fn parallel_search_with_name_content_and_size_filters() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-find-{nanos}"));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/engine.rs"), "pub fn turbo_sort() {}\n").unwrap();
        std::fs::write(root.join("src/notes.txt"), "nothing special here\n").unwrap();

        let query = SearchQuery {
            root: root.clone(),
            name_pattern: "*.rs".into(),
            content_regex: Some("turbo_sort".into()),
            min_size: Some(5),
            ..SearchQuery::default()
        };

        let hits = search_files(query, Arc::new(AtomicBool::new(false)))
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entry.name, "engine.rs");
        assert_eq!(hits[0].matched_line.as_ref().map(|(l, _)| *l), Some(1));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn file_type_categories_and_streaming_search() {
        assert!(FileTypeCategory::Images.matches_path(Path::new("photo.WEBP")));
        assert!(FileTypeCategory::Videos.matches_path(Path::new("clip.mkv")));
        assert!(FileTypeCategory::Audio.matches_path(Path::new("track.flac")));
        assert!(FileTypeCategory::Documents.matches_path(Path::new("report.pdf")));
        assert!(FileTypeCategory::Archives.matches_path(Path::new("bundle.7z")));
        assert!(FileTypeCategory::Code.matches_path(Path::new("main.rs")));
        assert!(!FileTypeCategory::Images.matches_path(Path::new("main.rs")));

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-stream-{nanos}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("pic.png"), b"png").unwrap();
        std::fs::write(root.join("doc.pdf"), b"pdf").unwrap();
        std::fs::write(root.join("lib.rs"), b"fn main() {}").unwrap();

        let query = SearchQuery {
            root: root.clone(),
            file_types: vec![FileTypeCategory::Images, FileTypeCategory::Documents],
            ..SearchQuery::default()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let mut rx = spawn_search_stream(query, cancel);

        let mut collected = Vec::new();
        let mut done_total = None;
        while let Some(ev) = rx.recv().await {
            match ev {
                SearchStreamEvent::Batch(hits) => collected.extend(hits),
                SearchStreamEvent::Done { total, cancelled } => {
                    assert!(!cancelled);
                    done_total = Some(total);
                }
                SearchStreamEvent::Error(e) => panic!("unexpected search error: {e}"),
            }
        }
        assert_eq!(done_total, Some(2));
        assert_eq!(collected.len(), 2);
        assert!(collected.iter().all(|h| h.entry.name != "lib.rs"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
