use crate::entry::{SortColumn, SortOrder, SortSpec};
use crate::error::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    Icon,
    Compact,
    Thumbnail,
    #[default]
    DetailedList,
    MillerColumns,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Icon => "Icons",
            Self::Compact => "Compact",
            Self::Thumbnail => "Thumbnails",
            Self::DetailedList => "List",
            Self::MillerColumns => "Columns",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeymapMode {
    #[default]
    Default,
    Vim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarMode {
    #[default]
    Places,
    Tree,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub show_hidden: bool,
    pub show_backup_files: bool,
    pub dim_hidden_files: bool,
    pub confirm_permanent_delete: bool,
    pub single_click_activate: bool,
    pub restore_session: bool,
    pub switch_to_new_tab: bool,
    pub select_after_operation: bool,
    pub default_view_mode: ViewMode,
    pub zoom_level: i8,
    pub theme: String,
    pub follow_system_theme: bool,
    pub keymap: KeymapMode,
    pub terminal: Option<String>,
    pub sidebar_visible: bool,
    pub sidebar_mode: SidebarMode,
    pub sidebar_width: f32,
    pub preview_pane_visible: bool,
    pub show_git_badges: bool,
    pub sort_column: SortColumn,
    pub sort_order: SortOrder,
    pub dirs_first: bool,
    pub natural_sort: bool,
    pub hidden_last: bool,
    pub group_by_kind: bool,
    pub thumbnails_enabled: bool,
    pub thumbnail_max_size_mb: u64,
    pub thumbnails_local_only: bool,
    pub show_type_column: bool,
    pub show_created_column: bool,
    pub show_permissions_column: bool,
    pub show_owner_column: bool,
    pub search_history: Vec<String>,
}

/// Minimum and maximum discrete zoom levels.
pub const MIN_ZOOM_LEVEL: i8 = -2;
pub const MAX_ZOOM_LEVEL: i8 = 4;

/// Converts a discrete `zoom_level` (`-2..=4`) into a UI scale factor (`0.75..=2.0`).
pub fn zoom_factor(level: i8) -> f32 {
    match level.clamp(MIN_ZOOM_LEVEL, MAX_ZOOM_LEVEL) {
        -2 => 0.75,
        -1 => 0.875,
        0 => 1.0,
        1 => 1.25,
        2 => 1.5,
        3 => 1.75,
        _ => 2.0,
    }
}

/// Returns the integer zoom percentage (e.g., `100`, `125`, `150`).
pub fn zoom_percent(level: i8) -> u32 {
    (zoom_factor(level) * 100.0).round() as u32
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            show_hidden: false,
            show_backup_files: true,
            dim_hidden_files: true,
            confirm_permanent_delete: true,
            single_click_activate: false,
            restore_session: true,
            switch_to_new_tab: true,
            select_after_operation: true,
            default_view_mode: ViewMode::DetailedList,
            zoom_level: 0,
            theme: "adwaita-dark".to_string(),
            follow_system_theme: false,
            keymap: KeymapMode::Default,
            terminal: None,
            sidebar_visible: true,
            sidebar_mode: SidebarMode::Places,
            sidebar_width: 220.0,
            preview_pane_visible: false,
            show_git_badges: true,
            sort_column: SortColumn::Name,
            sort_order: SortOrder::Ascending,
            dirs_first: true,
            natural_sort: true,
            hidden_last: false,
            group_by_kind: false,
            thumbnails_enabled: true,
            thumbnail_max_size_mb: 32,
            thumbnails_local_only: true,
            show_type_column: true,
            show_created_column: false,
            show_permissions_column: false,
            show_owner_column: false,
            search_history: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn sort_spec(&self) -> SortSpec {
        SortSpec {
            column: self.sort_column,
            order: self.sort_order,
            dirs_first: self.dirs_first,
            natural: self.natural_sort,
            hidden_last: self.hidden_last,
        }
    }

    pub fn set_sort_spec(&mut self, spec: SortSpec) {
        self.sort_column = spec.column;
        self.sort_order = spec.order;
        self.dirs_first = spec.dirs_first;
        self.natural_sort = spec.natural;
        self.hidden_last = spec.hidden_last;
    }

    pub fn zoom_scale(&self) -> f32 {
        zoom_factor(self.zoom_level)
    }
}

/// Per-folder persisted overrides (stored in `~/.local/state/quickfm/folders.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderPreference {
    pub view_mode: ViewMode,
    pub sort_column: SortColumn,
    pub sort_order: SortOrder,
    pub show_hidden: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderPreferencesStore {
    #[serde(default)]
    pub folders: HashMap<String, FolderPreference>,
}

impl FolderPreferencesStore {
    /// Removes saved per-folder overrides for paths that no longer exist on disk.
    /// Returns the number of pruned entries.
    pub fn prune_missing(&mut self) -> usize {
        let before = self.folders.len();
        self.folders.retain(|path, _| Path::new(path).exists());
        before.saturating_sub(self.folders.len())
    }
}

/// Saved tab & pane layout for session restore and named workspaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSession {
    pub path: PathBuf,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneSession {
    pub tabs: Vec<TabSession>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub name: String,
    pub dual_pane: bool,
    pub orientation: SplitOrientation,
    pub panes: Vec<PaneSession>,
    pub active_pane: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub tabs: Vec<TabSession>,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub dual_pane: bool,
    #[serde(default)]
    pub split_orientation: SplitOrientation,
    #[serde(default)]
    pub secondary_tabs: Vec<TabSession>,
    #[serde(default)]
    pub secondary_active_tab: usize,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceLayout>,
    #[serde(default)]
    pub recent_servers: Vec<String>,
}

/// Returns the XDG config directory for QuickFM, optionally scoped to a named profile.
pub fn config_dir(profile: Option<&str>) -> PathBuf {
    let base = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("quickfm");
    match profile.filter(|p| !p.trim().is_empty()) {
        Some(name) => base.join("profiles").join(sanitize_profile_name(name)),
        None => base,
    }
}

/// Returns the XDG state directory for QuickFM (`~/.local/state/quickfm`), optionally scoped to a profile.
pub fn state_dir(profile: Option<&str>) -> PathBuf {
    let base = dirs::state_dir()
        .or_else(|| dirs::data_local_dir().map(|d| d.join("state")))
        .unwrap_or_else(|| PathBuf::from(".local/state"))
        .join("quickfm");
    match profile.filter(|p| !p.trim().is_empty()) {
        Some(name) => base.join("profiles").join(sanitize_profile_name(name)),
        None => base,
    }
}

fn sanitize_profile_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn config_path(profile: Option<&str>) -> PathBuf {
    config_dir(profile).join("config.toml")
}

pub fn session_path(profile: Option<&str>) -> PathBuf {
    state_dir(profile).join("session.toml")
}

pub fn folder_prefs_path(profile: Option<&str>) -> PathBuf {
    state_dir(profile).join("folders.toml")
}

pub fn load_config_from(path: &Path) -> AppConfig {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    toml::from_str(&raw).unwrap_or_default()
}

pub fn load_config(profile: Option<&str>) -> AppConfig {
    load_config_from(&config_path(profile))
}

pub fn save_config_to(path: &Path, config: &AppConfig) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let body = toml::to_string_pretty(config).map_err(|e| CoreError::Config(e.to_string()))?;
    std::fs::write(path, body).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub fn save_config(profile: Option<&str>, config: &AppConfig) -> Result<(), CoreError> {
    save_config_to(&config_path(profile), config)
}

pub fn load_session_from(path: &Path) -> SessionState {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return SessionState::default();
    };
    toml::from_str(&raw).unwrap_or_default()
}

