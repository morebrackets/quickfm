use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TYPE_AHEAD_TIMEOUT: Duration = Duration::from_millis(900);

/// Manages multi-item selection, keyboard focus cursor, range anchor, and type-ahead state.
#[derive(Debug, Clone, Default)]
pub struct SelectionState {
    selected: HashSet<PathBuf>,
    cursor: Option<PathBuf>,
    anchor: Option<PathBuf>,
    type_ahead_buf: String,
    type_ahead_at: Option<Instant>,
}

impl SelectionState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }

    pub fn is_cursor(&self, path: &Path) -> bool {
        self.cursor.as_deref() == Some(path)
    }

    pub fn cursor(&self) -> Option<&Path> {
        self.cursor.as_deref()
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    /// Returns selected paths in the visual order of `ordered_paths`.
    pub fn selected_in_order(&self, ordered_paths: &[PathBuf]) -> Vec<PathBuf> {
        ordered_paths
            .iter()
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect()
    }

    /// Returns selected paths, falling back to cursor if nothing is explicitly selected.
    pub fn effective_targets(&self, ordered_paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut items = self.selected_in_order(ordered_paths);
        if items.is_empty()
            && let Some(cursor) = &self.cursor
            && ordered_paths.contains(cursor)
        {
            items.push(cursor.clone());
        }
        items
    }

    /// Primary single path (cursor if selected, else first selected in order, else cursor).
    pub fn primary(&self, ordered_paths: &[PathBuf]) -> Option<PathBuf> {
        if let Some(cursor) = &self.cursor
            && self.selected.contains(cursor)
        {
            return Some(cursor.clone());
        }
        ordered_paths
            .iter()
            .find(|p| self.selected.contains(*p))
            .cloned()
            .or_else(|| self.cursor.clone())
    }

    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.type_ahead_buf.clear();
        self.type_ahead_at = None;
    }

    pub fn clear_all(&mut self) {
        self.clear();
        self.cursor = None;
    }

    /// Plain click: selects only `path`, setting both cursor and anchor.
    pub fn click(&mut self, path: PathBuf) {
        self.selected.clear();
        self.selected.insert(path.clone());
        self.cursor = Some(path.clone());
        self.anchor = Some(path);
    }

    /// Ctrl+Click: toggles `path` in selection and moves cursor & anchor to `path`.
    pub fn ctrl_click(&mut self, path: PathBuf) {
        if !self.selected.remove(&path) {
            self.selected.insert(path.clone());
        }
        self.cursor = Some(path.clone());
        self.anchor = Some(path);
    }

    /// Shift+Click: selects contiguous range from anchor to `path` within `ordered_paths`.
    pub fn shift_click(&mut self, path: PathBuf, ordered_paths: &[PathBuf], additive: bool) {
        let Some(target_idx) = ordered_paths.iter().position(|p| p == &path) else {
            self.click(path);
            return;
        };

        let anchor_idx = self
            .anchor
            .as_ref()
            .and_then(|a| ordered_paths.iter().position(|p| p == a))
            .unwrap_or(target_idx);

        if !additive {
            self.selected.clear();
        }

        let (start, end) = if anchor_idx <= target_idx {
            (anchor_idx, target_idx)
        } else {
            (target_idx, anchor_idx)
        };

        for p in &ordered_paths[start..=end] {
            self.selected.insert(p.clone());
        }

        if self.anchor.is_none() {
            self.anchor = Some(ordered_paths[anchor_idx].clone());
        }
        self.cursor = Some(path);
    }

    /// Ensures `path` is selected (used for right-click context menu: if already in
    /// multi-selection, preserves the multi-selection; otherwise selects only `path`).
    pub fn ensure_context_target(&mut self, path: PathBuf) {
        if !self.selected.contains(&path) {
            self.click(path);
        } else {
            self.cursor = Some(path);
        }
    }

    pub fn select_all(&mut self, ordered_paths: &[PathBuf]) {
        self.selected = ordered_paths.iter().cloned().collect();
        if self.cursor.is_none() {
            self.cursor = ordered_paths.first().cloned();
        }
        if self.anchor.is_none() {
            self.anchor = ordered_paths.first().cloned();
        }
    }

    pub fn invert(&mut self, ordered_paths: &[PathBuf]) {
        let mut next = HashSet::with_capacity(ordered_paths.len());
        for p in ordered_paths {
            if !self.selected.contains(p) {
                next.insert(p.clone());
            }
        }
        self.selected = next;
    }

    /// Selects all entries whose filename matches a glob pattern (supports `*` and `?`,
    /// case-insensitive). If pattern contains no wildcards, performs substring match.
    pub fn select_by_pattern(&mut self, pattern: &str, ordered_paths: &[PathBuf]) -> usize {
        let pat = pattern.trim();
        if pat.is_empty() {
            return 0;
        }
        let has_wildcards = pat.contains('*') || pat.contains('?');
        let pat_lower = pat.to_lowercase();
        self.selected.clear();

        for path in ordered_paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let matched = if has_wildcards {
                glob_match(&pat_lower, &name)
            } else {
                name.contains(&pat_lower)
            };
            if matched {
                self.selected.insert(path.clone());
            }
        }

        if let Some(first) = ordered_paths.iter().find(|p| self.selected.contains(*p)) {
            self.cursor = Some(first.clone());
            self.anchor = Some(first.clone());
        }
        self.selected.len()
    }

    /// Moves cursor by signed `delta` (e.g., -1, +1, -page, +page).
    /// When `extend` is true (Shift held), extends range selection from anchor.
    pub fn move_cursor(
        &mut self,
        delta: isize,
        ordered_paths: &[PathBuf],
        extend: bool,
    ) -> Option<usize> {
        if ordered_paths.is_empty() {
            return None;
        }

        let current_idx = self
            .cursor
            .as_ref()
            .and_then(|c| ordered_paths.iter().position(|p| p == c));

        let next_idx = match current_idx {
            Some(idx) => {
                let raw = idx as isize + delta;
                raw.clamp(0, (ordered_paths.len() - 1) as isize) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    ordered_paths.len() - 1
                }
            }
        };

        self.apply_cursor_move(next_idx, ordered_paths, extend);
        Some(next_idx)
    }

    pub fn move_to_start(&mut self, ordered_paths: &[PathBuf], extend: bool) -> Option<usize> {
        if ordered_paths.is_empty() {
            return None;
        }
        self.apply_cursor_move(0, ordered_paths, extend);
        Some(0)
    }

    pub fn move_to_end(&mut self, ordered_paths: &[PathBuf], extend: bool) -> Option<usize> {
        if ordered_paths.is_empty() {
            return None;
        }
        let last = ordered_paths.len() - 1;
        self.apply_cursor_move(last, ordered_paths, extend);
        Some(last)
    }

    /// Selects a contiguous set of paths (e.g., from rubber-band marquee drag).
    pub fn set_marquee_selection(&mut self, paths: Vec<PathBuf>, additive: bool) {
        if !additive {
            self.selected.clear();
        }
        for p in &paths {
            self.selected.insert(p.clone());
        }
        if let Some(last) = paths.last() {
            self.cursor = Some(last.clone());
            if self.anchor.is_none() {
                self.anchor = paths.first().cloned();
            }
        }
    }

    /// Type-ahead jump: appends typed text within a short timeout window and jumps cursor
    /// to the first matching entry prefix (wrapping from current cursor on repeated single char).
    pub fn type_ahead(
        &mut self,
        typed: &str,
        ordered_paths: &[PathBuf],
        now: Instant,
    ) -> Option<usize> {
        if ordered_paths.is_empty() || typed.is_empty() {
            return None;
        }

        let expired = self
            .type_ahead_at
            .is_none_or(|t| now.duration_since(t) > TYPE_AHEAD_TIMEOUT);

        if expired {
            self.type_ahead_buf.clear();
        }
        self.type_ahead_buf.push_str(&typed.to_lowercase());
        self.type_ahead_at = Some(now);

        let query = self.type_ahead_buf.clone();
        let current_idx = self
            .cursor
            .as_ref()
            .and_then(|c| ordered_paths.iter().position(|p| p == c));

        // If the user repeatedly presses the same single letter (e.g. "r", "r"), cycle matches.
        let all_same_char = query.chars().count() > 1
            && query
                .chars()
                .next()
                .is_some_and(|first| query.chars().all(|c| c == first));

        let (needle, start_offset) = if all_same_char {
            let single: String = query.chars().take(1).collect();
            (single, current_idx.map(|i| i + 1).unwrap_or(0))
        } else {
            (query, 0)
        };

        let len = ordered_paths.len();
        for offset in 0..len {
            let idx = (start_offset + offset) % len;
            let name = ordered_paths[idx]
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if name.starts_with(&needle) {
                self.click(ordered_paths[idx].clone());
                return Some(idx);
            }
        }

        None
    }

    /// Retains only entries still present after a directory reload/live watch refresh.
    pub fn retain_existing(&mut self, valid_paths: &[PathBuf]) {
        let valid: HashSet<&PathBuf> = valid_paths.iter().collect();
        self.selected.retain(|p| valid.contains(p));
        if let Some(cursor) = &self.cursor
            && !valid.contains(cursor)
        {
            self.cursor = None;
        }
        if let Some(anchor) = &self.anchor
            && !valid.contains(anchor)
        {
            self.anchor = None;
        }
    }

    fn apply_cursor_move(&mut self, next_idx: usize, ordered_paths: &[PathBuf], extend: bool) {
        let target = ordered_paths[next_idx].clone();
        if extend {
            if self.anchor.is_none() {
                self.anchor = self.cursor.clone().or_else(|| Some(target.clone()));
            }
            self.shift_click(target, ordered_paths, false);
        } else {
            self.click(target);
        }
    }
}

