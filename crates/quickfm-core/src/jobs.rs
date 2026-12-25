use crate::error::CoreError;
use crate::fs::{
    create_directory, create_empty_file, create_from_template, create_symlink, delete_entry,
    rename_entry, unique_auto_rename_path,
};
use crate::undo::UndoAction;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};
use tokio::sync::{mpsc, oneshot, watch};

pub type JobId = u64;

#[derive(Debug, Clone)]
pub enum JobSpec {
    Copy {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    Trash {
        targets: Vec<PathBuf>,
    },
    PermanentDelete {
        targets: Vec<PathBuf>,
    },
    CreateDir {
        parent: PathBuf,
        name: String,
    },
    CreateFile {
        parent: PathBuf,
        name: String,
        template: Option<PathBuf>,
    },
    CreateSymlink {
        target: PathBuf,
        link_path: PathBuf,
    },
    Rename {
        from: PathBuf,
        new_name: String,
    },
}

impl JobSpec {
    pub fn title(&self) -> String {
        match self {
            Self::Copy { sources, dest_dir } => {
                format!("Copy {} item(s) to {}", sources.len(), short_name(dest_dir))
            }
            Self::Move { sources, dest_dir } => {
                format!("Move {} item(s) to {}", sources.len(), short_name(dest_dir))
            }
            Self::Trash { targets } => format!("Move {} item(s) to Trash", targets.len()),
            Self::PermanentDelete { targets } => {
                format!("Permanently delete {} item(s)", targets.len())
            }
            Self::CreateDir { name, .. } => format!("Create folder '{name}'"),
            Self::CreateFile { name, .. } => format!("Create file '{name}'"),
            Self::CreateSymlink { link_path, .. } => {
                format!("Create symlink '{}'", short_name(link_path))
            }
            Self::Rename { new_name, .. } => format!("Rename to '{new_name}'"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct JobProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub items_done: usize,
    pub items_total: usize,
    pub current_item: String,
    pub speed_bytes_per_sec: u64,
    pub eta_seconds: Option<u64>,
}

impl JobProgress {
    pub fn fraction(&self) -> f32 {
        if self.bytes_total > 0 {
            (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
        } else if self.items_total > 0 {
            (self.items_done as f64 / self.items_total as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConflictInfo {
    pub source: PathBuf,
    pub dest: PathBuf,
    pub source_size: u64,
    pub dest_size: u64,
    pub source_modified: Option<SystemTime>,
    pub dest_modified: Option<SystemTime>,
    pub source_is_dir: bool,
    pub dest_is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAction {
    Overwrite,
    OverwriteIfNewer,
    Skip,
    AutoRename,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictResolution {
    pub action: ConflictAction,
    pub apply_to_all: bool,
}

#[derive(Debug)]
pub struct ConflictPrompt {
    pub job_id: JobId,
    pub info: ConflictInfo,
    pub responder: oneshot::Sender<ConflictResolution>,
}

#[derive(Debug)]
pub enum JobEvent {
    Progress {
        job_id: JobId,
        progress: JobProgress,
    },
    Conflict(ConflictPrompt),
    Finished {
        job_id: JobId,
        result: Result<JobOutcome, String>,
    },
}

#[derive(Debug, Clone)]
pub struct JobOutcome {
    pub summary: String,
    pub undo: Option<UndoAction>,
    pub affected_paths: Vec<PathBuf>,
}

/// Control handle kept by the UI to pause, resume, or cancel a running background job.
#[derive(Debug, Clone)]
pub struct JobControl {
    cancelled: Arc<AtomicBool>,
    paused_tx: watch::Sender<bool>,
}

impl JobControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let _ = self.paused_tx.send(false);
    }

    pub fn set_paused(&self, paused: bool) {
        let _ = self.paused_tx.send(paused);
    }

    pub fn is_paused(&self) -> bool {
        *self.paused_tx.borrow()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Lists template files from XDG `~/Templates` for the *Create New* menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTemplate {
    pub label: String,
    pub path: PathBuf,
}

pub fn list_templates() -> Vec<FileTemplate> {
    let Some(dir) = dirs::template_dir() else {
        return Vec::new();
    };
    list_templates_in(&dir)
}

pub fn list_templates_in(dir: &Path) -> Vec<FileTemplate> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<FileTemplate> = read_dir
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.is_file() {
                let label = e.file_name().to_string_lossy().into_owned();
                if !label.starts_with('.') {
                    return Some(FileTemplate { label, path });
                }
            }
            None
        })
        .collect();
    out.sort_by_key(|a| a.label.to_lowercase());
    out
}

/// Spawns a job on a dedicated blocking pool worker, streaming progress/conflict/finish events.
pub fn spawn_job(
    job_id: JobId,
    spec: JobSpec,
    event_tx: mpsc::UnboundedSender<JobEvent>,
) -> JobControl {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (paused_tx, paused_rx) = watch::channel(false);

    let control = JobControl {
        cancelled: Arc::clone(&cancelled),
        paused_tx,
    };

    tokio::task::spawn_blocking(move || {
        let ctx = WorkerCtx {
            job_id,
            cancelled,
            paused_rx,
            event_tx: event_tx.clone(),
            apply_all_conflict: None,
            started_at: Instant::now(),
            last_emit: Instant::now(),
            progress: JobProgress::default(),
        };

        let result = run_job_blocking(spec, ctx).map_err(|e| e.to_string());
        let _ = event_tx.send(JobEvent::Finished { job_id, result });
    });

    control
}

struct WorkerCtx {
    job_id: JobId,
    cancelled: Arc<AtomicBool>,
    paused_rx: watch::Receiver<bool>,
    event_tx: mpsc::UnboundedSender<JobEvent>,
    apply_all_conflict: Option<ConflictAction>,
    started_at: Instant,
    last_emit: Instant,
    progress: JobProgress,
}

impl WorkerCtx {
    fn check_pause_and_cancel(&self) -> Result<(), CoreError> {
        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(CoreError::Cancelled);
            }
            if !*self.paused_rx.borrow() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }

    fn emit_progress(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_emit).as_millis() < 60 {
            return;
        }
        self.last_emit = now;
        let elapsed = now.duration_since(self.started_at).as_secs_f64().max(0.001);
        let speed = (self.progress.bytes_done as f64 / elapsed) as u64;
        self.progress.speed_bytes_per_sec = speed;
        self.progress.eta_seconds =
            if speed > 0 && self.progress.bytes_total > self.progress.bytes_done {
                Some((self.progress.bytes_total - self.progress.bytes_done) / speed)
            } else {
                None
            };

        let _ = self.event_tx.send(JobEvent::Progress {
            job_id: self.job_id,
            progress: self.progress.clone(),
        });
    }

    fn resolve_conflict(
        &mut self,
        source: &Path,
        dest: &Path,
    ) -> Result<ConflictAction, CoreError> {
        if let Some(action) = self.apply_all_conflict {
            return Ok(action);
        }

        let src_meta = std::fs::symlink_metadata(source).ok();
        let dst_meta = std::fs::symlink_metadata(dest).ok();
        let info = ConflictInfo {
            source: source.to_path_buf(),
            dest: dest.to_path_buf(),
            source_size: src_meta.as_ref().map(|m| m.len()).unwrap_or(0),
            dest_size: dst_meta.as_ref().map(|m| m.len()).unwrap_or(0),
            source_modified: src_meta.as_ref().and_then(|m| m.modified().ok()),
            dest_modified: dst_meta.as_ref().and_then(|m| m.modified().ok()),
            source_is_dir: src_meta.as_ref().is_some_and(|m| m.is_dir()),
            dest_is_dir: dst_meta.as_ref().is_some_and(|m| m.is_dir()),
        };

        let (tx, rx) = oneshot::channel();
        let _ = self.event_tx.send(JobEvent::Conflict(ConflictPrompt {
            job_id: self.job_id,
            info,
            responder: tx,
        }));

        let resolution = rx.blocking_recv().map_err(|_| CoreError::Cancelled)?;
        if resolution.apply_to_all {
            self.apply_all_conflict = Some(resolution.action);
        }
        Ok(resolution.action)
    }
}

fn run_job_blocking(spec: JobSpec, mut ctx: WorkerCtx) -> Result<JobOutcome, CoreError> {
    match spec {
        JobSpec::Copy { sources, dest_dir } => {
            let (total_items, total_bytes) = scan_totals(&sources);
            ctx.progress.items_total = total_items.max(sources.len());
            ctx.progress.bytes_total = total_bytes;
            ctx.emit_progress(true);

            let mut created = Vec::new();
            for src in &sources {
                ctx.check_pause_and_cancel()?;
                let Some(file_name) = src.file_name() else {
                    continue;
                };
                let mut target = dest_dir.join(file_name);

                // Copying into the same parent folder auto-renames cleanly.
                if target == *src {
                    target = unique_auto_rename_path(&target);
                } else if std::fs::symlink_metadata(&target).is_ok() {
                    match resolve_target_path(&mut ctx, src, &target)? {
                        TargetDecision::Proceed(p) => target = p,
                        TargetDecision::Skip => {
                            ctx.progress.items_done += 1;
                            ctx.emit_progress(true);
                            continue;
                        }
                    }
                }

                copy_path_with_progress(src, &target, &mut ctx)?;
                created.push(target);
            }

            ctx.emit_progress(true);
            let count = created.len();
            Ok(JobOutcome {
                summary: format!("Copied {count} item(s)"),
                undo: (!created.is_empty()).then(|| UndoAction::Copy {
                    created: created.clone(),
                }),
                affected_paths: created,
            })
        }

        JobSpec::Move { sources, dest_dir } => {
            let (total_items, total_bytes) = scan_totals(&sources);
            ctx.progress.items_total = total_items.max(sources.len());
            ctx.progress.bytes_total = total_bytes;
            ctx.emit_progress(true);

            let mut pairs = Vec::new();
            for src in &sources {
                ctx.check_pause_and_cancel()?;
                let Some(file_name) = src.file_name() else {
                    continue;
                };
                let mut target = dest_dir.join(file_name);
                if target == *src {
                    ctx.progress.items_done += 1;
                    continue;
                }

                if std::fs::symlink_metadata(&target).is_ok() {
                    match resolve_target_path(&mut ctx, src, &target)? {
                        TargetDecision::Proceed(p) => target = p,
                        TargetDecision::Skip => {
                            ctx.progress.items_done += 1;
                            ctx.emit_progress(true);
                            continue;
                        }
                    }
                }

                ctx.progress.current_item = short_name(src);
                ctx.emit_progress(false);

                // Fast same-filesystem rename first.
                if std::fs::rename(src, &target).is_err() {
                    // Cross-filesystem fallback: copy with progress then delete source.
                    copy_path_with_progress(src, &target, &mut ctx)?;
                    delete_entry(src)?;
                } else {
                    ctx.progress.items_done += 1;
                }

                pairs.push((src.clone(), target));
            }

            ctx.emit_progress(true);
            let affected = pairs.iter().map(|(_, d)| d.clone()).collect();
            let count = pairs.len();
            Ok(JobOutcome {
                summary: format!("Moved {count} item(s)"),
                undo: (!pairs.is_empty()).then_some(UndoAction::Move { pairs }),
                affected_paths: affected,
            })
        }

        JobSpec::Trash { targets } => {
            ctx.progress.items_total = targets.len();
            ctx.emit_progress(true);
            let mut trashed = Vec::new();
            for path in &targets {
                ctx.check_pause_and_cancel()?;
                ctx.progress.current_item = short_name(path);
                ctx.emit_progress(false);
                trash::delete(path).map_err(|e| CoreError::Trash(e.to_string()))?;
                trashed.push(path.clone());
                ctx.progress.items_done += 1;
            }
            ctx.emit_progress(true);
            let count = trashed.len();
            Ok(JobOutcome {
                summary: format!("Moved {count} item(s) to Trash"),
                undo: (!trashed.is_empty()).then(|| UndoAction::Trash {
                    original_paths: trashed.clone(),
                }),
                affected_paths: trashed,
            })
        }

        JobSpec::PermanentDelete { targets } => {
            ctx.progress.items_total = targets.len();
            ctx.emit_progress(true);
            for path in &targets {
                ctx.check_pause_and_cancel()?;
                ctx.progress.current_item = short_name(path);
                ctx.emit_progress(false);
                delete_entry(path)?;
                ctx.progress.items_done += 1;
            }
            ctx.emit_progress(true);
            Ok(JobOutcome {
                summary: format!("Permanently deleted {} item(s)", targets.len()),
                undo: None,
                affected_paths: targets,
            })
        }

        JobSpec::CreateDir { parent, name } => {
            let created = create_directory(&parent, &name)?;
            Ok(JobOutcome {
                summary: format!("Created folder '{name}'"),
                undo: Some(UndoAction::CreateDir {
                    path: created.clone(),
                }),
                affected_paths: vec![created],
            })
        }

        JobSpec::CreateFile {
            parent,
            name,
            template,
        } => {
            let created = match template {
                Some(tmpl) => create_from_template(&parent, &name, &tmpl)?,
                None => create_empty_file(&parent, &name)?,
            };
            Ok(JobOutcome {
                summary: format!("Created file '{name}'"),
                undo: Some(UndoAction::CreateFile {
                    path: created.clone(),
                }),
                affected_paths: vec![created],
            })
        }

        JobSpec::CreateSymlink { target, link_path } => {
            create_symlink(&target, &link_path)?;
            Ok(JobOutcome {
                summary: format!("Created symlink '{}'", short_name(&link_path)),
                undo: Some(UndoAction::CreateSymlink {
                    link_path: link_path.clone(),
                    target,
                }),
                affected_paths: vec![link_path],
            })
        }

        JobSpec::Rename { from, new_name } => {
            let to = rename_entry(&from, &new_name)?;
            Ok(JobOutcome {
                summary: format!("Renamed to '{new_name}'"),
                undo: Some(UndoAction::Rename {
                    from,
                    to: to.clone(),
                }),
                affected_paths: vec![to],
            })
        }
    }
}

enum TargetDecision {
    Proceed(PathBuf),
    Skip,
}

fn resolve_target_path(
    ctx: &mut WorkerCtx,
    src: &Path,
    dest: &Path,
) -> Result<TargetDecision, CoreError> {
    let action = ctx.resolve_conflict(src, dest)?;
    match action {
        ConflictAction::Cancel => Err(CoreError::Cancelled),
        ConflictAction::Skip => Ok(TargetDecision::Skip),
        ConflictAction::AutoRename => Ok(TargetDecision::Proceed(unique_auto_rename_path(dest))),
        ConflictAction::OverwriteIfNewer => {
            let src_mod = std::fs::symlink_metadata(src)
                .ok()
                .and_then(|m| m.modified().ok());
            let dst_mod = std::fs::symlink_metadata(dest)
                .ok()
                .and_then(|m| m.modified().ok());
            if let (Some(s), Some(d)) = (src_mod, dst_mod)
                && s <= d
            {
                return Ok(TargetDecision::Skip);
            }
            prepare_overwrite(dest)?;
            Ok(TargetDecision::Proceed(dest.to_path_buf()))
        }
        ConflictAction::Overwrite => {
            prepare_overwrite(dest)?;
            Ok(TargetDecision::Proceed(dest.to_path_buf()))
        }
    }
}

fn prepare_overwrite(dest: &Path) -> Result<(), CoreError> {
    if let Ok(meta) = std::fs::symlink_metadata(dest)
        && !meta.file_type().is_dir()
    {
        delete_entry(dest)?;
    }
    Ok(())
}

fn scan_totals(paths: &[PathBuf]) -> (usize, u64) {
    let mut items = 0usize;
    let mut bytes = 0u64;
    let mut stack: Vec<PathBuf> = paths.to_vec();

    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        items += 1;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&path) {
                for entry in rd.flatten() {
                    stack.push(entry.path());
                }
            }
        } else {
            bytes = bytes.saturating_add(meta.len());
        }
    }

    (items, bytes)
}

fn copy_path_with_progress(src: &Path, dest: &Path, ctx: &mut WorkerCtx) -> Result<(), CoreError> {
    ctx.check_pause_and_cancel()?;
    let meta = std::fs::symlink_metadata(src).map_err(|source| CoreError::Io {
        path: src.to_path_buf(),
        source,
    })?;

    ctx.progress.current_item = short_name(src);
    ctx.emit_progress(false);

    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src).map_err(|source| CoreError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        if std::fs::symlink_metadata(dest).is_ok() {
            delete_entry(dest)?;
        }
        create_symlink(&target, dest)?;
        ctx.progress.items_done += 1;
        return Ok(());
    }

    if meta.is_dir() {
        if !dest.exists() {
            std::fs::create_dir_all(dest).map_err(|source| CoreError::Io {
                path: dest.to_path_buf(),
                source,
            })?;
        }
        ctx.progress.items_done += 1;
        let rd = std::fs::read_dir(src).map_err(|source| CoreError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        for entry in rd {
            let entry = entry.map_err(|source| CoreError::Io {
                path: src.to_path_buf(),
                source,
            })?;
            let child_src = entry.path();
            let child_dest = dest.join(entry.file_name());
            if std::fs::symlink_metadata(&child_dest).is_ok() && !child_src.is_dir() {
                match resolve_target_path(ctx, &child_src, &child_dest)? {
                    TargetDecision::Proceed(p) => copy_path_with_progress(&child_src, &p, ctx)?,
                    TargetDecision::Skip => {
                        ctx.progress.items_done += 1;
                        continue;
                    }
                }
            } else {
                copy_path_with_progress(&child_src, &child_dest, ctx)?;
            }
        }
        return Ok(());
    }

    // Chunked file copy (64 KiB) so pause/cancel & progress stay responsive on large transfers.
    let mut reader = std::fs::File::open(src).map_err(|source| CoreError::Io {
        path: src.to_path_buf(),
        source,
    })?;
    let mut writer = std::fs::File::create(dest).map_err(|source| CoreError::Io {
        path: dest.to_path_buf(),
        source,
    })?;

    let mut buf = [0u8; 64 * 1024];
    loop {
        ctx.check_pause_and_cancel()?;
        let n = reader.read(&mut buf).map_err(|source| CoreError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|source| CoreError::Io {
                path: dest.to_path_buf(),
                source,
            })?;
        ctx.progress.bytes_done = ctx.progress.bytes_done.saturating_add(n as u64);
        ctx.emit_progress(false);
    }

    // Preserve file permissions when possible.
    if let Ok(perms) = std::fs::metadata(src).map(|m| m.permissions()) {
        let _ = std::fs::set_permissions(dest, perms);
    }

    ctx.progress.items_done += 1;
    Ok(())
}

/// Simple synchronous recursive copy helper used by cross-device undo fallback.
pub(crate) fn copy_recursive_sync(src: &Path, dest: &Path) -> Result<(), CoreError> {
    let meta = std::fs::symlink_metadata(src).map_err(|source| CoreError::Io {
        path: src.to_path_buf(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src).map_err(|source| CoreError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        return create_symlink(&target, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest).map_err(|source| CoreError::Io {
            path: dest.to_path_buf(),
            source,
        })?;
        for entry in std::fs::read_dir(src).map_err(|source| CoreError::Io {
            path: src.to_path_buf(),
            source,
        })? {
            let entry = entry.map_err(|source| CoreError::Io {
                path: src.to_path_buf(),
                source,
            })?;
            copy_recursive_sync(&entry.path(), &dest.join(entry.file_name()))?;
        }
        return Ok(());
    }
    std::fs::copy(src, dest).map_err(|source| CoreError::Io {
        path: src.to_path_buf(),
        source,
    })?;
    Ok(())
}

fn short_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-jobs-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn copy_nested_directory_and_undo() {
        let root = tmp_dir("copy");
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        std::fs::create_dir_all(src_dir.join("sub")).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();
        std::fs::write(src_dir.join("hello.txt"), b"hello world").unwrap();
        std::fs::write(src_dir.join("sub/nested.txt"), b"nested").unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let _ctrl = spawn_job(
            1,
            JobSpec::Copy {
                sources: vec![src_dir.clone()],
                dest_dir: dst_dir.clone(),
            },
            tx,
        );

        let mut outcome = None;
        while let Some(ev) = rx.recv().await {
            if let JobEvent::Finished { result, .. } = ev {
                outcome = Some(result.unwrap());
                break;
            }
        }

        let outcome = outcome.unwrap();
        assert!(dst_dir.join("src/hello.txt").is_file());
        assert_eq!(
            std::fs::read(dst_dir.join("src/sub/nested.txt")).unwrap(),
            b"nested"
        );

        // Undo deletes the copied tree cleanly
        crate::undo::execute_undo(outcome.undo.unwrap())
            .await
            .unwrap();
        assert!(!dst_dir.join("src").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn copy_conflict_auto_rename_and_apply_to_all() {
        let root = tmp_dir("conflict");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        std::fs::write(src.join("a.txt"), b"new-a").unwrap();
        std::fs::write(src.join("b.txt"), b"new-b").unwrap();
        std::fs::write(dst.join("a.txt"), b"old-a").unwrap();
        std::fs::write(dst.join("b.txt"), b"old-b").unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let _ctrl = spawn_job(
            2,
            JobSpec::Copy {
                sources: vec![src.join("a.txt"), src.join("b.txt")],
                dest_dir: dst.clone(),
            },
            tx,
        );

        let mut conflict_prompts = 0usize;
        let mut finished = false;
        while let Some(ev) = rx.recv().await {
            match ev {
                JobEvent::Conflict(prompt) => {
                    conflict_prompts += 1;
                    let _ = prompt.responder.send(ConflictResolution {
                        action: ConflictAction::AutoRename,
                        apply_to_all: true,
                    });
                }
                JobEvent::Finished { result, .. } => {
                    result.unwrap();
                    finished = true;
                    break;
                }
                JobEvent::Progress { .. } => {}
            }
        }

        assert!(finished);
        assert_eq!(
            conflict_prompts, 1,
            "apply_to_all should prevent 2nd prompt"
        );
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(), b"old-a");
        assert_eq!(std::fs::read(dst.join("a (1).txt")).unwrap(), b"new-a");
        assert_eq!(std::fs::read(dst.join("b (1).txt")).unwrap(), b"new-b");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn move_and_templates_and_symlink() {
        let root = tmp_dir("misc");
        let tmpl_dir = root.join("Templates");
        let work = root.join("work");
        let moved_dir = root.join("moved");
        std::fs::create_dir_all(&tmpl_dir).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&moved_dir).unwrap();
        std::fs::write(tmpl_dir.join("Note.md"), b"# Title\n").unwrap();

        let templates = list_templates_in(&tmpl_dir);
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].label, "Note.md");

        let (tx, mut rx) = mpsc::unbounded_channel();
        let _ = spawn_job(
            3,
            JobSpec::CreateFile {
                parent: work.clone(),
                name: "meeting.md".into(),
                template: Some(templates[0].path.clone()),
            },
            tx,
        );
        while let Some(ev) = rx.recv().await {
            if let JobEvent::Finished { result, .. } = ev {
                result.unwrap();
                break;
            }
        }
        assert_eq!(
            std::fs::read_to_string(work.join("meeting.md")).unwrap(),
            "# Title\n"
        );

        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let _ = spawn_job(
            4,
            JobSpec::Move {
                sources: vec![work.join("meeting.md")],
                dest_dir: moved_dir.clone(),
            },
            tx2,
        );
        while let Some(ev) = rx2.recv().await {
            if let JobEvent::Finished { result, .. } = ev {
                let outcome = result.unwrap();
                assert!(!work.join("meeting.md").exists());
                assert!(moved_dir.join("meeting.md").is_file());
                crate::undo::execute_undo(outcome.undo.unwrap())
                    .await
                    .unwrap();
                assert!(work.join("meeting.md").is_file());
                break;
            }
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