pub fn load_session(profile: Option<&str>) -> SessionState {
    load_session_from(&session_path(profile))
}

pub fn save_session_to(path: &Path, session: &SessionState) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let body = toml::to_string_pretty(session).map_err(|e| CoreError::Config(e.to_string()))?;
    std::fs::write(path, body).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub fn save_session(profile: Option<&str>, session: &SessionState) -> Result<(), CoreError> {
    save_session_to(&session_path(profile), session)
}

pub fn load_folder_prefs(profile: Option<&str>) -> FolderPreferencesStore {
    let path = folder_prefs_path(profile);
    let Ok(raw) = std::fs::read_to_string(path) else {
        return FolderPreferencesStore::default();
    };
    toml::from_str(&raw).unwrap_or_default()
}

pub fn save_folder_prefs(
    profile: Option<&str>,
    store: &FolderPreferencesStore,
) -> Result<(), CoreError> {
    let path = folder_prefs_path(profile);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let body = toml::to_string_pretty(store).map_err(|e| CoreError::Config(e.to_string()))?;
    std::fs::write(&path, body).map_err(|source| CoreError::Io { path, source })
}

const KNOWN_TERMINALS: &[&str] = &[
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
];

/// Detects the preferred terminal emulator binary.
pub fn detect_terminal(override_cmd: Option<&str>) -> Option<String> {
    if let Some(cmd) = override_cmd.map(str::trim).filter(|c| !c.is_empty()) {
        return Some(cmd.to_string());
    }
    if let Ok(env_term) = std::env::var("TERMINAL") {
        let trimmed = env_term.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    for candidate in KNOWN_TERMINALS {
        if binary_in_path(candidate) {
            return Some((*candidate).to_string());
        }
    }
    None
}

/// Opens a detached external terminal window rooted at `dir`.
pub fn open_terminal_in(dir: &Path, override_cmd: Option<&str>) -> Result<String, CoreError> {
    let cmd_str = detect_terminal(override_cmd).ok_or_else(|| {
        CoreError::Terminal("No supported terminal emulator found in PATH".into())
    })?;

    let parts: Vec<&str> = cmd_str.split_whitespace().collect();
    let Some((&program, extra_args)) = parts.split_first() else {
        return Err(CoreError::Terminal("Empty terminal command".into()));
    };

    let mut command = Command::new(program);
    command.args(extra_args);

    // Some terminals ignore inherited cwd unless explicitly passed a flag.
    let base_name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program);

    match base_name {
        "wezterm" => {
            if extra_args.is_empty() {
                command.args(["start", "--cwd"]).arg(dir);
            }
        }
        "konsole" => {
            command.arg("--workdir").arg(dir);
        }
        "gnome-terminal" | "xfce4-terminal" => {
            command.arg("--working-directory").arg(dir);
        }
        _ => {}
    }

    command
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| CoreError::Terminal(format!("Failed to launch '{program}': {e}")))?;

    Ok(program.to_string())
}

