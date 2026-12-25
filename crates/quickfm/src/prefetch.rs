use quickfm_core::{FileEntry, SortSpec, list_directory_sync_filtered, sort_entries};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Default time-to-live for hover-prefetched and recently visited directory listings.
pub const DIR_CACHE_TTL: Duration = Duration::from_secs(10);
/// Maximum number of cached directories held in RAM simultaneously.
const MAX_CACHED_DIRS: usize = 48;
/// Skip caching giant directories to preserve low idle RSS.
const MAX_CACHED_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchSettings {
    pub show_hidden: bool,
    pub show_backup: bool,
    pub sort: SortSpec,
    pub group_by_kind: bool,
}

#[derive(Debug, Clone)]
struct CachedDirectory {
    entries: Vec<FileEntry>,
    hidden_count: usize,
    show_hidden: bool,
    show_backup: bool,
    sort: SortSpec,
    group_by_kind: bool,
    cached_at: Instant,
    last_used: Instant,
}

/// Shared, zero-message hover prefetcher & 10-second TTL LRU directory cache.
///
/// Triggered directly from `HoverPrefetch` widgets on pointer enter so hovering over
/// folders emits zero Iced `Message`s and causes zero UI redraws while pre-warming
/// sorted directory listings in the background.
pub struct DirPrefetcher {
    ttl: Duration,
    cache: Mutex<HashMap<PathBuf, CachedDirectory>>,
    settings: Mutex<PrefetchSettings>,
    pending: Mutex<Option<PathBuf>>,
    in_flight: Mutex<Option<PathBuf>>,
    notify: Notify,
    worker_started: AtomicBool,
}

impl DirPrefetcher {
    pub fn new(settings: PrefetchSettings) -> Arc<Self> {
        Self::with_ttl(settings, DIR_CACHE_TTL)
    }

    pub fn with_ttl(settings: PrefetchSettings, ttl: Duration) -> Arc<Self> {
        Arc::new(Self {
            ttl,
            cache: Mutex::new(HashMap::new()),
            settings: Mutex::new(settings),
            pending: Mutex::new(None),
            in_flight: Mutex::new(None),
            notify: Notify::new(),
            worker_started: AtomicBool::new(false),
        })
    }

    pub fn update_settings(&self, settings: PrefetchSettings) {
        if let Ok(mut guard) = self.settings.lock() {
            *guard = settings;
        }
    }

    /// Requests a background prefetch for `path` (non-blocking, replaces older unstarted hovers).
    pub fn request(self: &Arc<Self>, path: PathBuf) {
        let settings = match self.settings.lock() {
            Ok(g) => *g,
            Err(_) => return,
        };

        // Fast-path: already cached and fresh for the active visibility flags.
        if let Ok(cache) = self.cache.lock()
            && let Some(entry) = cache.get(&path)
            && entry.cached_at.elapsed() <= self.ttl
            && entry.show_hidden == settings.show_hidden
            && entry.show_backup == settings.show_backup
        {
            return;
        }

        if let Ok(flight) = self.in_flight.lock()
            && flight.as_ref() == Some(&path)
        {
            return;
        }

        if let Ok(mut pend) = self.pending.lock() {
            *pend = Some(path);
        }

        self.ensure_worker_started();
        self.notify.notify_one();
    }

    /// Returns a fresh cached listing (<= TTL) sorted for `settings`, or `None` on miss/expiry.
    pub fn get_fresh(
        &self,
        path: &Path,
        settings: &PrefetchSettings,
    ) -> Option<(Vec<FileEntry>, usize)> {
        let mut cache = self.cache.lock().ok()?;
        let entry = cache.get_mut(path)?;

        if entry.cached_at.elapsed() > self.ttl
            || entry.show_hidden != settings.show_hidden
            || entry.show_backup != settings.show_backup
        {
            cache.remove(path);
            return None;
        }

        if entry.sort != settings.sort || entry.group_by_kind != settings.group_by_kind {
            sort_entries(&mut entry.entries, settings.sort);
            if settings.group_by_kind {
                entry.entries.sort_by_key(entry_group_rank);
            }
            entry.sort = settings.sort;
            entry.group_by_kind = settings.group_by_kind;
        }

        entry.last_used = Instant::now();
        Some((entry.entries.clone(), entry.hidden_count))
    }

