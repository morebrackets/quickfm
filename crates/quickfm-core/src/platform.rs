use crate::places::Place;
use std::path::Path;

/// Portable platform integration boundary for Linux, macOS, and Windows adapters.
pub trait PlatformAdapter: Send + Sync {
    fn platform_name(&self) -> &'static str;
    fn discover_volumes(&self) -> Vec<Place>;
    fn default_terminal_candidates(&self) -> &'static [&'static str];
    fn supports_trash_restore(&self) -> bool;
    fn is_hidden_file(&self, name: &str, path: &Path) -> bool;
}

/// Active OS platform adapter compiled for the current target.
#[derive(Debug, Default, Clone, Copy)]
pub struct NativePlatform;

impl PlatformAdapter for NativePlatform {
    fn platform_name(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        {
            "linux"
        }
        #[cfg(target_os = "macos")]
        {
            "macos"
        }
        #[cfg(target_os = "windows")]
        {
            "windows"
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            "unix"
        }
    }

    fn discover_volumes(&self) -> Vec<Place> {
        crate::places::mounted_volumes()
    }

    fn default_terminal_candidates(&self) -> &'static [&'static str] {
        #[cfg(target_os = "macos")]
        {
            &[
                "ghostty",
                "alacritty",
                "kitty",
                "wezterm",
                "open -a Terminal",
            ]
        }
        #[cfg(target_os = "windows")]
        {
            &["wt", "alacritty", "wezterm", "powershell", "cmd"]
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            &[
                "ghostty",
                "alacritty",
                "kitty",
                "wezterm",
                "foot",
                "konsole",
                "gnome-terminal",
                "xfce4-terminal",
                "lxterminal",
                "tilix",
                "urxvt",
                "xterm",
            ]
        }
    }

    fn supports_trash_restore(&self) -> bool {
        cfg!(any(target_os = "linux", target_os = "windows"))
    }

    fn is_hidden_file(&self, name: &str, path: &Path) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
            if let Ok(meta) = std::fs::symlink_metadata(path) {
                if (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0 {
                    return true;
                }
            }
            name.starts_with('.')
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            name.starts_with('.')
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_platform_reports_valid_metadata() {
        let plat = NativePlatform;
        assert!(!plat.platform_name().is_empty());
        assert!(!plat.default_terminal_candidates().is_empty());
        assert!(plat.is_hidden_file(".gitignore", Path::new("/tmp/.gitignore")));
        assert!(!plat.is_hidden_file("README.md", Path::new("/tmp/README.md")));
    }
}