/// Simple case-normalized glob matcher supporting `*` and `?`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/dir/alpha.txt"),
            PathBuf::from("/dir/beta.rs"),
            PathBuf::from("/dir/gamma.rs"),
            PathBuf::from("/dir/delta.txt"),
            PathBuf::from("/dir/readme.md"),
            PathBuf::from("/dir/report.pdf"),
        ]
    }

    #[test]
    fn click_ctrl_click_and_shift_range() {
        let list = paths();
        let mut sel = SelectionState::new();

        sel.click(list[1].clone());
        assert_eq!(sel.selected_in_order(&list), vec![list[1].clone()]);

        sel.ctrl_click(list[3].clone());
        assert_eq!(
            sel.selected_in_order(&list),
            vec![list[1].clone(), list[3].clone()]
        );

        // Shift-click from anchor (index 3) to index 0 selects 0..=3
        sel.shift_click(list[0].clone(), &list, false);
        assert_eq!(sel.selected_in_order(&list), list[0..=3].to_vec());

        sel.ctrl_click(list[2].clone());
        assert!(!sel.is_selected(&list[2]));
        assert_eq!(sel.len(), 3);
    }

    #[test]
    fn keyboard_navigation_and_shift_extend() {
        let list = paths();
        let mut sel = SelectionState::new();

        assert_eq!(sel.move_cursor(1, &list, false), Some(0));
        assert_eq!(sel.cursor(), Some(list[0].as_path()));

        assert_eq!(sel.move_cursor(2, &list, true), Some(2));
        assert_eq!(sel.selected_in_order(&list), list[0..=2].to_vec());

        assert_eq!(sel.move_to_end(&list, false), Some(5));
        assert_eq!(sel.selected_in_order(&list), vec![list[5].clone()]);

        assert_eq!(sel.move_to_start(&list, true), Some(0));
        assert_eq!(sel.len(), list.len());
    }

    #[test]
    fn select_all_invert_and_pattern() {
        let list = paths();
        let mut sel = SelectionState::new();

        let count = sel.select_by_pattern("*.rs", &list);
        assert_eq!(count, 2);
        assert_eq!(
            sel.selected_in_order(&list),
            vec![list[1].clone(), list[2].clone()]
        );

        sel.invert(&list);
        assert_eq!(sel.len(), 4);
        assert!(!sel.is_selected(&list[1]));

        sel.select_all(&list);
        assert_eq!(sel.len(), list.len());
    }

    #[test]
    fn type_ahead_prefix_and_cycling() {
        let list = paths();
        let mut sel = SelectionState::new();
        let t0 = Instant::now();

        assert_eq!(sel.type_ahead("r", &list, t0), Some(4)); // readme.md
        assert_eq!(
            sel.type_ahead("r", &list, t0 + Duration::from_millis(100)),
            Some(5) // report.pdf (cycles on repeated 'r')
        );

        // After timeout, fresh multi-char match
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(sel.type_ahead("r", &list, t1), Some(4));
        assert_eq!(
            sel.type_ahead("ep", &list, t1 + Duration::from_millis(100)),
            Some(5)
        );
    }

    #[test]
    fn retain_existing_preserves_surviving_selection() {
        let list = paths();
        let mut sel = SelectionState::new();
        sel.select_all(&list);

        let subset = vec![list[0].clone(), list[2].clone()];
        sel.retain_existing(&subset);
        assert_eq!(sel.selected_in_order(&subset), subset);
    }
}
