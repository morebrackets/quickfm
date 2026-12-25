use std::path::{Path, PathBuf};

/// Per-tab back/forward navigation stack.
#[derive(Debug, Clone)]
pub struct NavigationHistory {
    entries: Vec<PathBuf>,
    index: usize,
}

impl NavigationHistory {
    pub fn new(initial: PathBuf) -> Self {
        Self {
            entries: vec![initial],
            index: 0,
        }
    }

    pub fn current(&self) -> &Path {
        &self.entries[self.index]
    }

    pub fn visit(&mut self, path: PathBuf) {
        if self.entries[self.index] == path {
            return;
        }
        self.entries.truncate(self.index + 1);
        self.entries.push(path);
        self.index = self.entries.len() - 1;
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    pub fn go_back(&mut self) -> Option<&Path> {
        if self.can_go_back() {
            self.index -= 1;
            Some(self.current())
        } else {
            None
        }
    }

    pub fn go_forward(&mut self) -> Option<&Path> {
        if self.can_go_forward() {
            self.index += 1;
            Some(self.current())
        } else {
            None
        }
    }

    /// Returns `(history_index, &Path)` entries behind the current position, most recent first.
    pub fn back_entries(&self) -> Vec<(usize, &Path)> {
        (0..self.index)
            .rev()
            .map(|i| (i, self.entries[i].as_path()))
            .collect()
    }

    /// Returns `(history_index, &Path)` entries ahead of the current position, nearest first.
    pub fn forward_entries(&self) -> Vec<(usize, &Path)> {
        ((self.index + 1)..self.entries.len())
            .map(|i| (i, self.entries[i].as_path()))
            .collect()
    }

    /// Jumps directly to an entry by its stack index (used by history dropdowns).
    pub fn jump_to(&mut self, idx: usize) -> Option<&Path> {
        if idx < self.entries.len() && idx != self.index {
            self.index = idx;
            Some(self.current())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_forward_dropdown_and_branch_truncation() {
        let mut history = NavigationHistory::new(PathBuf::from("/home"));
        assert!(!history.can_go_back());
        assert!(!history.can_go_forward());

        history.visit(PathBuf::from("/home/user"));
        history.visit(PathBuf::from("/home/user/docs"));
        assert_eq!(history.current(), Path::new("/home/user/docs"));
        assert_eq!(history.back_entries().len(), 2);
        assert_eq!(history.back_entries()[0], (1, Path::new("/home/user")));

        assert_eq!(history.jump_to(0), Some(Path::new("/home")));
        assert_eq!(history.forward_entries().len(), 2);
        assert_eq!(history.go_forward(), Some(Path::new("/home/user")));

        // Visiting a new path clears the old forward history.
        history.visit(PathBuf::from("/tmp"));
        assert!(!history.can_go_forward());
        assert_eq!(history.go_back(), Some(Path::new("/home/user")));
        assert_eq!(history.go_forward(), Some(Path::new("/tmp")));
    }
}
