use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(120);

/// Watches a dynamic set of open directories and emits debounced change notifications.
pub struct DirectoryWatcher {
    watcher: RecommendedWatcher,
    watched: HashSet<PathBuf>,
}

impl DirectoryWatcher {
    /// Creates a new debounced watcher that sends changed directory paths over `tx`.
    pub fn new(tx: mpsc::UnboundedSender<PathBuf>) -> Result<Self, notify::Error> {
        Self::with_debounce(tx, DEFAULT_DEBOUNCE)
    }

    pub fn with_debounce(
        tx: mpsc::UnboundedSender<PathBuf>,
        debounce: Duration,
    ) -> Result<Self, notify::Error> {
        let pending: Arc<Mutex<HashMap<PathBuf, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_cb = Arc::clone(&pending);

        // Background flusher thread wakes only when pending map is populated or every 40ms
        // while changes are in flight; uses a condvar so idle CPU usage is 0%.
        let notify_pair = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let notify_cb = Arc::clone(&notify_pair);

        std::thread::Builder::new()
            .name("quickfm-watch-debounce".into())
            .spawn(move || {
                let (lock, cvar) = &*notify_pair;
                loop {
                    {
                        let mut has_work = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !*has_work {
                            has_work = cvar.wait(has_work).unwrap_or_else(|e| e.into_inner());
                        }
                    }

                    std::thread::sleep(debounce);

                    let mut to_emit = Vec::new();
                    let now = Instant::now();
                    let still_pending = {
                        let mut map = pending.lock().unwrap_or_else(|e| e.into_inner());
                        map.retain(|dir, last_seen| {
                            if now.duration_since(*last_seen) >= debounce {
                                to_emit.push(dir.clone());
                                false
                            } else {
                                true
                            }
                        });
                        !map.is_empty()
                    };

                    for dir in to_emit {
                        if tx.send(dir).is_err() {
                            return;
                        }
                    }

                    if !still_pending {
                        let mut has_work = lock.lock().unwrap_or_else(|e| e.into_inner());
                        *has_work = false;
                    }
                }
            })
            .ok();

        let watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else {
                return;
            };
            if event.kind.is_access() {
                return;
            }
            let now = Instant::now();
            let mut dirs = Vec::new();
            let is_removal_or_rename = event.kind.is_remove()
                || matches!(
                    event.kind,
                    notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                );
            for path in event.paths {
                if path.is_dir() || is_removal_or_rename || !path.exists() {
                    dirs.push(path.clone());
                }
                if let Some(parent) = path.parent() {
                    dirs.push(parent.to_path_buf());
                }
            }
            if dirs.is_empty() {
                return;
            }
            {
                let mut map = pending_cb.lock().unwrap_or_else(|e| e.into_inner());
                for d in dirs {
                    map.insert(d, now);
                }
            }
            let (lock, cvar) = &*notify_cb;
            let mut has_work = lock.lock().unwrap_or_else(|e| e.into_inner());
            *has_work = true;
            cvar.notify_one();
        })?;

        Ok(Self {
            watcher,
            watched: HashSet::new(),
        })
    }

    /// Reconciles the watched directories to exactly `dirs`.
    pub fn sync_directories(&mut self, dirs: &[PathBuf]) {
        let desired: HashSet<PathBuf> = dirs.iter().filter(|d| d.is_dir()).cloned().collect();

        let to_remove: Vec<PathBuf> = self.watched.difference(&desired).cloned().collect();
        for dir in to_remove {
            let _ = self.watcher.unwatch(&dir);
            self.watched.remove(&dir);
        }

        let to_add: Vec<PathBuf> = desired.difference(&self.watched).cloned().collect();
        for dir in to_add {
            if self
                .watcher
                .watch(&dir, RecursiveMode::NonRecursive)
                .is_ok()
            {
                self.watched.insert(dir);
            }
        }
    }

    pub fn watched_count(&self) -> usize {
        self.watched.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn emits_debounced_notification_on_external_file_creation() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("quickfm-watch-{nanos}"));
        std::fs::create_dir_all(&root).unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut watcher = DirectoryWatcher::with_debounce(tx, Duration::from_millis(50)).unwrap();
        watcher.sync_directories(std::slice::from_ref(&root));
        assert_eq!(watcher.watched_count(), 1);

        // Trigger multiple rapid mutations
        std::fs::write(root.join("a.txt"), b"1").unwrap();
        std::fs::write(root.join("b.txt"), b"2").unwrap();

        let changed = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("watcher timed out")
            .expect("watcher channel closed");
        assert_eq!(changed, root);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn emits_notification_when_watched_directory_is_deleted() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let parent = std::env::temp_dir().join(format!("quickfm-watch-del-{nanos}"));
        let target = parent.join("kalshi");
        std::fs::create_dir_all(&target).unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut watcher = DirectoryWatcher::with_debounce(tx, Duration::from_millis(50)).unwrap();
        watcher.sync_directories(&[target.clone(), parent.clone()]);

        std::fs::remove_dir_all(&target).unwrap();

        let changed = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("watcher timed out on directory delete")
            .expect("watcher channel closed");
        assert!(changed == target || changed == parent);

        let _ = std::fs::remove_dir_all(&parent);
    }
}