/// Opens a detached external terminal rooted at `dir` running an elevated root shell via
/// `pkexec` (preferred) or `sudo`. Safe on Wayland since no root GUI window is spawned.
pub fn open_admin_terminal_in(dir: &Path, override_cmd: Option<&str>) -> Result<String, CoreError> {
    let cmd_str = detect_terminal(override_cmd).ok_or_else(|| {
        CoreError::Terminal("No supported terminal emulator found in PATH".into())
    })?;

    let parts: Vec<&str> = cmd_str.split_whitespace().collect();
    let Some((&program, extra_args)) = parts.split_first() else {
        return Err(CoreError::Terminal("Empty terminal command".into()));
    };

    let (elevator, mut elev_args): (&str, Vec<String>) = if binary_in_path("pkexec") {
        let term_env = format!(
            "TERM={}",
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string())
        );
        (
            "pkexec",
            vec![
                "env".into(),
                term_env,
                "sh".into(),
                "-c".into(),
                "cd \"$1\" && exec \"${SHELL:-/bin/sh}\" -l".into(),
                "_".into(),
                dir.to_string_lossy().into_owned(),
            ],
        )
    } else if binary_in_path("sudo") {
        (
            "sudo",
            vec![
                "-E".into(),
                "sh".into(),
                "-c".into(),
                "cd \"$1\" && exec \"${SHELL:-/bin/sh}\" -l".into(),
                "_".into(),
                dir.to_string_lossy().into_owned(),
            ],
        )
    } else {
        return Err(CoreError::Terminal(
            "Neither 'pkexec' nor 'sudo' found in PATH".into(),
        ));
    };

    let mut command = Command::new(program);
    command.args(extra_args);

    let base_name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program);

    match base_name {
        "wezterm" => {
            if extra_args.is_empty() {
                command.args(["start", "--cwd"]).arg(dir).arg("--");
            } else {
                command.arg("--");
            }
        }
        "gnome-terminal" => {
            command.arg("--working-directory").arg(dir).arg("--");
        }
        "konsole" => {
            command.arg("--workdir").arg(dir).arg("-e");
        }
        "xfce4-terminal" => {
            command.arg("--working-directory").arg(dir).arg("-x");
        }
        "kitty" | "foot" => {}
        _ => {
            command.arg("-e");
        }
    }

    command.arg(elevator);
    command.args(elev_args.drain(..));

    command
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| CoreError::Terminal(format!("Failed to launch '{program}': {e}")))?;

    Ok(format!("{program} ({elevator})"))
}

