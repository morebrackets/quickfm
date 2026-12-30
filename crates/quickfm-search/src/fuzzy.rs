use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use quickfm_core::{FileEntry, glob_match};
use regex::RegexBuilder;

/// Filters `entries` using live fuzzy matching (`nucleo-matcher`), glob (`*`/`?`), or
/// regex (`/pattern/` or `re:pattern`).
pub fn filter_entries<'a>(entries: &'a [FileEntry], query: &str) -> Vec<&'a FileEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return entries.iter().collect();
    }

    // Regex mode: `/expr/` or `re:expr`
    if let Some(expr) = extract_regex_query(trimmed) {
        if let Ok(re) = RegexBuilder::new(expr).case_insensitive(true).build() {
            return entries.iter().filter(|e| re.is_match(&e.name)).collect();
        }
        return Vec::new();
    }

    // Glob mode: contains `*` or `?`
    if trimmed.contains('*') || trimmed.contains('?') {
        let pat = trimmed.to_lowercase();
        return entries
            .iter()
            .filter(|e| glob_match(&pat, &e.name.to_lowercase()))
            .collect();
    }

    // Default: nucleo fuzzy matching, preserving high-score matches first
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(trimmed, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();

    let mut scored: Vec<(u32, usize, &FileEntry)> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let haystack = Utf32Str::new(&entry.name, &mut buf);
            pattern
                .score(haystack, &mut matcher)
                .map(|score| (score, idx, entry))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, e)| e).collect()
}

/// Fuzzy-ranks arbitrary items by a string key, returning matching indices sorted best-first.
pub fn fuzzy_rank_indices<T>(
    items: &[T],
    query: &str,
    key: impl Fn(&T) -> &str,
) -> Vec<(usize, u32)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (0..items.len()).map(|i| (i, 0)).collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(trimmed, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();

    let mut hits: Vec<(usize, u32)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let haystack = Utf32Str::new(key(item), &mut buf);
            pattern.score(haystack, &mut matcher).map(|s| (idx, s))
        })
        .collect();

    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hits
}

/// Scores a single haystack against a query using `nucleo-matcher`.
pub fn fuzzy_score_str(query: &str, haystack: &str) -> Option<u32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let pattern = Pattern::parse(trimmed, CaseMatching::Smart, Normalization::Smart);
    let mut buf = Vec::new();
    pattern.score(Utf32Str::new(haystack, &mut buf), &mut matcher)
}

fn extract_regex_query(q: &str) -> Option<&str> {
    if let Some(rest) = q.strip_prefix("re:") {
        return Some(rest);
    }
    if q.len() >= 2 && q.starts_with('/') && q.ends_with('/') {
        return Some(&q[1..q.len() - 1]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use quickfm_core::EntryKind;
    use std::path::PathBuf;

    fn entry(name: &str) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            kind: EntryKind::File,
            is_dir_target: false,
            size: 10,
            modified: None,
            created: None,
            is_hidden: false,
            is_backup: false,
            is_symlink: false,
            symlink_target: None,
            mode: None,
            owner: None,
            mime_type: None,
            access: quickfm_core::AccessLevel::Full,
        }
    }

    #[test]
    fn fuzzy_glob_and_regex_filtering() {
        let items = vec![
            entry("Cargo.toml"),
            entry("virtual_view.rs"),
            entry("view.rs"),
            entry("README.md"),
        ];

        let fuzzy = filter_entries(&items, "vvw");
        assert_eq!(fuzzy.len(), 1);
        assert_eq!(fuzzy[0].name, "virtual_view.rs");

        let glob = filter_entries(&items, "*.rs");
        assert_eq!(glob.len(), 2);

        let re = filter_entries(&items, "/^cargo\\..+/");
        assert_eq!(re.len(), 1);
        assert_eq!(re[0].name, "Cargo.toml");
    }
}
