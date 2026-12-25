use crate::error::CoreError;
use crate::fs::{filename_stem_range, validate_entry_name};
use crate::undo::UndoAction;
use chrono::{DateTime, Local};
use regex::RegexBuilder;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseStyle {
    None,
    Lower,
    Upper,
    Title,
    Snake,
    Kebab,
}

impl CaseStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Keep Case",
            Self::Lower => "lowercase",
            Self::Upper => "UPPERCASE",
            Self::Title => "Title Case",
            Self::Snake => "snake_case",
            Self::Kebab => "kebab-case",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertPosition {
    Prefix,
    BeforeExtension,
    Suffix,
}

/// Composable Bulk Rename pipeline configuration.
#[derive(Debug, Clone)]
pub struct BulkRenameSpec {
    pub find: String,
    pub replace: String,
    pub use_regex: bool,
    pub case_sensitive: bool,
    pub case_style: CaseStyle,
    pub prefix: String,
    pub suffix_before_ext: String,
    pub trim_start: usize,
    pub trim_end: usize,
    pub use_template: bool,
    /// Tokens: `{name}`, `{ext}`, `{n}`, `{date}`
    pub template: String,
    pub counter_start: usize,
    pub counter_step: usize,
    pub counter_pad: usize,
}

impl Default for BulkRenameSpec {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            use_regex: false,
            case_sensitive: false,
            case_style: CaseStyle::None,
            prefix: String::new(),
            suffix_before_ext: String::new(),
            trim_start: 0,
            trim_end: 0,
            use_template: false,
            template: "{name}_{n}{ext}".to_string(),
            counter_start: 1,
            counter_step: 1,
            counter_pad: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameIssue {
    InvalidName(String),
    DuplicateTarget,
    TargetExistsOnDisk,
}

#[derive(Debug, Clone)]
pub struct RenamePreviewItem {
    pub original: PathBuf,
    pub old_name: String,
    pub new_name: String,
    pub target: PathBuf,
    pub changed: bool,
    pub issue: Option<RenameIssue>,
}

/// Computes live Before -> After rename preview with collision detection.
pub fn preview_bulk_rename(
    paths: &[PathBuf],
    spec: &BulkRenameSpec,
) -> Result<Vec<RenamePreviewItem>, String> {
    let compiled_re = if spec.use_regex && !spec.find.is_empty() {
        Some(
            RegexBuilder::new(&spec.find)
                .case_insensitive(!spec.case_sensitive)
                .build()
                .map_err(|e| format!("Invalid regex: {e}"))?,
        )
    } else {
        None
    };

    let original_set: HashSet<&PathBuf> = paths.iter().collect();
    let mut items = Vec::with_capacity(paths.len());
    let mut target_counts: HashMap<PathBuf, usize> = HashMap::new();

    for (idx, path) in paths.iter().enumerate() {
        let old_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or_else(|| Path::new(""));
        let is_dir = path.is_dir();

        let new_name =
            apply_rules_to_name(path, &old_name, is_dir, idx, spec, compiled_re.as_ref());
        let target = parent.join(&new_name);
        let changed = target != *path;

        *target_counts.entry(target.clone()).or_insert(0) += 1;

        items.push(RenamePreviewItem {
            original: path.clone(),
            old_name,
            new_name,
            target,
            changed,
            issue: None,
        });
    }

    for item in &mut items {
        if let Err(e) = validate_entry_name(&item.new_name) {
            item.issue = Some(RenameIssue::InvalidName(e.to_string()));
        } else if target_counts.get(&item.target).copied().unwrap_or(0) > 1 {
            item.issue = Some(RenameIssue::DuplicateTarget);
        } else if item.changed
            && !original_set.contains(&item.target)
            && std::fs::symlink_metadata(&item.target).is_ok()
        {
            item.issue = Some(RenameIssue::TargetExistsOnDisk);
        }
    }

    Ok(items)
}

fn apply_rules_to_name(
    path: &Path,
    old_name: &str,
    is_dir: bool,
    index: usize,
    spec: &BulkRenameSpec,
    compiled_re: Option<&regex::Regex>,
) -> String {
    let mut name = old_name.to_string();

    // 1. Find / Replace (plain or regex with capture groups)
    if !spec.find.is_empty() {
        if let Some(re) = compiled_re {
            name = re.replace_all(&name, spec.replace.as_str()).into_owned();
        } else if spec.case_sensitive {
            name = name.replace(&spec.find, &spec.replace);
        } else {
            name = replace_case_insensitive(&name, &spec.find, &spec.replace);
        }
    }

    // Split stem and extension for stem-preserving rules
    let (_, stem_chars) = filename_stem_range(&name, is_dir);
    let mut stem: String = name.chars().take(stem_chars).collect();
    let ext: String = name.chars().skip(stem_chars).collect();

    // 2. Trim start / end of stem
    if spec.trim_start > 0 {
        stem = stem.chars().skip(spec.trim_start).collect();
    }
    if spec.trim_end > 0 {
        let len = stem.chars().count();
        stem = stem
            .chars()
            .take(len.saturating_sub(spec.trim_end))
            .collect();
    }

    // 3. Insert prefix / suffix before extension
    if !spec.prefix.is_empty() {
        stem = format!("{}{stem}", spec.prefix);
    }
    if !spec.suffix_before_ext.is_empty() {
        stem = format!("{stem}{}", spec.suffix_before_ext);
    }

    // 4. Case transform on stem
    stem = apply_case_style(&stem, spec.case_style);

    // 5. Optional counter / date template
    if spec.use_template && !spec.template.trim().is_empty() {
        let counter_val = spec.counter_start + index * spec.counter_step.max(1);
        let pad = spec.counter_pad.clamp(1, 10);
        let counter_str = format!("{counter_val:0pad$}");
        let date_str = file_date_token(path);

        spec.template
            .replace("{name}", &stem)
            .replace("{ext}", &ext)
            .replace("{n}", &counter_str)
            .replace("{date}", &date_str)
    } else {
        format!("{stem}{ext}")
    }
}

fn file_date_token(path: &Path) -> String {
    let ts = std::fs::symlink_metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .unwrap_or_else(std::time::SystemTime::now);
    let dt: DateTime<Local> = ts.into();
    dt.format("%Y-%m-%d").to_string()
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let escaped = regex::escape(needle);
    RegexBuilder::new(&escaped)
        .case_insensitive(true)
        .build()
        .map(|re| {
            re.replace_all(haystack, regex::NoExpand(replacement))
                .into_owned()
        })
        .unwrap_or_else(|_| haystack.to_string())
}

fn apply_case_style(input: &str, style: CaseStyle) -> String {
    match style {
        CaseStyle::None => input.to_string(),
        CaseStyle::Lower => input.to_lowercase(),
        CaseStyle::Upper => input.to_uppercase(),
        CaseStyle::Title => input
            .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut chars = w.chars();
                match chars.next() {
                    Some(first) => {
                        format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase())
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
        CaseStyle::Snake => split_words(input).join("_"),
        CaseStyle::Kebab => split_words(input).join("-"),
    }
}

fn split_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;

    for ch in input.chars() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        for lc in ch.to_lowercase() {
            cur.push(lc);
        }
        prev_lower = ch.is_lowercase() || ch.is_numeric();
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Executes bulk renames atomically via two-phase temporary staging so swaps/cycles
/// succeed cleanly and any mid-batch failure rolls back every completed rename.
pub async fn execute_bulk_rename(preview: Vec<RenamePreviewItem>) -> Result<UndoAction, CoreError> {
    tokio::task::spawn_blocking(move || execute_bulk_rename_sync(&preview))
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
}

pub fn execute_bulk_rename_sync(preview: &[RenamePreviewItem]) -> Result<UndoAction, CoreError> {
    for item in preview {
        if let Some(issue) = &item.issue {
            return Err(CoreError::InvalidName(format!(
                "Cannot rename '{}': {issue:?}",
                item.old_name
            )));
        }
    }

    let active: Vec<&RenamePreviewItem> = preview.iter().filter(|i| i.changed).collect();
    if active.is_empty() {
        return Ok(UndoAction::BatchRename { pairs: Vec::new() });
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 1: move every source to a unique temporary sibling path
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(active.len());
    for (idx, item) in active.iter().enumerate() {
        let parent = item.original.parent().unwrap_or_else(|| Path::new(""));
        let tmp = parent.join(format!(".quickfm-bulk-{stamp}-{idx}"));
        if let Err(err) = std::fs::rename(&item.original, &tmp) {
            // Rollback phase 1
            for (orig, staged_tmp, _) in staged.iter().rev() {
                let _ = std::fs::rename(staged_tmp, orig);
            }
            return Err(CoreError::Io {
                path: item.original.clone(),
                source: err,
            });
        }
        staged.push((item.original.clone(), tmp, item.target.clone()));
    }

    // Phase 2: move every staged temporary path to its final destination
    let mut completed: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(staged.len());
    for (i, (orig, tmp, dest)) in staged.iter().enumerate() {
        if let Err(err) = std::fs::rename(tmp, dest) {
            // Rollback phase 2 completed items back to tmp, then all tmps back to originals
            for (done_orig, done_dest) in completed.iter().rev() {
                let _ = std::fs::rename(done_dest, done_orig);
            }
            for (rem_orig, rem_tmp, _) in staged[i..].iter().rev() {
                let _ = std::fs::rename(rem_tmp, rem_orig);
            }
            return Err(CoreError::Io {
                path: dest.clone(),
                source: err,
            });
        }
        completed.push((orig.clone(), dest.clone()));
    }

    Ok(UndoAction::BatchRename { pairs: completed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("quickfm-bulk-{label}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn regex_capture_groups_case_and_counter_preview() {
        let root = tmp_dir("regex");
        let a = root.join("IMG_2025_01.jpg");
        let b = root.join("IMG_2025_02.jpg");
        std::fs::write(&a, b"1").unwrap();
        std::fs::write(&b, b"2").unwrap();

        let spec = BulkRenameSpec {
            find: r"IMG_(\d+)_(\d+)".into(),
            replace: "photo-$1".into(),
            use_regex: true,
            case_style: CaseStyle::Kebab,
            use_template: true,
            template: "{name}_{n}{ext}".into(),
            counter_start: 10,
            counter_step: 2,
            counter_pad: 3,
            ..BulkRenameSpec::default()
        };

        let preview = preview_bulk_rename(&[a.clone(), b.clone()], &spec).unwrap();
        assert_eq!(preview[0].new_name, "photo-2025_010.jpg");
        assert_eq!(preview[1].new_name, "photo-2025_012.jpg");
        assert!(preview.iter().all(|i| i.issue.is_none()));

        let undo = execute_bulk_rename_sync(&preview).unwrap();
        assert!(root.join("photo-2025_010.jpg").is_file());
        assert!(root.join("photo-2025_012.jpg").is_file());

        // Undo restores original names cleanly
        crate::undo::execute_undo_sync(&undo).unwrap();
        assert!(a.is_file() && b.is_file());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_collisions_and_handles_swap_cycles() {
        let root = tmp_dir("collision");
        let a = root.join("alpha.txt");
        let b = root.join("beta.txt");
        std::fs::write(&a, b"A").unwrap();
        std::fs::write(&b, b"B").unwrap();

        // Duplicate target collision detection
        let dup_spec = BulkRenameSpec {
            use_template: true,
            template: "same{ext}".into(),
            ..BulkRenameSpec::default()
        };
        let preview = preview_bulk_rename(&[a.clone(), b.clone()], &dup_spec).unwrap();
        assert_eq!(preview[0].issue, Some(RenameIssue::DuplicateTarget));
        assert!(execute_bulk_rename_sync(&preview).is_err());

        // Atomic swap cycle: alpha.txt <-> beta.txt
        let swap_preview = vec![
            RenamePreviewItem {
                original: a.clone(),
                old_name: "alpha.txt".into(),
                new_name: "beta.txt".into(),
                target: b.clone(),
                changed: true,
                issue: None,
            },
            RenamePreviewItem {
                original: b.clone(),
                old_name: "beta.txt".into(),
                new_name: "alpha.txt".into(),
                target: a.clone(),
                changed: true,
                issue: None,
            },
        ];
        execute_bulk_rename_sync(&swap_preview).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), b"B");
        assert_eq!(std::fs::read(&b).unwrap(), b"A");

        let _ = std::fs::remove_dir_all(&root);
    }
}
