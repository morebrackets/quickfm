use crate::fuzzy::fuzzy_score_str;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_FRECENCY_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub visits: f64,
    pub last_visited_secs: u64,
}

/// Lightweight zoxide-inspired directory frecency index for instant `Ctrl+P` teleporting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FrecencyIndex {
    #[serde(default)]
    pub entries: HashMap<PathBuf, FrecencyEntry>,
}

impl FrecencyIndex {
    pub fn record_visit(&mut self, dir: PathBuf) {
        let now = now_secs();
        let entry = self.entries.entry(dir).or_insert(FrecencyEntry {
            visits: 0.0,
            last_visited_secs: now,
        });
        entry.visits += 1.0;
        entry.last_visited_secs = now;

        if self.entries.len() > MAX_FRECENCY_ENTRIES {
            // Prune lowest-frecency entries
            let mut ranked: Vec<(PathBuf, f64)> = self
                .entries
                .iter()
                .map(|(p, e)| (p.clone(), frecency_score(e, now)))
                .collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            ranked.truncate(MAX_FRECENCY_ENTRIES - 50);
            let keep: std::collections::HashSet<PathBuf> =
                ranked.into_iter().map(|(p, _)| p).collect();
            self.entries.retain(|p, _| keep.contains(p));
        }
    }

    /// Returns existing directories matching `query`, sorted by combined fuzzy + frecency score.
    pub fn query(&self, query: &str, limit: usize) -> Vec<PathBuf> {
        let now = now_secs();
        let trimmed = query.trim();

        let mut scored: Vec<(f64, PathBuf)> = self
            .entries
            .iter()
            .filter(|(p, _)| p.is_dir())
            .filter_map(|(path, entry)| {
                let base = frecency_score(entry, now);
                if trimmed.is_empty() {
                    return Some((base, path.clone()));
                }
                let path_str = path.to_string_lossy();
                let fuzzy = fuzzy_score_str(trimmed, &path_str)? as f64;
                Some((fuzzy * 10.0 + base, path.clone()))
            })
            .collect();

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.into_iter().take(limit).map(|(_, p)| p).collect()
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), std::io::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Ok(body) = toml::to_string_pretty(self) {
            std::fs::write(path, body)?;
        }
        Ok(())
    }
}

fn frecency_score(entry: &FrecencyEntry, now_secs: u64) -> f64 {
    let age_hours = now_secs.saturating_sub(entry.last_visited_secs) as f64 / 3600.0;
    let recency_weight = if age_hours < 1.0 {
        4.0
    } else if age_hours < 24.0 {
        2.0
    } else if age_hours < 24.0 * 7.0 {
        1.0
    } else {
        0.5
    };
    entry.visits * recency_weight
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_frequent_and_recent_directories() {
        let tmp = std::env::temp_dir();
        let a = tmp.join("quickfm-frec-a");
        let b = tmp.join("quickfm-frec-b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let mut idx = FrecencyIndex::default();
        idx.record_visit(a.clone());
        idx.record_visit(b.clone());
        idx.record_visit(b.clone());
        idx.record_visit(b.clone());

        let top = idx.query("frec", 5);
        assert_eq!(top.first(), Some(&b));

        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}