fn binary_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_file(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("quickfm-cfg-{name}-{nanos}.toml"))
    }

    #[test]
    fn config_round_trip() {
        let path = tmp_file("config");
        let cfg = AppConfig {
            show_hidden: true,
            keymap: KeymapMode::Vim,
            terminal: Some("alacritty".into()),
            default_view_mode: ViewMode::Icon,
            ..AppConfig::default()
        };

        save_config_to(&path, &cfg).unwrap();
        let loaded = load_config_from(&path);
        assert!(loaded.show_hidden);
        assert_eq!(loaded.keymap, KeymapMode::Vim);
        assert_eq!(loaded.terminal.as_deref(), Some("alacritty"));
        assert_eq!(loaded.default_view_mode, ViewMode::Icon);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn session_round_trip() {
        let path = tmp_file("session");
        let session = SessionState {
            tabs: vec![
                TabSession {
                    path: PathBuf::from("/tmp"),
                    pinned: true,
                },
                TabSession {
                    path: PathBuf::from("/home"),
                    pinned: false,
                },
            ],
            active_tab: 1,
            dual_pane: true,
            split_orientation: SplitOrientation::Vertical,
            secondary_tabs: vec![TabSession {
                path: PathBuf::from("/var"),
                pinned: false,
            }],
            secondary_active_tab: 0,
            workspaces: vec![WorkspaceLayout {
                name: "Dev".into(),
                dual_pane: true,
                orientation: SplitOrientation::Horizontal,
                panes: vec![],
                active_pane: 0,
            }],
            recent_servers: vec!["sftp://dev@example.com/srv".into()],
        };

        save_session_to(&path, &session).unwrap();
        let loaded = load_session_from(&path);
        assert_eq!(loaded.tabs, session.tabs);
        assert_eq!(loaded.active_tab, 1);
        assert!(loaded.dual_pane);
        assert_eq!(loaded.workspaces.len(), 1);
        assert_eq!(loaded.workspaces[0].name, "Dev");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn profile_paths_are_isolated_and_sanitized() {
        let default_dir = config_dir(None);
        let work_dir = config_dir(Some("work/dev"));
        assert_ne!(default_dir, work_dir);
        assert!(work_dir.ends_with("profiles/work_dev"));
    }

    #[test]
    fn terminal_override_wins() {
        assert_eq!(
            detect_terminal(Some("my-custom-term --flag")).as_deref(),
            Some("my-custom-term --flag")
        );
    }

    #[test]
    fn legacy_config_defaults_and_zoom_clamping() {
        let path = tmp_file("legacy_cfg");
        std::fs::write(&path, "show_hidden = true\n").unwrap();
        let loaded = load_config_from(&path);
        assert!(loaded.show_hidden);
        assert!(loaded.dim_hidden_files);
        assert!(loaded.select_after_operation);
        assert!(loaded.switch_to_new_tab);
        assert_eq!(loaded.zoom_level, 0);
        assert_eq!(zoom_percent(-10), 75);
        assert_eq!(zoom_percent(0), 100);
        assert_eq!(zoom_percent(10), 200);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn folder_prefs_prunes_missing_directories() {
        let existing = std::env::temp_dir();
        let mut store = FolderPreferencesStore::default();
        let pref = FolderPreference {
            view_mode: ViewMode::Icon,
            sort_column: SortColumn::Name,
            sort_order: SortOrder::Ascending,
            show_hidden: false,
        };
        store
            .folders
            .insert(existing.to_string_lossy().into_owned(), pref.clone());
        store
            .folders
            .insert("/nonexistent/quickfm/stale/path/12345".to_string(), pref);
        let removed = store.prune_missing();
        assert_eq!(removed, 1);
        assert_eq!(store.folders.len(), 1);
        assert!(
            store
                .folders
                .contains_key(&existing.to_string_lossy().into_owned())
        );
    }
}