    /// Inserts an already-sorted directory listing into the bounded TTL cache.
    pub fn insert(
        &self,
        path: PathBuf,
        entries: Vec<FileEntry>,
        hidden_count: usize,
        settings: PrefetchSettings,
    ) {
        if entries.len() > MAX_CACHED_ENTRIES {
            return;
        }

        let Ok(mut cache) = self.cache.lock() else {
            return;
        };

        let now = Instant::now();
        cache.retain(|_, v| now.saturating_duration_since(v.cached_at) <= self.ttl);

        if cache.len() >= MAX_CACHED_DIRS
            && !cache.contains_key(&path)
            && let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest_key);
        }

        cache.insert(
            path,
            CachedDirectory {
                entries,
                hidden_count,
                show_hidden: settings.show_hidden,
                show_backup: settings.show_backup,
                sort: settings.sort,
                group_by_kind: settings.group_by_kind,
                cached_at: now,
                last_used: now,
            },
        );
    }

    /// Invalidates a specific directory (and its parent, if present).
    pub fn invalidate(&self, path: &Path) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.remove(path);
            if let Some(parent) = path.parent() {
                cache.remove(parent);
            }
        }
    }

    /// Clears the entire cache (called after mutating jobs, undo, bulk rename, etc.).
    pub fn invalidate_all(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
        if let Ok(mut pend) = self.pending.lock() {
            *pend = None;
        }
    }

    fn ensure_worker_started(self: &Arc<Self>) {
        if self.worker_started.load(Ordering::Acquire) {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if self
            .worker_started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let this = Arc::clone(self);
        handle.spawn(async move {
            loop {
                let next_path = this.pending.lock().ok().and_then(|mut g| g.take());
                let Some(path) = next_path else {
                    this.notify.notified().await;
                    continue;
                };

                let settings = match this.settings.lock() {
                    Ok(g) => *g,
                    Err(_) => continue,
                };

                // Re-check freshness before touching disk.
                let already_fresh = this.cache.lock().ok().is_some_and(|cache| {
                    cache.get(&path).is_some_and(|e| {
                        e.cached_at.elapsed() <= this.ttl
                            && e.show_hidden == settings.show_hidden
                            && e.show_backup == settings.show_backup
                    })
                });
                if already_fresh {
                    continue;
                }

                if let Ok(mut flight) = this.in_flight.lock() {
                    *flight = Some(path.clone());
                }

                let scan_path = path.clone();
                let scanned = tokio::task::spawn_blocking(move || {
                    let mut listing = list_directory_sync_filtered(
                        &scan_path,
                        settings.show_hidden,
                        settings.show_backup,
                    )
                    .ok()?;
                    if listing.entries.len() <= MAX_CACHED_ENTRIES {
                        sort_entries(&mut listing.entries, settings.sort);
                        if settings.group_by_kind {
                            listing.entries.sort_by_key(entry_group_rank);
                        }
                    }
                    Some(listing)
                })
                .await;

                if let Ok(mut flight) = this.in_flight.lock() {
                    *flight = None;
                }

                if let Ok(Some(listing)) = scanned {
                    this.insert(path, listing.entries, listing.hidden_count, settings);
                }
            }
        });
    }
}

pub fn entry_group_rank(e: &FileEntry) -> u8 {
    if e.is_directory() {
        return 0;
    }
    let ext = e.extension_lower();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tiff" => 1,
        "zip" | "tar" | "gz" | "tgz" | "zst" | "xz" | "7z" | "rar" => 2,
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "go" | "java" | "sh" | "toml" | "json"
        | "yaml" | "yml" => 3,
        "md" | "txt" | "pdf" | "doc" | "docx" | "odt" => 4,
        _ => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_settings() -> PrefetchSettings {
        PrefetchSettings {
            show_hidden: false,
            show_backup: false,
            sort: SortSpec::default(),
            group_by_kind: false,
        }
    }

    #[tokio::test]
    async fn prefetches_on_hover_serves_from_cache_and_expires_after_ttl() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-prefetch-test-{nanos}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("alpha.txt"), b"hello").unwrap();
        std::fs::write(root.join("beta.rs"), b"fn main() {}").unwrap();

        let settings = test_settings();
        let prefetcher = DirPrefetcher::with_ttl(settings, Duration::from_millis(180));

        assert!(prefetcher.get_fresh(&root, &settings).is_none());
        prefetcher.request(root.clone());

        // Wait briefly for the background worker to populate the cache.
        let mut hit = None;
        for _ in 0..30 {
            if let Some(res) = prefetcher.get_fresh(&root, &settings) {
                hit = Some(res);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (entries, _) = hit.expect("expected background hover prefetch hit");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "alpha.txt");

        // Invalidate explicitly clears the entry.
        prefetcher.invalidate(&root);
        assert!(prefetcher.get_fresh(&root, &settings).is_none());

        // Re-insert and verify TTL expiration.
        prefetcher.insert(root.clone(), entries, 0, settings);
        assert!(prefetcher.get_fresh(&root, &settings).is_some());
        tokio::time::sleep(Duration::from_millis(210)).await;
        assert!(prefetcher.get_fresh(&root, &settings).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }
}
