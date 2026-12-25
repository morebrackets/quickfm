/// Stateful Vim keybinding interpreter supporting single-key and two-key sequences.
#[derive(Debug, Clone, Default)]
pub struct VimState {
    pending_key: Option<char>,
    pub visual_mode: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimAction {
    MoveDown { extend: bool },
    MoveUp { extend: bool },
    ParentDir,
    OpenSelected,
    JumpTop { extend: bool },
    JumpBottom { extend: bool },
    ToggleVisual,
    FocusFilter,
    CommandPalette,
    Yank,
    Cut,
    Paste,
    Undo,
    ExitVisual,
}

impl VimState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pending(&self) -> Option<char> {
        self.pending_key
    }

    pub fn reset_pending(&mut self) {
        self.pending_key = None;
    }

    pub fn exit_visual(&mut self) {
        self.visual_mode = false;
        self.pending_key = None;
    }

    /// Feeds a printable character when Vim keymap is active and no text input is focused.
    pub fn handle_char(&mut self, ch: char) -> Option<VimAction> {
        if let Some(prev) = self.pending_key.take() {
            return match (prev, ch) {
                ('g', 'g') => Some(VimAction::JumpTop {
                    extend: self.visual_mode,
                }),
                ('y', 'y') => {
                    self.visual_mode = false;
                    Some(VimAction::Yank)
                }
                ('d', 'd') => {
                    self.visual_mode = false;
                    Some(VimAction::Cut)
                }
                ('p', 'p') => Some(VimAction::Paste),
                _ => None,
            };
        }

        match ch {
            'j' => Some(VimAction::MoveDown {
                extend: self.visual_mode,
            }),
            'k' => Some(VimAction::MoveUp {
                extend: self.visual_mode,
            }),
            'h' => {
                self.visual_mode = false;
                Some(VimAction::ParentDir)
            }
            'l' => {
                self.visual_mode = false;
                Some(VimAction::OpenSelected)
            }
            'G' => Some(VimAction::JumpBottom {
                extend: self.visual_mode,
            }),
            'v' | 'V' => {
                self.visual_mode = !self.visual_mode;
                Some(VimAction::ToggleVisual)
            }
            '/' => Some(VimAction::FocusFilter),
            ':' => Some(VimAction::CommandPalette),
            'u' => Some(VimAction::Undo),
            'g' | 'y' | 'd' | 'p' => {
                self.pending_key = Some(ch);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vim_sequences_and_visual_mode() {
        let mut vim = VimState::new();
        assert_eq!(
            vim.handle_char('j'),
            Some(VimAction::MoveDown { extend: false })
        );
        assert_eq!(vim.handle_char('g'), None);
        assert_eq!(
            vim.handle_char('g'),
            Some(VimAction::JumpTop { extend: false })
        );
        assert_eq!(
            vim.handle_char('G'),
            Some(VimAction::JumpBottom { extend: false })
        );

        assert_eq!(vim.handle_char('v'), Some(VimAction::ToggleVisual));
        assert!(vim.visual_mode);
        assert_eq!(
            vim.handle_char('j'),
            Some(VimAction::MoveDown { extend: true })
        );

        assert_eq!(vim.handle_char('y'), None);
        assert_eq!(vim.handle_char('y'), Some(VimAction::Yank));
        assert!(!vim.visual_mode);

        assert_eq!(vim.handle_char('d'), None);
        assert_eq!(vim.handle_char('d'), Some(VimAction::Cut));
        assert_eq!(vim.handle_char('p'), None);
        assert_eq!(vim.handle_char('p'), Some(VimAction::Paste));
        assert_eq!(vim.handle_char('/'), Some(VimAction::FocusFilter));
        assert_eq!(vim.handle_char(':'), Some(VimAction::CommandPalette));
    }
}
