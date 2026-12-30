use crate::dnd::{self, NativeDndEvent};
use crate::icons::AssetCache;
use crate::modals::{MODAL_INPUT_ID, clamped_point};
use crate::palette::{FindFilesForm, PaletteMode, build_palette_entries};
use crate::preferences::{PreferencesModalState, PreferencesTab};
use crate::prefetch::{DirPrefetcher, PrefetchSettings, entry_group_rank};
use crate::terminal::EmbeddedTerminal;
use crate::themes::{ThemePack, load_all_themes, resolve_theme};
use crate::tools::{BulkRenameModalState, PropertiesModalState, PropertiesTab};
use crate::tree::{DirectoryTreeState, MillerColumn, load_miller_chain, load_subdirectories};
use crate::utilities::{DiskAnalyzerState, DuplicatesModalState};
use crate::wayland_activation;
use crate::widgets::dnd_widgets::{DropDestination, hit_test_drop_target};
use crate::widgets::virtual_view::{
    MarqueeSelection, VIRTUALIZE_GRID_THRESHOLD, VIRTUALIZE_LIST_THRESHOLD, VirtualViewport,
    marquee_hit_grid, marquee_hit_list, visible_grid_slice, visible_list_range,
};
use iced::futures::SinkExt;
use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::widget::{Id, operation, scrollable};
use iced::{Event, Point, Size, Subscription, Task, Theme, event, mouse, stream, window};
use quickfm_core::{
    AccessLevel, AppConfig, BulkRenameSpec, CaseStyle, ClipboardOp, ClipboardPayload,
    ConflictAction, ConflictInfo, ConflictResolution, DirectoryListing, DirectoryWatcher,
    FileChecksums, FileEntry, FileTemplate, FolderPreference, FolderPreferencesStore,
    GitRepoStatus, IpcCommand, JobControl, JobEvent, JobId, JobOutcome, JobProgress, JobSpec,
    KeymapMode, MAX_ZOOM_LEVEL, MIN_ZOOM_LEVEL, NavigationHistory, PaneSession, Place,
    RecursiveStats, SelectionState, SessionState, SidebarMode, SortColumn, SortSpec,
    SplitOrientation, StarredStore, TabSession, UndoAction, UndoJournal, ViewMode, VimAction,
    VimState, WorkspaceLayout, apply_unix_permissions, complete_path_prefix, compute_checksums,
    compute_recursive_stats, copy_text_to_system_clipboard, create_desktop_launcher,
    default_places, entry_from_path_sync, execute_bulk_rename, execute_redo, execute_undo,
    expand_user_path, filename_stem_range, ipc_socket_path, list_templates, load_config,
    load_folder_prefs, load_session, load_starred, mounted_volumes, nearest_existing_ancestor,
    open_admin_terminal_in, open_terminal_in, parse_octal_mode, preview_bulk_rename,
    query_git_status, read_files_from_system_clipboard, read_text_from_system_clipboard,
    run_ipc_server, save_config, save_folder_prefs, save_session, save_starred, sort_entries,
    spawn_job, state_dir, write_files_to_system_clipboard, zoom_percent,
};
use quickfm_linux::{
    Bookmark, ChooserMode, ChooserRequest, ChooserResponse, CustomAction, DesktopApp,
    FileManager1Request, PortalAppearance, VolumeDevice, apps_for_mime, clear_recent_files,
    default_app_for_mime, discover_desktop_apps, eject_drive, is_thumbnailable_path,
    is_ubuntu_dock_mount_path, launch_desktop_app, list_network_and_fstab_volumes_sync,
    list_volumes, load_custom_actions, load_gtk_bookmarks, load_recent_files, matching_actions,
    mount_volume, query_portal_appearance, record_recent_file, remove_recent_file, rename_bookmark,
    run_custom_action, save_chooser_response, save_gtk_bookmarks, serve_file_manager1,
    set_default_app_for_mime, toggle_bookmark, unmount_volume, unstick_ubuntu_dock_mounts_async,
    unstick_ubuntu_dock_trash_async,
};
use quickfm_preview::{
    QuickLookPreview, ThumbnailConfig, ThumbnailPool, ThumbnailSize, load_quick_look, save_rgba_png,
};
use quickfm_search::{
    DiskNode, DuplicateGroup, FileTypeCategory, FrecencyIndex, KeepStrategy, SearchHit,
    SearchQuery, SearchStreamEvent, analyze_disk_usage, filter_entries, find_duplicates,
    select_duplicates_to_remove, spawn_search_stream,
};
use quickfm_vfs::{
    ArchiveFormat, ListOptions, Location, VfsError, VfsProvider, VfsRouter,
    compress_paths_with_password, empty_trash, extract_archive_with_password, is_browsable_archive,
    purge_trash_ids, restore_trash_ids,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

/// Lock-free tracker of the latest pointer position so mouse movement never emits `Message`s
/// (avoiding hundreds of unnecessary `update()` + `view()` rebuilds per second during hover/scroll).
static LAST_CURSOR_POS: AtomicU64 = AtomicU64::new(0);

#[inline]
fn record_cursor_pos(pt: Point) {
    let packed = ((pt.x.to_bits() as u64) << 32) | (pt.y.to_bits() as u64);
    LAST_CURSOR_POS.store(packed, Ordering::Relaxed);
}

#[inline]
fn last_cursor_pos() -> Point {
    let packed = LAST_CURSOR_POS.load(Ordering::Relaxed);
    let x = f32::from_bits((packed >> 32) as u32);
    let y = f32::from_bits(packed as u32);
    clamped_point(Point::new(x, y))
}

pub const INLINE_RENAME_INPUT_ID: &str = "inline-rename-input";
pub const LOCATION_INPUT_ID: &str = "location-bar-input";
pub const FILTER_INPUT_ID: &str = "filter-bar-input";
pub const CHOOSER_FILENAME_INPUT_ID: &str = "chooser-filename-input";
const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub struct ChooserSession {
    pub request: ChooserRequest,
    pub response_path: PathBuf,
    pub filename_input: String,
    pub active_filter: Option<usize>,
    pub confirm_overwrite: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub initial_paths: Vec<PathBuf>,
    pub profile: Option<String>,
    pub open_find_files: bool,
    pub select_items: bool,
    pub open_properties: bool,
    pub chooser: Option<(ChooserRequest, PathBuf)>,
    pub activation_token: Option<String>,
    pub screenshot_out: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum UiJobEvent {
    ChannelReady(mpsc::UnboundedSender<JobEvent>),
    Progress {
        job_id: JobId,
        progress: JobProgress,
    },
    Conflict {
        job_id: JobId,
        info: ConflictInfo,
        responder: Arc<Mutex<Option<oneshot::Sender<ConflictResolution>>>>,
    },
    Finished {
        job_id: JobId,
        result: Result<JobOutcome, String>,
    },
}

#[derive(Debug, Clone)]
pub enum UiWatchEvent {
    Ready(mpsc::UnboundedSender<Vec<PathBuf>>),
    Changed(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveDropdown {
    BackHistory,
    ForwardHistory,
    Workspaces,
    MainMenu,
    Columns,
}

#[derive(Debug, Clone)]
pub enum Message {
    Noop,
    FocusPane(usize),
    ToggleDualPane,
    ToggleSplitOrientation,
    SwitchActivePane,
    CrossPaneCopy,
    CrossPaneMove,
    ToggleSidebar,
    SetSidebarMode(SidebarMode),
    TreeToggleExpand(PathBuf),
    TreeChildrenLoaded(PathBuf, Vec<PathBuf>),
    ToggleVimMode,
    TogglePreviewPane,
    OpenQuickLook,
    QuickLookZoom(f32),
    QuickLookStep(i32),
    QuickLookOpen,
    QuickLookRename,
    QuickLookTrash,
    OpenWithDialog(PathBuf),
    OpenWithQueryChanged(String),
    OpenWithToggleDefault(bool),
    OpenWithCustomCmdChanged(String),
    OpenWithLaunchApp(DesktopApp),
    OpenWithLaunchCustom,
    PreviewLoaded {
        request_id: u64,
        result: Result<QuickLookPreview, String>,
    },
    OpenPalette(PaletteMode),
    PaletteMove(isize),
    ExecutePaletteAction(Box<Message>),
    OpenFindFilesModal,
    FindFormChanged(&'static str, String),
    FindFormToggle(&'static str, bool),
    FindFormToggleType(FileTypeCategory),
    FindFormPickHistory(String),
    FindFormClearHistory,
    SearchBatchReceived {
        pane_idx: usize,
        tab_id: u64,
        hits: Vec<SearchHit>,
    },
    SearchFinished {
        pane_idx: usize,
        tab_id: u64,
        total: usize,
        cancelled: bool,
        error: Option<String>,
    },
    StopSearch(usize, u64),
    OpenContainingFolder(PathBuf),
    FocusFilterBar,
    OpenBulkRenameModal,
    BulkRenameField(&'static str, String),
    BulkRenameToggle(&'static str, bool),
    BulkRenameCase(CaseStyle),
    ExecuteBulkRename,
    BulkRenameFinished(Result<UndoAction, String>),
    OpenPropertiesModal,
    PropertiesSelectTab(PropertiesTab),
    PropertiesStatsLoaded(RecursiveStats),
    PropertiesToggleBit(u32),
    PropertiesOctalChanged(String),
    PropertiesRecursiveToggled(bool),
    PropertiesApplyPermissions,
    PropertiesPermissionsFinished(Result<usize, String>),
    PropertiesSetDefaultApp(String),
    PropertiesComputeChecksums,
    PropertiesChecksumsLoaded(Result<FileChecksums, String>),
    PropertiesVerifyHashChanged(String),
    PropertiesVerifyClipboard,
    CopyText(String),
    RunCustomAction(CustomAction),
    GitStatusLoaded {
        pane_idx: usize,
        tab_id: u64,
        status: Option<GitRepoStatus>,
    },
    OpenTrash,
    OpenRecent,
    OpenStarred,
    ToggleStarPath(PathBuf),
    RemoveRecentPath(PathBuf),
    ClearRecentFiles,
    OpenConnectServerModal,
    ConnectServerProtocol(ServerProtocol),
    ConnectServerField(&'static str, String),
    ConnectServerSubmit,
    ConnectServerPickRecent(String),
    ConnectServerMountFinished {
        uri: String,
        result: Result<(), String>,
    },
    RestoreSelectedTrash,
    PurgeSelectedTrash,
    EmptyTrash,
    TrashOpFinished(Result<String, String>),
    BrowseArchive(PathBuf),
    ExtractArchiveHere(PathBuf),
    OpenExtractToModal(PathBuf),
    ExtractToField(&'static str, String),
    ExtractToSubmit,
    ArchivePasswordChanged(String),
    ArchivePasswordSubmit,
    OpenCompressModal,
    CompressField(&'static str, String),
    CompressFormat(ArchiveFormat),
    CompressSubmit,
    CompressSelected(ArchiveFormat),
    ArchiveExtractFinished {
        archive: PathBuf,
        dest_dir: PathBuf,
        result: Result<String, ArchiveExtractError>,
    },
    ArchiveCompressFinished(Result<(PathBuf, String), String>),
    ResetCurrentFolderPref,
    PruneStaleFolderPrefs,
    FolderPrefsPruned {
        remaining: HashMap<String, FolderPreference>,
        removed: usize,
    },
    OpenCreateLauncherModal,
    LauncherField(&'static str, String),
    LauncherTerminalToggled(bool),
    CreateLauncherSubmit,
    LauncherCreated(Result<PathBuf, String>),
    VolumesLoaded(Vec<VolumeDevice>),
    MountVolume(String),
    VolumeMounted(Result<PathBuf, String>),
    UnmountVolume(String),
    EjectDrive(String, String),
    VolumeOpFinished(Result<String, String>),
    FileManager1Event(FileManager1Request),
    SyncPortalTheme,
    PortalAppearanceLoaded(Option<PortalAppearance>),
    SetThemePack(String),
    OpenDiskAnalyzer,
    DiskAnalyzerLoaded(Result<DiskNode, String>),
    DiskAnalyzerSelect(PathBuf),
    OpenDuplicatesModal,
    DuplicatesLoaded(Result<Vec<DuplicateGroup>, String>),
    DuplicatesSetStrategy(KeepStrategy),
    DuplicatesTrashSelected,
    ToggleTerminalDrawer,
    TerminalInputChanged(String),
    TerminalSubmit,
    IpcReceived(IpcCommand),
    WindowOpened(window::Id),
    TakeScreenshot,
    ScreenshotCaptured(window::Screenshot),
    NavigateTo(PathBuf),
    GoBack,
    GoForward,
    JumpHistory(usize),
    GoUp,
    GoHome,
    Refresh,
    StartEditingLocation,
    CancelEditingLocation,
    LocationInputChanged(String),
    LocationAutocomplete,
    LocationSubmitted,
    FilterChanged(String),
    ClearFilter,
    ToggleHidden,
    ToggleBackupFiles,
    ToggleGroupByKind,
    ToggleColumn(&'static str),
    ToggleTheme,
    SetViewMode(ViewMode),
    SortBy(SortColumn),
    ToggleBookmarkCurrent,
    ToggleBookmarkPath(PathBuf),
    BookmarkRightClicked(PathBuf),
    OpenRenameBookmarkModal(PathBuf),
    RemoveBookmark(PathBuf),
    ToggleDropdown(ActiveDropdown),
    DismissDropdown,
    OpenSaveWorkspaceModal,
    LoadWorkspace(usize),
    DeleteWorkspace(usize),
    ViewportScrolled(usize, scrollable::Viewport),
    EntryClicked(usize, PathBuf),
    EntryMiddleClicked(usize, PathBuf),
    EntryRightClicked(usize, PathBuf),
    EmptyAreaRightClicked(usize),
    MillerEntryClicked(usize, PathBuf, bool),
    MillerChainLoaded {
        pane_idx: usize,
        tab_id: u64,
        columns: Vec<MillerColumn>,
    },
    StartMarquee,
    FinishPointerDrag,
    DragDropOnDir(PathBuf),
    ExternalFileDropped(PathBuf),
    NativeDnd(NativeDndEvent),
    DragHoverTargetResolved(Option<DropDestination>),
    DropTargetResolved(PendingDrop, Option<DropDestination>),
    OpenSelected,
    OpenWithDesktopApp(DesktopApp),
    OpenPathInNewTab(PathBuf),
    NewTab(usize),
    ReopenClosedTab,
    SelectTab(usize, usize),
    NextTab,
    PrevTab,
    CloseTab(usize, usize),
    TogglePinTab(usize, usize),
    TabRightClicked(usize, usize),
    DuplicateTab(usize, usize),
    CloseOtherTabs(usize, usize),
    CloseTabsToRight(usize, usize),
    MoveTabToOtherPane(usize, usize),
    SelectAll,
    DeselectAll,
    InvertSelection,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    OpenPreferencesModal,
    OpenShortcutsModal,
    PrefSelectTab(PreferencesTab),
    PrefToggle(&'static str, bool),
    PrefDefaultViewMode(ViewMode),
    PrefTerminalChanged(String),
    PrefThumbMaxMbChanged(String),
    PrefResetDefaults,
    CopySelected,
    CutSelected,
    Paste,
    CopySelectedPaths,
    TrashSelected,
    RequestPermanentDelete,
    StartInlineRename,
    InlineRenameChanged(String),
    CommitInlineRename,
    CancelInlineRename,
    OpenCreateDirModal,
    OpenCreateFileModal(Option<PathBuf>),
    OpenCreateSymlinkModal,
    OpenSelectPatternModal,
    ModalInputChanged(String),
    ModalConfirm,
    DismissModal,
    DismissContextMenu,
    ConflictApplyAllToggled(bool),
    ResolveConflict(ConflictAction),
    TogglePauseJob(JobId),
    CancelJob(JobId),
    DismissJob(JobId),
    ToggleJobsDrawer,
    Undo,
    Redo,
    UndoFinished(Result<(UndoAction, bool), String>),
    OpenTerminal,
    OpenAdminTerminal,
    DirectoryLoaded {
        pane_idx: usize,
        tab_id: u64,
        request_id: u64,
        result: Result<DirectoryListing, String>,
    },
    DesktopAppsLoaded(Vec<DesktopApp>),
    ThumbnailLoaded {
        path: PathBuf,
        bytes: Result<Vec<u8>, String>,
    },
    OpenFileResult(Result<(), String>),
    JobStreamEvent(UiJobEvent),
    WatchStreamEvent(UiWatchEvent),
    ModifiersChanged(Modifiers),
    CursorMoved(Point),
    WindowResized(Size),
    TypeAhead(String),
    KeyboardShortcut(Shortcut),
    ChooserFilenameChanged(String),
    ChooserCycleFilter,
    ChooserAccept,
    ChooserConfirmOverwrite,
    ChooserDismissOverwrite,
    ChooserCancel,
}

#[derive(Debug, Clone, Copy)]
pub enum Shortcut {
    Back,
    Forward,
    Up,
    Refresh,
    F5Key,
    F6Key,
    ToggleDualPane,
    ToggleSplitOrientation,
    ToggleSidebar,
    TabKey,
    ToggleHidden,
    FocusLocation,
    ToggleBookmark,
    ViewMode(ViewMode),
    NewTab,
    ReopenClosedTab,
    CloseTab,
    NextTab,
    PrevTab,
    SelectTabNumber(usize),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    DeselectAll,
    OpenPreferences,
    OpenShortcuts,
    OpenConnectServer,
    Escape,
    OpenSelected,
    MoveUp(bool),
    MoveDown(bool),
    ArrowLeftKey,
    ArrowRightKey,
    PageUp(bool),
    PageDown(bool),
    Home(bool),
    End(bool),
    SelectAll,
    SelectByPattern,
    Copy,
    Cut,
    Paste,
    Rename,
    NewFolder,
    Trash,
    PermanentDelete,
    Undo,
    Redo,
    OpenTerminal,
    OpenPalette(PaletteMode),
    OpenFindFiles,
    FocusFilter,
    TogglePreviewPane,
    QuickLook,
    Properties,
    ToggleTerminalDrawer,
}

#[derive(Debug, Clone)]
pub struct InlineRenameState {
    pub path: PathBuf,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub position: Point,
    pub target: Option<PathBuf>,
    pub target_is_dir: bool,
    pub target_mime: Option<String>,
    pub is_bookmark: bool,
    pub tab_target: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct PendingConflict {
    pub job_id: JobId,
    pub info: ConflictInfo,
    pub responder: Arc<Mutex<Option<oneshot::Sender<ConflictResolution>>>>,
    pub apply_to_all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerProtocol {
    Sftp,
    Smb,
    Dav,
    Davs,
}

impl ServerProtocol {
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Sftp => "sftp",
            Self::Smb => "smb",
            Self::Dav => "dav",
            Self::Davs => "davs",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP (SSH)",
            Self::Smb => "SMB / Windows",
            Self::Dav => "WebDAV",
            Self::Davs => "WebDAV (HTTPS)",
        }
    }

    pub fn default_port(self) -> &'static str {
        match self {
            Self::Sftp => "22",
            Self::Smb => "445",
            Self::Dav => "80",
            Self::Davs => "443",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConnectServerState {
    pub protocol: ServerProtocol,
    pub host: String,
    pub port: String,
    pub path: String,
    pub username: String,
    pub error: Option<String>,
    pub connecting: bool,
}

impl Default for ConnectServerState {
    fn default() -> Self {
        Self {
            protocol: ServerProtocol::Sftp,
            host: String::new(),
            port: String::new(),
            path: "/".to_string(),
            username: String::new(),
            error: None,
            connecting: false,
        }
    }
}

impl ConnectServerState {
    pub fn build_uri(&self) -> Option<String> {
        let host = self.host.trim();
        if host.is_empty() {
            return None;
        }
        // Allow users to paste a full URI directly into the Host box.
        if host.contains("://") {
            return Some(host.to_string());
        }
        let user = self.username.trim();
        let port = self.port.trim();
        let raw_path = self.path.trim();
        let clean_path = if raw_path.is_empty() {
            "/".to_string()
        } else if raw_path.starts_with('/') {
            raw_path.to_string()
        } else {
            format!("/{raw_path}")
        };
        let auth_user = if user.is_empty() {
            String::new()
        } else {
            format!("{user}@")
        };
        let auth_port = if port.is_empty() || port == self.protocol.default_port() {
            String::new()
        } else {
            format!(":{port}")
        };
        Some(format!(
            "{}://{auth_user}{host}{auth_port}{clean_path}",
            self.protocol.scheme()
        ))
    }
}

#[derive(Debug, Clone)]
pub struct OpenWithModalState {
    pub target: PathBuf,
    pub mime_type: String,
    pub query: String,
    pub set_as_default: bool,
    pub custom_cmd: String,
}

#[derive(Debug, Clone)]
pub enum ArchiveExtractError {
    PasswordRequired(String),
    Other(String),
}

#[derive(Debug, Clone)]
pub struct CompressModalState {
    pub sources: Vec<PathBuf>,
    pub dest_dir: PathBuf,
    pub filename: String,
    pub format: ArchiveFormat,
    pub password: String,
    pub confirm_password: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExtractToModalState {
    pub archive: PathBuf,
    pub dest_dir: String,
    pub password: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArchivePasswordModalState {
    pub archive: PathBuf,
    pub dest_dir: PathBuf,
    pub password: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateLauncherState {
    pub name: String,
    pub exec: String,
    pub comment: String,
    pub icon: String,
    pub categories: String,
    pub terminal: bool,
    pub error: Option<String>,
}

impl Default for CreateLauncherState {
    fn default() -> Self {
        Self {
            name: String::new(),
            exec: String::new(),
            comment: String::new(),
            icon: String::new(),
            categories: "Utility;".to_string(),
            terminal: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    CreateDir {
        name: String,
    },
    CreateFile {
        name: String,
        template: Option<PathBuf>,
    },
    CreateSymlink {
        target: PathBuf,
        link_name: String,
    },
    ConfirmPermanentDelete {
        targets: Vec<PathBuf>,
    },
    SelectByPattern {
        pattern: String,
    },
    SaveWorkspace {
        name: String,
    },
    RenameBookmark {
        path: PathBuf,
        name: String,
    },
    Preferences(PreferencesModalState),
    Shortcuts,
    ConnectServer(ConnectServerState),
    OpenWith(OpenWithModalState),
    Compress(CompressModalState),
    ExtractTo(ExtractToModalState),
    ArchivePassword(ArchivePasswordModalState),
    CreateLauncher(CreateLauncherState),
    Palette {
        mode: PaletteMode,
        query: String,
        selected: usize,
    },
    FindFiles(FindFilesForm),
    QuickLook {
        zoom: f32,
    },
    BulkRename(BulkRenameModalState),
    Properties(PropertiesModalState),
    DiskAnalyzer(DiskAnalyzerState),
    Duplicates(DuplicatesModalState),
    Conflict(PendingConflict),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackedJobState {
    Running,
    Paused,
    WaitingConflict,
    Completed(String),
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct TrackedJob {
    pub id: JobId,
    pub title: String,
    pub progress: JobProgress,
    pub state: TrackedJobState,
    pub control: JobControl,
}

#[derive(Debug)]
pub struct SearchTabState {
    pub label: String,
    pub root: PathBuf,
    pub matched_lines: HashMap<PathBuf, (usize, String)>,
    pub cancel: Arc<AtomicBool>,
    pub cancelled: bool,
}

/// Pre-formatted per-entry display strings so `view()` performs zero `chrono::Local`,
/// `humansize`, `format_unix_mode`, or `xdg_mime` work while scrolling.
#[derive(Debug, Clone)]
pub struct CachedEntryMeta {
    pub size: String,
    pub modified: String,
    pub permissions: String,
    pub mime: String,
    pub type_label: String,
}

#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub location: Location,
    pub history: NavigationHistory,
    pub location_input: String,
    pub editing_location: bool,
    pub filter: String,
    pub entries: Vec<FileEntry>,
    pub visible_indices: Vec<usize>,
    pub display_cache: Vec<Option<CachedEntryMeta>>,
    pub hidden_count: usize,
    pub selection: SelectionState,
    pub viewport: VirtualViewport,
    pub scroll_id: Id,
    pub miller_columns: Vec<MillerColumn>,
    pub search_tab: Option<SearchTabState>,
    pub git_status: Option<GitRepoStatus>,
    pub loading: bool,
    pub error: Option<String>,
    pub request_id: u64,
    pub pinned: bool,
}

impl Tab {
    fn new(id: u64, initial_path: PathBuf, pinned: bool) -> Self {
        let location_input = initial_path.display().to_string();
        Self {
            id,
            location: Location::Local(initial_path.clone()),
            history: NavigationHistory::new(initial_path),
            location_input,
            editing_location: false,
            filter: String::new(),
            entries: Vec::new(),
            visible_indices: Vec::new(),
            display_cache: Vec::new(),
            hidden_count: 0,
            selection: SelectionState::new(),
            viewport: VirtualViewport::default(),
            scroll_id: Id::unique(),
            miller_columns: Vec::new(),
            search_tab: None,
            git_status: None,
            loading: true,
            error: None,
            request_id: 0,
            pinned,
        }
    }

    fn new_location(id: u64, location: Location, pinned: bool) -> Self {
        match location {
            Location::Local(path) => Self::new(id, path, pinned),
            other => {
                let uri = other.to_uri();
                let mut tab = Self::new(id, fallback_home_dir(), pinned);
                tab.location = other;
                tab.location_input = uri;
                tab
            }
        }
    }

    pub fn current_dir(&self) -> &Path {
        self.history.current()
    }

    pub fn title(&self) -> String {
        if let Some(search) = &self.search_tab {
            return format!("Find: {}", search.label);
        }
        if !matches!(self.location, Location::Local(_)) {
            return self.location.display_title();
        }
        let current = self.current_dir();
        current
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| current.display().to_string())
    }

    pub fn rebuild_visible_cache(&mut self) {
        if self.filter.trim().is_empty() {
            self.visible_indices = (0..self.entries.len()).collect();
        } else {
            let matched = filter_entries(&self.entries, &self.filter);
            let idx_by_path: HashMap<&Path, usize> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.path.as_path(), i))
                .collect();
            self.visible_indices = matched
                .into_iter()
                .filter_map(|e| idx_by_path.get(e.path.as_path()).copied())
                .collect();
        }
    }

    pub fn reset_display_cache(&mut self) {
        self.display_cache = vec![None; self.entries.len()];
        self.rebuild_visible_cache();
    }

    pub fn display_meta(&self, entry_idx: usize) -> Option<&CachedEntryMeta> {
        self.display_cache.get(entry_idx).and_then(|o| o.as_ref())
    }

    pub fn ensure_display_cached(&mut self, assets: &mut AssetCache, view_mode: ViewMode) {
        let total = self.visible_indices.len();
        if total == 0 {
            return;
        }
        if self.display_cache.len() != self.entries.len() {
            self.display_cache = vec![None; self.entries.len()];
        }

        let icon_size = if matches!(view_mode, ViewMode::Icon | ViewMode::Thumbnail) {
            48
        } else {
            24
        };

        let range = match view_mode {
            ViewMode::DetailedList | ViewMode::MillerColumns => {
                if total <= VIRTUALIZE_LIST_THRESHOLD {
                    0..total
                } else {
                    visible_list_range(
                        total,
                        35.0,
                        self.viewport.scroll_y,
                        self.viewport.height,
                        28,
                    )
                }
            }
            ViewMode::Icon => {
                if total <= VIRTUALIZE_GRID_THRESHOLD {
                    0..total
                } else {
                    visible_grid_slice(
                        total,
                        116.0,
                        108.0,
                        8.0,
                        self.viewport.scroll_y,
                        self.viewport.width,
                        self.viewport.height,
                        5,
                    )
                    .item_range(total)
                }
            }
            ViewMode::Compact => {
                if total <= VIRTUALIZE_GRID_THRESHOLD {
                    0..total
                } else {
                    visible_grid_slice(
                        total,
                        210.0,
                        32.0,
                        6.0,
                        self.viewport.scroll_y,
                        self.viewport.width,
                        self.viewport.height,
                        7,
                    )
                    .item_range(total)
                }
            }
            ViewMode::Thumbnail => {
                if total <= VIRTUALIZE_GRID_THRESHOLD {
                    0..total
                } else {
                    visible_grid_slice(
                        total,
                        162.0,
                        172.0,
                        10.0,
                        self.viewport.scroll_y,
                        self.viewport.width,
                        self.viewport.height,
                        4,
                    )
                    .item_range(total)
                }
            }
        };

        for &entry_idx in &self.visible_indices[range] {
            if let Some(entry) = self.entries.get(entry_idx) {
                if let Some(existing) = self.display_cache[entry_idx].as_ref() {
                    assets.ensure_icon_for_mime(&existing.mime, entry.is_directory(), icon_size);
                } else {
                    let mime = assets.guess_mime_cached(entry);
                    assets.ensure_icon_for_mime(&mime, entry.is_directory(), icon_size);
                    let type_label = friendly_type_label(&mime, entry.is_directory());
                    self.display_cache[entry_idx] = Some(CachedEntryMeta {
                        size: entry.formatted_size(),
                        modified: entry.formatted_modified(),
                        permissions: entry.formatted_permissions(),
                        mime,
                        type_label,
                    });
                }
            }
        }
    }

    pub fn has_pending_thumbnails(
        &self,
        assets: &AssetCache,
        view_mode: ViewMode,
        thumbnails_enabled: bool,
    ) -> bool {
        if !thumbnails_enabled
            || !matches!(
                view_mode,
                ViewMode::Thumbnail | ViewMode::Icon | ViewMode::Compact
            )
        {
            return false;
        }
        self.visible_indices.iter().any(|&i| {
            self.entries.get(i).is_some_and(|e| {
                !e.is_directory()
                    && is_thumbnailable_path(&e.path)
                    && assets.needs_thumbnail(&e.path)
            })
        })
    }

    pub fn visible_entries(&self) -> Vec<&FileEntry> {
        self.visible_indices
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .collect()
    }

    pub fn visible_paths(&self) -> Vec<PathBuf> {
        self.visible_indices
            .iter()
            .filter_map(|&i| self.entries.get(i).map(|e| e.path.clone()))
            .collect()
    }
}

#[derive(Debug)]
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

impl Pane {
    pub fn active(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }

    pub fn active_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }
}

#[derive(Debug, Clone)]
pub struct PendingDrag {
    pub origin: Point,
    pub paths: Vec<PathBuf>,
    pub clicked_path: PathBuf,
    pub collapse_to_single_on_release: bool,
    pub activate_on_release: bool,
    pub miller_navigate_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum PendingDrop {
    SelfDrop { paths: Vec<PathBuf>, copy: bool },
    ExternalDrop { paths: Vec<PathBuf> },
}

pub struct QuickFm {
    pub profile: Option<String>,
    pub chooser: Option<ChooserSession>,
    pub config: AppConfig,
    pub folder_prefs: FolderPreferencesStore,
    pub themes: Vec<ThemePack>,
    pub active_theme: ThemePack,
    pub terminal_drawer_open: bool,
    pub embedded_terminal: Option<EmbeddedTerminal>,
    pub panes: [Pane; 2],
    pub active_pane: usize,
    pub dual_pane: bool,
    pub split_orientation: SplitOrientation,
    pub workspaces: Vec<WorkspaceLayout>,
    pub closed_tabs: Vec<PathBuf>,
    pub places: Vec<Place>,
    pub bookmarks: Vec<Bookmark>,
    pub starred: StarredStore,
    pub recent_servers: Vec<String>,
    pub volumes: Vec<VolumeDevice>,
    pub tree: DirectoryTreeState,
    pub templates: Vec<FileTemplate>,
    pub desktop_apps: Vec<DesktopApp>,
    pub custom_actions: Vec<CustomAction>,
    pub assets: AssetCache,
    pub prefetcher: Arc<DirPrefetcher>,
    pub thumb_pool: ThumbnailPool,
    pub frecency: FrecencyIndex,
    pub preview_data: Option<QuickLookPreview>,
    pub preview_loading: bool,
    preview_request_id: u64,
    pub view_mode: ViewMode,
    pub show_hidden: bool,
    pub sort: SortSpec,
    pub dark_mode: bool,
    pub vim: VimState,
    pub status_notice: Option<String>,
    pub clipboard: Option<ClipboardPayload>,
    pub inline_rename: Option<InlineRenameState>,
    pub context_menu: Option<ContextMenuState>,
    pub dropdown: Option<ActiveDropdown>,
    pub modal: Option<ActiveModal>,
    pub conflict_queue: VecDeque<PendingConflict>,
    pub jobs: Vec<TrackedJob>,
    pub jobs_drawer_open: bool,
    pub undo_journal: UndoJournal,
    pub marquee: Option<MarqueeSelection>,
    pub pending_drag: Option<PendingDrag>,
    pub dragging_paths: Option<Vec<PathBuf>>,
    pub drag_hover_target: Option<DropDestination>,
    pub native_drag_active: bool,
    last_drag_hit_test: Option<Instant>,
    pub window_size: Size,
    next_tab_id: u64,
    next_job_id: JobId,
    job_tx: Option<mpsc::UnboundedSender<JobEvent>>,
    watch_sync_tx: Option<mpsc::UnboundedSender<Vec<PathBuf>>>,
    pending_jobs: Vec<JobSpec>,
    pending_select_paths: Vec<PathBuf>,
    modifiers: Modifiers,
    cursor_pos: Point,
    last_click: Option<(PathBuf, Instant)>,
    pending_activation_token: Option<String>,
    screenshot_out: Option<PathBuf>,
}

impl QuickFm {
    pub fn boot_with_options(launch: LaunchOptions) -> (Self, Task<Message>) {
        let profile = launch.profile.clone();
        let config = load_config(profile.as_deref());
        let folder_prefs = load_folder_prefs(profile.as_deref());
        let starred = load_starred(profile.as_deref());
        let session = load_session(profile.as_deref());
        let recent_servers = session.recent_servers.clone();
        let themes = load_all_themes(profile.as_deref());
        let active_theme = resolve_theme(&themes, &config.theme);

        let mut next_tab_id = 1u64;
        let mut primary_tabs = Vec::new();
        let mut primary_active = 0usize;
        let mut secondary_tabs = Vec::new();
        let mut secondary_active = 0usize;
        let mut dual_pane = false;
        let mut split_orientation = SplitOrientation::Horizontal;

        let chooser = launch.chooser.map(|(request, response_path)| {
            let filename_input = request.current_name.clone().unwrap_or_default();
            let active_filter = if request.filters.is_empty() {
                None
            } else {
                Some(0)
            };
            ChooserSession {
                request,
                response_path,
                filename_input,
                active_filter,
                confirm_overwrite: None,
            }
        });
        let is_chooser = chooser.is_some();

        let mut initial_properties_targets: Vec<PathBuf> = Vec::new();
        if (launch.select_items || launch.open_properties) && !launch.initial_paths.is_empty() {
            let local_targets: Vec<PathBuf> = launch
                .initial_paths
                .into_iter()
                .filter_map(|raw| match Location::parse(&raw.to_string_lossy()) {
                    Location::Local(p) => Some(p),
                    _ => None,
                })
                .collect();
            if let Some(first) = local_targets.first() {
                let open_dir = first
                    .parent()
                    .filter(|par| par.is_dir())
                    .map(Path::to_path_buf)
                    .or_else(|| first.is_dir().then(|| first.clone()));
                if let Some(dir) = open_dir {
                    let mut tab =
                        Tab::new_location(next_tab_id, Location::Local(dir.clone()), false);
                    next_tab_id += 1;
                    let same_parent: Vec<PathBuf> = local_targets
                        .iter()
                        .filter(|p| p.parent() == Some(dir.as_path()))
                        .cloned()
                        .collect();
                    select_paths_in(&mut tab.selection, &same_parent);
                    primary_tabs.push(tab);
                }
                if launch.open_properties {
                    initial_properties_targets = local_targets;
                }
            }
        } else {
            let cli_targets: Vec<(Location, Option<PathBuf>)> = launch
                .initial_paths
                .into_iter()
                .filter_map(|raw| {
                    let loc = Location::parse(&raw.to_string_lossy());
                    match loc {
                        Location::Local(p) if p.is_dir() => Some((Location::Local(p), None)),
                        Location::Local(p) => {
                            let parent =
                                p.parent().filter(|par| par.is_dir()).map(Path::to_path_buf);
                            parent.map(|par| (Location::Local(par), Some(p)))
                        }
                        virtual_loc => Some((virtual_loc, None)),
                    }
                })
                .collect();

            if !cli_targets.is_empty() {
                if cli_targets
                    .iter()
                    .any(|(l, _)| matches!(l, Location::Trash))
                {
                    unstick_ubuntu_dock_trash_async();
                }
                if cli_targets
                    .iter()
                    .any(|(l, _)| matches!(l, Location::Local(p) if is_ubuntu_dock_mount_path(p)))
                {
                    unstick_ubuntu_dock_mounts_async();
                }
                for (loc, preselect) in cli_targets {
                    let mut tab = Tab::new_location(next_tab_id, loc, false);
                    if let Some(item) = preselect {
                        tab.selection.click(item);
                    }
                    primary_tabs.push(tab);
                    next_tab_id += 1;
                }
            } else if !is_chooser && config.restore_session {
                for t in &session.tabs {
                    if t.path.is_dir() {
                        primary_tabs.push(Tab::new(next_tab_id, t.path.clone(), t.pinned));
                        next_tab_id += 1;
                    }
                }
                if !primary_tabs.is_empty() {
                    primary_active = session.active_tab.min(primary_tabs.len() - 1);
                }
                for t in &session.secondary_tabs {
                    if t.path.is_dir() {
                        secondary_tabs.push(Tab::new(next_tab_id, t.path.clone(), t.pinned));
                        next_tab_id += 1;
                    }
                }
                if !secondary_tabs.is_empty() {
                    secondary_active = session.secondary_active_tab.min(secondary_tabs.len() - 1);
                }
                dual_pane = session.dual_pane;
                split_orientation = session.split_orientation;
            }
        }

        let home = fallback_home_dir();
        if primary_tabs.is_empty() {
            primary_tabs.push(Tab::new(next_tab_id, home.clone(), false));
            next_tab_id += 1;
        }
        if secondary_tabs.is_empty() {
            secondary_tabs.push(Tab::new(next_tab_id, home, false));
            next_tab_id += 1;
        }

        let dark_mode = active_theme.is_dark;
        let show_hidden = config.show_hidden;
        let show_backup = config.show_backup_files;
        let group_by_kind = config.group_by_kind;
        let sort = config.sort_spec();
        let view_mode = config.default_view_mode;
        let prefetcher = DirPrefetcher::new(PrefetchSettings {
            show_hidden,
            show_backup,
            sort,
            group_by_kind,
        });

        let mut app = Self {
            profile: profile.clone(),
            chooser,
            config,
            folder_prefs,
            themes,
            active_theme,
            terminal_drawer_open: false,
            embedded_terminal: None,
            panes: [
                Pane {
                    tabs: primary_tabs,
                    active_tab: primary_active,
                },
                Pane {
                    tabs: secondary_tabs,
                    active_tab: secondary_active,
                },
            ],
            active_pane: 0,
            dual_pane,
            split_orientation,
            workspaces: session.workspaces,
            closed_tabs: Vec::new(),
            places: default_places(),
            bookmarks: load_gtk_bookmarks(),
            starred,
            recent_servers,
            volumes: if std::env::var_os("QUICKFM_HIDE_HOST_VOLUMES").is_some() {
                Vec::new()
            } else {
                let mut vols = list_network_and_fstab_volumes_sync();
                vols.extend(mounted_volumes().into_iter().map(|p| VolumeDevice {
                    object_path: String::new(),
                    drive_path: None,
                    label: p.name,
                    device: String::new(),
                    mount_point: Some(p.path),
                    fstab_target: None,
                    total_bytes: 0,
                    available_bytes: 0,
                    removable: false,
                    ejectable: false,
                    is_network: false,
                }));
                vols
            },
            tree: DirectoryTreeState::new(),
            templates: list_templates(),
            desktop_apps: Vec::new(),
            custom_actions: load_custom_actions(profile.as_deref()),
            assets: AssetCache::new(),
            prefetcher,
            thumb_pool: ThumbnailPool::new(4),
            frecency: FrecencyIndex::load_from(
                &state_dir(profile.as_deref()).join("frecency.toml"),
            ),
            preview_data: None,
            preview_loading: false,
            preview_request_id: 0,
            view_mode,
            show_hidden,
            sort,
            dark_mode,
            vim: VimState::new(),
            status_notice: None,
            clipboard: None,
            inline_rename: None,
            context_menu: None,
            dropdown: None,
            modal: launch
                .open_find_files
                .then(|| ActiveModal::FindFiles(FindFilesForm::default())),
            conflict_queue: VecDeque::new(),
            jobs: Vec::new(),
            jobs_drawer_open: false,
            undo_journal: UndoJournal::default(),
            marquee: None,
            pending_drag: None,
            dragging_paths: None,
            drag_hover_target: None,
            native_drag_active: false,
            last_drag_hit_test: None,
            window_size: Size::new(1280.0, 800.0),
            next_tab_id,
            next_job_id: 1,
            job_tx: None,
            watch_sync_tx: None,
            pending_jobs: Vec::new(),
            pending_select_paths: Vec::new(),
            modifiers: Modifiers::empty(),
            cursor_pos: Point::new(260.0, 160.0),
            last_click: None,
            pending_activation_token: launch.activation_token,
            screenshot_out: launch.screenshot_out,
        };

        if let Some(init_dir) = app.active_tab().location.as_local().map(Path::to_path_buf) {
            app.apply_folder_preference(&init_dir);
        }

        let load_tabs = app.reload_all_tabs();
        let load_apps = Task::perform(
            async {
                tokio::task::spawn_blocking(discover_desktop_apps)
                    .await
                    .unwrap_or_default()
            },
            Message::DesktopAppsLoaded,
        );
        let load_vols = if std::env::var_os("QUICKFM_HIDE_HOST_VOLUMES").is_some() {
            Task::none()
        } else {
            Task::perform(list_volumes(), Message::VolumesLoaded)
        };
        let load_portal = if app.config.follow_system_theme {
            Task::perform(query_portal_appearance(), Message::PortalAppearanceLoaded)
        } else {
            Task::none()
        };
        let focus_chooser = if let Some(c) = &app.chooser
            && c.request.mode == ChooserMode::SaveFile
        {
            let (_, stem_end) = filename_stem_range(&c.filename_input, false);
            let id = Id::new(CHOOSER_FILENAME_INPUT_ID);
            Task::batch([
                operation::focus(id.clone()),
                operation::select_range(id, 0, stem_end),
            ])
        } else {
            Task::none()
        };
        let attach_startup = window::oldest().then(|id| {
            id.map(|id| Task::done(Message::WindowOpened(id)))
                .unwrap_or_else(Task::none)
        });
        let schedule_shot = if app.screenshot_out.is_some() {
            Task::perform(
                async {
                    tokio::time::sleep(Duration::from_millis(900)).await;
                },
                |()| Message::TakeScreenshot,
            )
        } else {
            Task::none()
        };
        let open_props = if !initial_properties_targets.is_empty() {
            app.open_properties_for_targets(initial_properties_targets)
        } else {
            Task::none()
        };
        (
            app,
            Task::batch([
                load_tabs,
                load_apps,
                load_vols,
                load_portal,
                focus_chooser,
                attach_startup,
                schedule_shot,
                open_props,
            ]),
        )
    }

    pub fn title(&self) -> String {
        if let Some(c) = &self.chooser {
            return format!("{} — QuickFM", c.request.title);
        }
        let tab = self.active_tab();
        match &self.profile {
            Some(p) => format!("{} — QuickFM [{p}]", tab.title()),
            None => format!("{} — QuickFM", tab.title()),
        }
    }

    pub fn is_dragging_within_dir(&self, dir: &Path) -> bool {
        self.dragging_paths
            .as_ref()
            .is_some_and(|paths| !paths.is_empty() && paths.iter().all(|p| p.parent() == Some(dir)))
    }

    pub fn is_drop_dir_highlighted(&self, dir: &Path) -> bool {
        let hovered =
            self.drag_hover_target.as_ref() == Some(&DropDestination::Dir(dir.to_path_buf()));
        if !hovered {
            return false;
        }
        // Don't highlight a directory if one of the dragged items is that directory itself.
        !self
            .dragging_paths
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|p| p == dir || dir.starts_with(p)))
    }

    fn execute_dir_drop(
        &mut self,
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        copy: bool,
        skip_same_parent: bool,
    ) {
        if sources.is_empty() || !dest_dir.is_dir() {
            return;
        }
        let filtered: Vec<PathBuf> = sources
            .into_iter()
            .filter(|src| {
                if src == &dest_dir || dest_dir.starts_with(src) {
                    return false;
                }
                if (!copy || skip_same_parent) && src.parent() == Some(dest_dir.as_path()) {
                    return false;
                }
                true
            })
            .collect();
        if filtered.is_empty() {
            return;
        }
        if copy {
            self.enqueue_job(JobSpec::Copy {
                sources: filtered,
                dest_dir,
            });
        } else {
            self.enqueue_job(JobSpec::Move {
                sources: filtered,
                dest_dir,
            });
        }
    }

    pub fn theme(&self) -> Theme {
        self.active_theme.to_iced_theme()
    }

    pub fn active_tab(&self) -> &Tab {
        self.panes[self.active_pane].active()
    }

    fn active_tab_mut(&mut self) -> &mut Tab {
        self.panes[self.active_pane].active_mut()
    }

    pub fn other_pane_idx(&self) -> usize {
        1 - self.active_pane
    }

    pub fn is_cut_path(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|cb| cb.op == ClipboardOp::Cut && cb.paths.iter().any(|p| p == path))
    }

    pub fn open_with_for_context(&self) -> Vec<&DesktopApp> {
        let Some(menu) = &self.context_menu else {
            return Vec::new();
        };
        let Some(mime) = &menu.target_mime else {
            return Vec::new();
        };
        apps_for_mime(&self.desktop_apps, mime)
    }

    pub fn custom_actions_for_context(&self) -> Vec<&CustomAction> {
        let Some(menu) = &self.context_menu else {
            return Vec::new();
        };
        let Some(target) = &menu.target else {
            return Vec::new();
        };
        let mime = menu
            .target_mime
            .as_deref()
            .unwrap_or("application/octet-stream");
        matching_actions(&self.custom_actions, target, menu.target_is_dir, mime)
    }

    pub fn active_job_count(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.state,
                    TrackedJobState::Running
                        | TrackedJobState::Paused
                        | TrackedJobState::WaitingConflict
                )
            })
            .count()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let events = event::listen_with(|evt, status, id| match evt {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                Some(Message::ModifiersChanged(m))
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                record_cursor_pos(position);
                None
            }
            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Back | mouse::Button::Other(8),
            )) => Some(Message::GoBack),
            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Forward | mouse::Button::Other(9),
            )) => Some(Message::GoForward),
            Event::Window(window::Event::Opened { .. }) => Some(Message::WindowOpened(id)),
            Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
            Event::Window(window::Event::FileDropped(path)) => {
                Some(Message::ExternalFileDropped(path))
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) => {
                let ignored = status == event::Status::Ignored;

                if matches!(key.as_ref(), Key::Named(Named::Tab)) && modifiers == Modifiers::CTRL {
                    return Some(Message::KeyboardShortcut(Shortcut::NextTab));
                }
                if matches!(key.as_ref(), Key::Named(Named::Tab))
                    && modifiers == (Modifiers::CTRL | Modifiers::SHIFT)
                {
                    return Some(Message::KeyboardShortcut(Shortcut::PrevTab));
                }
                if matches!(key.as_ref(), Key::Named(Named::Tab)) && modifiers.is_empty() {
                    return Some(Message::KeyboardShortcut(Shortcut::TabKey));
                }

                let shortcut = match (key.as_ref(), modifiers) {
                    (Key::Named(Named::Escape), m) if m.is_empty() => Some(Shortcut::Escape),
                    (Key::Named(Named::F1), m) if m.is_empty() => Some(Shortcut::OpenShortcuts),
                    (Key::Character(","), m) if m.control() && !m.alt() => {
                        Some(Shortcut::OpenPreferences)
                    }
                    (Key::Character("k"), m) if m.control() && !m.alt() && !m.shift() => {
                        Some(Shortcut::OpenConnectServer)
                    }
                    (Key::Character("?"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::OpenShortcuts)
                    }
                    (Key::Character("."), m) if m.control() && !m.alt() && !m.shift() => {
                        Some(Shortcut::OpenTerminal)
                    }
                    (Key::Character("+" | "="), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ZoomIn)
                    }
                    (Key::Character("-" | "_"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ZoomOut)
                    }
                    (Key::Character("0"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ZoomReset)
                    }
                    (Key::Named(Named::PageDown), m) if m.control() && !m.alt() => {
                        Some(Shortcut::NextTab)
                    }
                    (Key::Named(Named::PageUp), m) if m.control() && !m.alt() => {
                        Some(Shortcut::PrevTab)
                    }
                    (Key::Character(ch), m)
                        if m == Modifiers::ALT
                            && ch.len() == 1
                            && ch.as_bytes()[0].is_ascii_digit() =>
                    {
                        let digit = (ch.as_bytes()[0] - b'0') as usize;
                        (digit >= 1).then_some(Shortcut::SelectTabNumber(digit - 1))
                    }
                    (Key::Named(Named::ArrowLeft), m) if m == Modifiers::ALT => {
                        Some(Shortcut::Back)
                    }
                    (Key::Named(Named::ArrowRight), m) if m == Modifiers::ALT => {
                        Some(Shortcut::Forward)
                    }
                    (Key::Named(Named::ArrowUp), m) if m == Modifiers::ALT => Some(Shortcut::Up),
                    (Key::Named(Named::F3), m) if m.shift() => {
                        Some(Shortcut::ToggleSplitOrientation)
                    }
                    (Key::Named(Named::F3), m) if m.is_empty() => Some(Shortcut::ToggleDualPane),
                    (Key::Named(Named::F9), m) if m.is_empty() => Some(Shortcut::ToggleSidebar),
                    (Key::Named(Named::F5), m) if m.is_empty() => Some(Shortcut::F5Key),
                    (Key::Named(Named::F6), m) if m.is_empty() => Some(Shortcut::F6Key),
                    (Key::Character("r"), m) if m.control() && !m.alt() => Some(Shortcut::Refresh),
                    (Key::Named(Named::F2), m) if m.is_empty() && ignored => Some(Shortcut::Rename),
                    (Key::Named(Named::F4), m) if m.is_empty() => Some(Shortcut::OpenTerminal),
                    (Key::Character("p"), m) if m.control() && m.shift() && !m.alt() => {
                        Some(Shortcut::OpenPalette(PaletteMode::Commands))
                    }
                    (Key::Character("p"), m) if m.control() && !m.shift() && !m.alt() => {
                        Some(Shortcut::OpenPalette(PaletteMode::FrecencyJump))
                    }
                    (Key::Character("f"), m) if m.control() && m.shift() && !m.alt() => {
                        Some(Shortcut::OpenFindFiles)
                    }
                    (Key::Character("f"), m) if m.control() && !m.shift() && !m.alt() => {
                        Some(Shortcut::FocusFilter)
                    }
                    (Key::Character("i"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::TogglePreviewPane)
                    }
                    (Key::Named(Named::Space), m) if m.is_empty() && ignored => {
                        Some(Shortcut::QuickLook)
                    }
                    (Key::Character("`"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ToggleTerminalDrawer)
                    }
                    (Key::Character("l"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::FocusLocation)
                    }
                    (Key::Character("d"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ToggleBookmark)
                    }
                    (Key::Character("1"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ViewMode(ViewMode::Icon))
                    }
                    (Key::Character("2"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ViewMode(ViewMode::Compact))
                    }
                    (Key::Character("3"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ViewMode(ViewMode::Thumbnail))
                    }
                    (Key::Character("4"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ViewMode(ViewMode::DetailedList))
                    }
                    (Key::Character("5"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ViewMode(ViewMode::MillerColumns))
                    }
                    (Key::Character("h"), m) if m.control() && !m.alt() => {
                        Some(Shortcut::ToggleHidden)
                    }
                    (Key::Character("t"), m) if m.control() && m.shift() && !m.alt() => {
                        Some(Shortcut::ReopenClosedTab)
                    }
                    (Key::Character("t"), m) if m.control() && !m.alt() => Some(Shortcut::NewTab),
                    (Key::Character("w"), m) if m.control() && !m.alt() => Some(Shortcut::CloseTab),
                    (Key::Character("n"), m) if m.control() && m.shift() && !m.alt() => {
                        Some(Shortcut::NewFolder)
                    }
                    (Key::Character("s"), m) if m.control() && !m.alt() && ignored => {
                        Some(Shortcut::SelectByPattern)
                    }
                    (Key::Character("a"), m) if m.control() && m.shift() && !m.alt() && ignored => {
                        Some(Shortcut::DeselectAll)
                    }
                    (Key::Character("a"), m) if m.control() && !m.alt() && ignored => {
                        Some(Shortcut::SelectAll)
                    }
                    (Key::Character("c"), m) if m.control() && !m.alt() && ignored => {
                        Some(Shortcut::Copy)
                    }
                    (Key::Character("x"), m) if m.control() && !m.alt() && ignored => {
                        Some(Shortcut::Cut)
                    }
                    (Key::Character("v"), m) if m.control() && !m.alt() && ignored => {
                        Some(Shortcut::Paste)
                    }
                    (Key::Character("z"), m) if m.control() && m.shift() && !m.alt() && ignored => {
                        Some(Shortcut::Redo)
                    }
                    (Key::Character("z"), m)
                        if m.control() && !m.shift() && !m.alt() && ignored =>
                    {
                        Some(Shortcut::Undo)
                    }
                    (Key::Named(Named::Delete), m) if m.shift() && ignored => {
                        Some(Shortcut::PermanentDelete)
                    }
                    (Key::Named(Named::Delete), m) if m.is_empty() && ignored => {
                        Some(Shortcut::Trash)
                    }
                    (Key::Named(Named::ArrowUp), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::MoveUp(m.shift()))
                    }
                    (Key::Named(Named::ArrowDown), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::MoveDown(m.shift()))
                    }
                    (Key::Named(Named::ArrowLeft), m) if m.is_empty() && ignored => {
                        Some(Shortcut::ArrowLeftKey)
                    }
                    (Key::Named(Named::ArrowRight), m) if m.is_empty() && ignored => {
                        Some(Shortcut::ArrowRightKey)
                    }
                    (Key::Named(Named::PageUp), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::PageUp(m.shift()))
                    }
                    (Key::Named(Named::PageDown), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::PageDown(m.shift()))
                    }
                    (Key::Named(Named::Home), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::Home(m.shift()))
                    }
                    (Key::Named(Named::End), m) if !m.alt() && !m.control() && ignored => {
                        Some(Shortcut::End(m.shift()))
                    }
                    (Key::Named(Named::Enter), m) if m == Modifiers::ALT => {
                        Some(Shortcut::Properties)
                    }
                    (Key::Named(Named::Enter), m) if m.is_empty() && ignored => {
                        Some(Shortcut::OpenSelected)
                    }
                    _ => None,
                };

                if let Some(sc) = shortcut {
                    return Some(Message::KeyboardShortcut(sc));
                }

                if ignored
                    && !modifiers.control()
                    && !modifiers.alt()
                    && !modifiers.logo()
                    && let Some(t) = text
                {
                    let s = t.as_str();
                    if !s.is_empty() && s.chars().all(|c| !c.is_control()) {
                        return Some(Message::TypeAhead(s.to_string()));
                    }
                }

                None
            }
            _ => None,
        });

        let jobs = Subscription::run(job_event_stream).map(Message::JobStreamEvent);
        let watch = Subscription::run(watch_event_stream).map(Message::WatchStreamEvent);

        let mut subs = vec![events, jobs, watch];
        if self.screenshot_out.is_none() {
            subs.push(Subscription::run(dnd::dnd_event_stream).map(Message::NativeDnd));
        }
        if self.chooser.is_none() && self.screenshot_out.is_none() {
            let fm1 = Subscription::run(file_manager1_stream).map(Message::FileManager1Event);
            let sock = ipc_socket_path(self.profile.as_deref());
            let ipc = Subscription::run_with(sock, ipc_event_stream).map(Message::IpcReceived);
            subs.push(fm1);
            subs.push(ipc);
        }
        if self.modifiers.control() && self.modal.is_none() {
            subs.push(event::listen_with(|evt, _status, _id| match evt {
                Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                    let y = match delta {
                        mouse::ScrollDelta::Lines { y, .. }
                        | mouse::ScrollDelta::Pixels { y, .. } => y,
                    };
                    if y > 0.0 {
                        Some(Message::ZoomIn)
                    } else if y < 0.0 {
                        Some(Message::ZoomOut)
                    } else {
                        None
                    }
                }
                _ => None,
            }));
        }
        if self.marquee.is_some() || self.pending_drag.is_some() {
            subs.push(event::listen_with(|evt, _status, _id| match evt {
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    record_cursor_pos(position);
                    Some(Message::CursorMoved(position))
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::FinishPointerDrag)
                }
                _ => None,
            }));
        } else if self.dragging_paths.is_some() && !self.native_drag_active {
            subs.push(event::listen_with(|evt, _status, _id| match evt {
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    Some(Message::FinishPointerDrag)
                }
                _ => None,
            }));
        }
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Noop => Task::none(),

            Message::FocusPane(idx) => {
                if idx < 2 && (idx == 0 || self.dual_pane) {
                    self.active_pane = idx;
                }
                Task::none()
            }

            Message::ToggleDualPane => {
                self.dual_pane = !self.dual_pane;
                if !self.dual_pane {
                    self.active_pane = 0;
                } else {
                    self.active_pane = 1;
                    // Mirror active directory if secondary pane has not been loaded yet
                    if self.panes[1].active().entries.is_empty() {
                        let cur = self.panes[0].active().current_dir().to_path_buf();
                        let tab = self.panes[1].active_mut();
                        tab.history = NavigationHistory::new(cur.clone());
                        tab.location_input = cur.display().to_string();
                    }
                }
                self.persist_session();
                self.sync_watched_dirs();
                if self.dual_pane {
                    self.reload_tab(1, self.panes[1].active_tab, false)
                } else {
                    Task::none()
                }
            }

            Message::ToggleSplitOrientation => {
                self.split_orientation = match self.split_orientation {
                    SplitOrientation::Horizontal => SplitOrientation::Vertical,
                    SplitOrientation::Vertical => SplitOrientation::Horizontal,
                };
                self.persist_session();
                Task::none()
            }

            Message::SwitchActivePane => {
                if self.dual_pane {
                    self.active_pane = self.other_pane_idx();
                }
                Task::none()
            }

            Message::CrossPaneCopy => {
                if !self.dual_pane {
                    return Task::none();
                }
                let ordered = self.active_tab().visible_paths();
                let sources = self.active_tab().selection.effective_targets(&ordered);
                if sources.is_empty() {
                    self.status_notice = Some("Select item(s) to copy to other pane".to_string());
                    return Task::none();
                }
                let dest_dir = self.panes[self.other_pane_idx()]
                    .active()
                    .current_dir()
                    .to_path_buf();
                self.enqueue_job(JobSpec::Copy { sources, dest_dir });
                Task::none()
            }

            Message::CrossPaneMove => {
                if !self.dual_pane {
                    return Task::none();
                }
                let ordered = self.active_tab().visible_paths();
                let sources = self.active_tab().selection.effective_targets(&ordered);
                if sources.is_empty() {
                    self.status_notice = Some("Select item(s) to move to other pane".to_string());
                    return Task::none();
                }
                let dest_dir = self.panes[self.other_pane_idx()]
                    .active()
                    .current_dir()
                    .to_path_buf();
                self.enqueue_job(JobSpec::Move { sources, dest_dir });
                Task::none()
            }

            Message::ToggleSidebar => {
                self.config.sidebar_visible = !self.config.sidebar_visible;
                self.persist_config();
                Task::none()
            }

            Message::SetSidebarMode(mode) => {
                self.config.sidebar_mode = mode;
                self.persist_config();
                if mode == SidebarMode::Tree
                    && let Some(first_root) = self.tree.roots.first().cloned()
                    && !self.tree.children.contains_key(&first_root)
                {
                    return self.update(Message::TreeToggleExpand(first_root));
                }
                Task::none()
            }

            Message::TreeToggleExpand(dir) => {
                if self.tree.expanded.contains(&dir) {
                    self.tree.expanded.remove(&dir);
                    return Task::none();
                }
                if directory_permission_denied(&dir) {
                    self.status_notice =
                        Some(format!("Permission denied: cannot open {}", dir.display()));
                    return Task::none();
                }
                self.tree.expanded.insert(dir.clone());
                if self.tree.children.contains_key(&dir) || self.tree.loading.contains(&dir) {
                    return Task::none();
                }
                self.tree.loading.insert(dir.clone());
                let show_hidden = self.show_hidden;
                Task::perform(load_subdirectories(dir, show_hidden), |(p, kids)| {
                    Message::TreeChildrenLoaded(p, kids)
                })
            }

            Message::TreeChildrenLoaded(dir, kids) => {
                self.tree.loading.remove(&dir);
                self.tree.children.insert(dir, kids);
                Task::none()
            }

            Message::ToggleVimMode => {
                self.config.keymap = match self.config.keymap {
                    KeymapMode::Default => KeymapMode::Vim,
                    KeymapMode::Vim => KeymapMode::Default,
                };
                self.vim.exit_visual();
                self.persist_config();
                self.status_notice = Some(match self.config.keymap {
                    KeymapMode::Vim => "Vim keymap enabled (j/k/h/l, gg/G, v, /, yy/dd/pp)".into(),
                    KeymapMode::Default => "Standard desktop keymap enabled".into(),
                });
                Task::none()
            }

            Message::TogglePreviewPane => {
                self.config.preview_pane_visible = !self.config.preview_pane_visible;
                self.persist_config();
                if self.config.preview_pane_visible {
                    return self.request_preview_for_selected();
                }
                Task::none()
            }

            Message::OpenQuickLook => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                if self.active_tab().selection.primary(&ordered).is_none() {
                    self.status_notice = Some("Select a file or folder for Quick Look".to_string());
                    return Task::none();
                }
                self.modal = Some(ActiveModal::QuickLook { zoom: 1.0 });
                self.request_preview_for_selected()
            }

            Message::QuickLookZoom(delta) => {
                if let Some(ActiveModal::QuickLook { zoom }) = &mut self.modal {
                    *zoom = (*zoom + delta).clamp(0.25, 4.0);
                }
                Task::none()
            }

            Message::QuickLookStep(delta) => {
                let ordered = self.active_tab().visible_paths();
                if ordered.is_empty() {
                    return Task::none();
                }
                if delta < 0 {
                    self.active_tab_mut()
                        .selection
                        .move_cursor(-1, &ordered, false);
                } else {
                    self.active_tab_mut()
                        .selection
                        .move_cursor(1, &ordered, false);
                }
                if let Some(ActiveModal::QuickLook { zoom }) = &mut self.modal {
                    *zoom = 1.0;
                }
                self.request_preview_for_selected()
            }

            Message::QuickLookOpen => {
                self.modal = None;
                self.update(Message::OpenSelected)
            }

            Message::QuickLookRename => {
                self.modal = None;
                self.update(Message::StartInlineRename)
            }

            Message::QuickLookTrash => {
                self.modal = None;
                self.update(Message::TrashSelected)
            }

            Message::OpenWithDialog(target) => {
                self.context_menu = None;
                let mime_type = self
                    .active_tab()
                    .entries
                    .iter()
                    .find(|e| e.path == target)
                    .map(|e| self.assets.guess_mime(e))
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                self.modal = Some(ActiveModal::OpenWith(OpenWithModalState {
                    target,
                    mime_type,
                    query: String::new(),
                    set_as_default: false,
                    custom_cmd: String::new(),
                }));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::OpenWithQueryChanged(q) => {
                if let Some(ActiveModal::OpenWith(st)) = &mut self.modal {
                    st.query = q;
                }
                Task::none()
            }

            Message::OpenWithToggleDefault(v) => {
                if let Some(ActiveModal::OpenWith(st)) = &mut self.modal {
                    st.set_as_default = v;
                }
                Task::none()
            }

            Message::OpenWithCustomCmdChanged(cmd) => {
                if let Some(ActiveModal::OpenWith(st)) = &mut self.modal {
                    st.custom_cmd = cmd;
                }
                Task::none()
            }

            Message::OpenWithLaunchApp(app) => {
                let Some(ActiveModal::OpenWith(st)) = self.modal.take() else {
                    return Task::none();
                };
                if st.set_as_default {
                    let _ = set_default_app_for_mime(&st.mime_type, &app.id);
                }
                let target = st.target;
                let mime = st.mime_type;
                let name = app.name.clone();
                self.status_notice = Some(format!("Opening with {name}..."));
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let res = launch_desktop_app(&app, std::slice::from_ref(&target));
                            if res.is_ok() && target.is_file() {
                                record_recent_file(&target, &mime);
                            }
                            res
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Message::OpenFileResult,
                )
            }

            Message::OpenWithLaunchCustom => {
                let Some(ActiveModal::OpenWith(st)) = self.modal.take() else {
                    return Task::none();
                };
                let cmd_str = st.custom_cmd.trim().to_string();
                if cmd_str.is_empty() {
                    return Task::none();
                }
                let target = st.target;
                let mime = st.mime_type;
                self.status_notice = Some(format!("Launching '{cmd_str}'..."));
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let mut parts = cmd_str.split_whitespace();
                            let prog = parts.next().ok_or_else(|| "Empty command".to_string())?;
                            let mut cmd = std::process::Command::new(prog);
                            for a in parts {
                                cmd.arg(a);
                            }
                            cmd.arg(&target);
                            cmd.spawn()
                                .map_err(|e| format!("Failed to launch {prog}: {e}"))?;
                            if target.is_file() {
                                record_recent_file(&target, &mime);
                            }
                            Ok(())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Message::OpenFileResult,
                )
            }

            Message::PreviewLoaded { request_id, result } => {
                if request_id != self.preview_request_id {
                    return Task::none();
                }
                self.preview_loading = false;
                match result {
                    Ok(preview) => self.preview_data = Some(preview),
                    Err(err) => {
                        self.preview_data = None;
                        self.status_notice = Some(format!("Preview error: {err}"));
                    }
                }
                Task::none()
            }

            Message::OpenPalette(mode) => {
                self.context_menu = None;
                self.dropdown = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::Palette {
                    mode,
                    query: String::new(),
                    selected: 0,
                });
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::PaletteMove(delta) => {
                if let Some(ActiveModal::Palette {
                    mode,
                    query,
                    selected,
                }) = &self.modal
                {
                    let count = build_palette_entries(self, *mode, query).len();
                    if count > 0 {
                        let next =
                            (*selected as isize + delta).clamp(0, (count - 1) as isize) as usize;
                        if let Some(ActiveModal::Palette { selected, .. }) = &mut self.modal {
                            *selected = next;
                        }
                    }
                }
                Task::none()
            }

            Message::ExecutePaletteAction(action) => {
                self.modal = None;
                self.update(*action)
            }

            Message::OpenFindFilesModal => {
                self.context_menu = None;
                self.dropdown = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::FindFiles(FindFilesForm::default()));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::FindFormChanged(field, val) => {
                if let Some(ActiveModal::FindFiles(form)) = &mut self.modal {
                    match field {
                        "name" => form.name_pattern = val,
                        "content" => form.content_regex = val,
                        "min_kb" => form.min_size_kb = val,
                        "max_kb" => form.max_size_kb = val,
                        "days" => form.modified_days = val,
                        _ => {}
                    }
                }
                Task::none()
            }

            Message::FindFormToggle(field, checked) => {
                if let Some(ActiveModal::FindFiles(form)) = &mut self.modal {
                    match field {
                        "gitignore" => form.respect_gitignore = checked,
                        "hidden" => form.include_hidden = checked,
                        "global" => form.global_scope = checked,
                        _ => {}
                    }
                }
                Task::none()
            }

            Message::FindFormToggleType(cat) => {
                if let Some(ActiveModal::FindFiles(form)) = &mut self.modal {
                    if let Some(pos) = form.file_types.iter().position(|c| *c == cat) {
                        form.file_types.remove(pos);
                    } else {
                        form.file_types.push(cat);
                    }
                }
                Task::none()
            }

            Message::FindFormPickHistory(query) => {
                if let Some(ActiveModal::FindFiles(form)) = &mut self.modal {
                    form.name_pattern = query;
                }
                Task::none()
            }

            Message::FindFormClearHistory => {
                self.config.search_history.clear();
                self.persist_config();
                Task::none()
            }

            Message::SearchBatchReceived {
                pane_idx,
                tab_id,
                hits,
            } => {
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    if tab.search_tab.is_none() {
                        return Task::none();
                    }
                    let added = hits.len();
                    tab.entries.reserve(added);
                    tab.display_cache.resize(tab.entries.len() + added, None);
                    for h in hits {
                        if let Some(ml) = h.matched_line
                            && let Some(st) = &mut tab.search_tab
                        {
                            st.matched_lines.insert(h.entry.path.clone(), ml);
                        }
                        tab.entries.push(h.entry);
                    }
                    tab.rebuild_visible_cache();
                    tab.ensure_display_cached(&mut self.assets, self.view_mode);
                    tab.error = None;
                    self.status_notice =
                        Some(format!("Searching... {} match(es)", tab.entries.len()));
                }
                Task::none()
            }

            Message::SearchFinished {
                pane_idx,
                tab_id,
                total,
                cancelled,
                error,
            } => {
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    tab.loading = false;
                    if let Some(err) = error {
                        tab.error = Some(err.clone());
                        self.status_notice = Some(format!("Search error: {err}"));
                    } else {
                        let was_cancelled =
                            cancelled || tab.search_tab.as_ref().is_some_and(|st| st.cancelled);
                        if let Some(st) = &mut tab.search_tab {
                            st.cancelled = was_cancelled;
                        }
                        let shown = tab.entries.len().max(total);
                        self.status_notice = Some(if was_cancelled {
                            format!("Search stopped: {shown} match(es)")
                        } else {
                            format!("Search finished: {shown} match(es)")
                        });
                    }
                }
                Task::none()
            }

            Message::StopSearch(pane_idx, tab_id) => {
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    if let Some(st) = &mut tab.search_tab {
                        st.cancel.store(true, Ordering::Relaxed);
                        st.cancelled = true;
                    }
                    tab.loading = false;
                    self.status_notice =
                        Some(format!("Search stopped: {} match(es)", tab.entries.len()));
                }
                Task::none()
            }

            Message::OpenContainingFolder(path) => {
                self.context_menu = None;
                let Some(parent) = path.parent().map(Path::to_path_buf) else {
                    return Task::none();
                };
                let task = self.open_tab_in_pane(self.active_pane, parent);
                self.active_tab_mut().selection.click(path);
                task
            }

            Message::FocusFilterBar => operation::focus(Id::new(FILTER_INPUT_ID)),

            Message::OpenBulkRenameModal => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let mut targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    targets = ordered;
                }
                if targets.is_empty() {
                    self.status_notice = Some("No items available to bulk rename".to_string());
                    return Task::none();
                }
                self.modal = Some(ActiveModal::BulkRename(BulkRenameModalState {
                    targets,
                    spec: BulkRenameSpec::default(),
                }));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::BulkRenameField(field, val) => {
                if let Some(ActiveModal::BulkRename(st)) = &mut self.modal {
                    match field {
                        "find" => st.spec.find = val,
                        "replace" => st.spec.replace = val,
                        "prefix" => st.spec.prefix = val,
                        "suffix" => st.spec.suffix_before_ext = val,
                        "template" => st.spec.template = val,
                        "start" => {
                            if let Ok(n) = val.trim().parse::<usize>() {
                                st.spec.counter_start = n;
                            }
                        }
                        "pad" => {
                            if let Ok(n) = val.trim().parse::<usize>() {
                                st.spec.counter_pad = n.clamp(1, 10);
                            }
                        }
                        _ => {}
                    }
                }
                Task::none()
            }

            Message::BulkRenameToggle(field, checked) => {
                if let Some(ActiveModal::BulkRename(st)) = &mut self.modal {
                    match field {
                        "regex" => st.spec.use_regex = checked,
                        "case" => st.spec.case_sensitive = checked,
                        "template" => st.spec.use_template = checked,
                        _ => {}
                    }
                }
                Task::none()
            }

            Message::BulkRenameCase(style) => {
                if let Some(ActiveModal::BulkRename(st)) = &mut self.modal {
                    st.spec.case_style = style;
                }
                Task::none()
            }

            Message::ExecuteBulkRename => {
                let Some(ActiveModal::BulkRename(st)) = self.modal.take() else {
                    return Task::none();
                };
                match preview_bulk_rename(&st.targets, &st.spec) {
                    Ok(preview) => {
                        self.status_notice = Some("Executing bulk rename...".to_string());
                        Task::perform(
                            async move {
                                execute_bulk_rename(preview)
                                    .await
                                    .map_err(|e| e.to_string())
                            },
                            Message::BulkRenameFinished,
                        )
                    }
                    Err(e) => {
                        self.status_notice = Some(e);
                        Task::none()
                    }
                }
            }

            Message::BulkRenameFinished(res) => match res {
                Ok(undo) => {
                    self.status_notice = Some(undo.description());
                    self.undo_journal.record(undo);
                    self.reload_all_tabs()
                }
                Err(err) => {
                    self.status_notice = Some(format!("Bulk rename failed (rolled back): {err}"));
                    self.reload_all_tabs()
                }
            },

            Message::OpenPropertiesModal => {
                let ordered = self.active_tab().visible_paths();
                let mut targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    targets.push(self.active_tab().current_dir().to_path_buf());
                }
                self.open_properties_for_targets(targets)
            }

            Message::PropertiesSelectTab(tab) => {
                let mut trigger_sums = false;
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.active_tab = tab;
                    if tab == PropertiesTab::Checksums
                        && !st.is_dir
                        && st.targets.len() == 1
                        && st.checksums.is_none()
                        && !st.checksums_loading
                    {
                        trigger_sums = true;
                    }
                }
                if trigger_sums {
                    return self.update(Message::PropertiesComputeChecksums);
                }
                Task::none()
            }

            Message::PropertiesStatsLoaded(stats) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.stats = Some(stats);
                    st.stats_loading = false;
                }
                Task::none()
            }

            Message::PropertiesToggleBit(bit) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.mode ^= bit;
                    st.octal_input = format!("{:04o}", st.mode & 0o7777);
                }
                Task::none()
            }

            Message::PropertiesOctalChanged(val) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.octal_input = val.clone();
                    if let Some(parsed) = parse_octal_mode(&val) {
                        st.mode = parsed;
                    }
                }
                Task::none()
            }

            Message::PropertiesRecursiveToggled(checked) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.recursive_chmod = checked;
                }
                Task::none()
            }

            Message::PropertiesApplyPermissions => {
                let Some(ActiveModal::Properties(st)) = &self.modal else {
                    return Task::none();
                };
                let targets = st.targets.clone();
                let mode = st.mode;
                let recursive = st.recursive_chmod;
                Task::perform(
                    async move {
                        apply_unix_permissions(targets, mode, recursive)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::PropertiesPermissionsFinished,
                )
            }

            Message::PropertiesPermissionsFinished(res) => match res {
                Ok(n) => {
                    self.status_notice = Some(format!("Updated permissions on {n} item(s)"));
                    self.reload_all_tabs()
                }
                Err(e) => {
                    self.status_notice = Some(format!("chmod failed: {e}"));
                    Task::none()
                }
            },

            Message::PropertiesSetDefaultApp(app_id) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    let mime = st.mime_type.clone();
                    match set_default_app_for_mime(&mime, &app_id) {
                        Ok(()) => {
                            st.default_app_id = Some(app_id.clone());
                            self.status_notice =
                                Some(format!("Set default app for {mime} -> {app_id}"));
                        }
                        Err(e) => {
                            self.status_notice = Some(format!("Failed to set default app: {e}"));
                        }
                    }
                }
                Task::none()
            }

            Message::PropertiesComputeChecksums => {
                let target = if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.checksums_loading = true;
                    st.targets.first().cloned()
                } else {
                    None
                };
                let Some(path) = target else {
                    return Task::none();
                };
                Task::perform(
                    async move { compute_checksums(path).await.map_err(|e| e.to_string()) },
                    Message::PropertiesChecksumsLoaded,
                )
            }

            Message::PropertiesChecksumsLoaded(res) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.checksums_loading = false;
                    match res {
                        Ok(sums) => st.checksums = Some(sums),
                        Err(e) => self.status_notice = Some(format!("Checksum error: {e}")),
                    }
                }
                Task::none()
            }

            Message::PropertiesVerifyHashChanged(val) => {
                if let Some(ActiveModal::Properties(st)) = &mut self.modal {
                    st.verify_hash_input = val;
                }
                Task::none()
            }

            Message::PropertiesVerifyClipboard => {
                if let Some(clip) = read_text_from_system_clipboard()
                    && let Some(ActiveModal::Properties(st)) = &mut self.modal
                {
                    st.verify_hash_input = clip.trim().to_string();
                }
                Task::none()
            }

            Message::CopyText(txt) => {
                match copy_text_to_system_clipboard(&txt) {
                    Ok(()) => self.status_notice = Some("Copied to clipboard".to_string()),
                    Err(e) => self.status_notice = Some(format!("Clipboard error: {e}")),
                }
                Task::none()
            }

            Message::RunCustomAction(action) => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                let dir = self.active_tab().current_dir().to_path_buf();
                let name = action.name.clone();
                self.status_notice = Some(format!("Running action '{name}'..."));
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            run_custom_action(&action, &targets, &dir)
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    Message::OpenFileResult,
                )
            }

            Message::GitStatusLoaded {
                pane_idx,
                tab_id,
                status,
            } => {
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    tab.git_status = status;
                }
                Task::none()
            }

            Message::OpenTrash => self.navigate_location(Location::Trash),

            Message::OpenRecent => self.navigate_location(Location::Recent),

            Message::OpenStarred => self.navigate_location(Location::Starred),

            Message::ToggleStarPath(path) => {
                self.context_menu = None;
                let now_starred = self.starred.toggle(path.clone());
                let store = self.starred.clone();
                let profile = self.profile.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = save_starred(profile.as_deref(), &store);
                });
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.status_notice = Some(if now_starred {
                    format!("Starred '{name}'")
                } else {
                    format!("Removed '{name}' from Starred")
                });
                if matches!(self.active_tab().location, Location::Starred) {
                    let p = self.active_pane;
                    let idx = self.panes[p].active_tab;
                    return self.reload_tab(p, idx, true);
                }
                Task::none()
            }

            Message::RemoveRecentPath(path) => {
                self.context_menu = None;
                let target = path.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = remove_recent_file(&target);
                });
                if matches!(self.active_tab().location, Location::Recent) {
                    self.active_tab_mut().entries.retain(|e| e.path != path);
                    self.active_tab_mut().reset_display_cache();
                    let vm = self.view_mode;
                    self.panes[self.active_pane]
                        .active_mut()
                        .ensure_display_cached(&mut self.assets, vm);
                }
                self.status_notice = Some("Removed item from Recent Files".to_string());
                Task::none()
            }

            Message::ClearRecentFiles => {
                tokio::task::spawn_blocking(|| {
                    let _ = clear_recent_files();
                });
                if matches!(self.active_tab().location, Location::Recent) {
                    let tab = self.active_tab_mut();
                    tab.entries.clear();
                    tab.reset_display_cache();
                    tab.selection.clear_all();
                }
                self.status_notice = Some("Cleared Recent Files history".to_string());
                Task::none()
            }

            Message::OpenConnectServerModal => {
                self.context_menu = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::ConnectServer(ConnectServerState::default()));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::ConnectServerProtocol(proto) => {
                if let Some(ActiveModal::ConnectServer(st)) = &mut self.modal {
                    st.protocol = proto;
                    st.error = None;
                }
                Task::none()
            }

            Message::ConnectServerField(field, val) => {
                if let Some(ActiveModal::ConnectServer(st)) = &mut self.modal {
                    match field {
                        "host" => st.host = val,
                        "port" => st.port = val,
                        "path" => st.path = val,
                        "user" => st.username = val,
                        _ => {}
                    }
                    st.error = None;
                }
                Task::none()
            }

            Message::ConnectServerPickRecent(uri) => self.connect_to_server_uri(uri),

            Message::ConnectServerSubmit => {
                let uri = match &mut self.modal {
                    Some(ActiveModal::ConnectServer(st)) => match st.build_uri() {
                        Some(u) => u,
                        None => {
                            st.error = Some("Enter a server hostname or URI".to_string());
                            return Task::none();
                        }
                    },
                    _ => return Task::none(),
                };
                self.connect_to_server_uri(uri)
            }

            Message::ConnectServerMountFinished { uri, result } => match result {
                Ok(()) => {
                    self.modal = None;
                    self.status_notice = Some(format!("Connected to {uri}"));
                    self.navigate_location(Location::parse(&uri))
                }
                Err(err) => {
                    if let Some(ActiveModal::ConnectServer(st)) = &mut self.modal {
                        st.connecting = false;
                        st.error = Some(err.clone());
                    } else {
                        self.status_notice = Some(format!("Connect failed: {err}"));
                    }
                    Task::none()
                }
            },

            Message::RestoreSelectedTrash => {
                let ordered = self.active_tab().visible_paths();
                let ids: Vec<String> = self
                    .active_tab()
                    .selection
                    .effective_targets(&ordered)
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                if ids.is_empty() {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        restore_trash_ids(ids)
                            .await
                            .map(|n| format!("Restored {n} item(s) from Trash"))
                            .map_err(|e| e.to_string())
                    },
                    Message::TrashOpFinished,
                )
            }

            Message::PurgeSelectedTrash => {
                let ordered = self.active_tab().visible_paths();
                let ids: Vec<String> = self
                    .active_tab()
                    .selection
                    .effective_targets(&ordered)
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                if ids.is_empty() {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        purge_trash_ids(ids)
                            .await
                            .map(|n| format!("Permanently deleted {n} trashed item(s)"))
                            .map_err(|e| e.to_string())
                    },
                    Message::TrashOpFinished,
                )
            }

            Message::EmptyTrash => Task::perform(
                async {
                    empty_trash()
                        .await
                        .map(|()| "Emptied Trash".to_string())
                        .map_err(|e| e.to_string())
                },
                Message::TrashOpFinished,
            ),

            Message::TrashOpFinished(res) => {
                match res {
                    Ok(msg) => self.status_notice = Some(msg),
                    Err(e) => self.status_notice = Some(format!("Trash error: {e}")),
                }
                self.reload_all_tabs()
            }

            Message::BrowseArchive(archive) => {
                self.context_menu = None;
                self.navigate_location(Location::Archive {
                    archive,
                    inner: PathBuf::new(),
                })
            }

            Message::ExtractArchiveHere(archive) => {
                self.context_menu = None;
                let dest = default_extract_dest(&archive, self.active_tab().current_dir());
                let stem_name = archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "archive".into());
                self.status_notice = Some(format!("Extracting {stem_name}..."));
                spawn_extract_task(archive, dest, None)
            }

            Message::OpenExtractToModal(archive) => {
                self.context_menu = None;
                self.dropdown = None;
                let default_dest = default_extract_dest(&archive, self.active_tab().current_dir());
                self.modal = Some(ActiveModal::ExtractTo(ExtractToModalState {
                    archive,
                    dest_dir: default_dest.display().to_string(),
                    password: String::new(),
                    error: None,
                }));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::ExtractToField(field, val) => {
                if let Some(ActiveModal::ExtractTo(st)) = &mut self.modal {
                    match field {
                        "dest" => st.dest_dir = val,
                        "password" => st.password = val,
                        _ => {}
                    }
                    st.error = None;
                }
                Task::none()
            }

            Message::ExtractToSubmit => {
                let Some(ActiveModal::ExtractTo(mut st)) = self.modal.take() else {
                    return Task::none();
                };
                let trimmed = st.dest_dir.trim();
                if trimmed.is_empty() {
                    st.error = Some("Destination path cannot be empty".into());
                    self.modal = Some(ActiveModal::ExtractTo(st));
                    return Task::none();
                }
                let dest = expand_user_path(trimmed);
                let pw = (!st.password.is_empty()).then_some(st.password);
                self.status_notice = Some(format!("Extracting to {}...", dest.display()));
                spawn_extract_task(st.archive, dest, pw)
            }

            Message::ArchivePasswordChanged(val) => {
                if let Some(ActiveModal::ArchivePassword(st)) = &mut self.modal {
                    st.password = val;
                    st.error = None;
                }
                Task::none()
            }

            Message::ArchivePasswordSubmit => {
                let Some(ActiveModal::ArchivePassword(mut st)) = self.modal.take() else {
                    return Task::none();
                };
                if st.password.is_empty() {
                    st.error = Some("Please enter a password".into());
                    self.modal = Some(ActiveModal::ArchivePassword(st));
                    return Task::none();
                }
                self.status_notice = Some("Unlocking & extracting archive...".into());
                spawn_extract_task(st.archive, st.dest_dir, Some(st.password))
            }

            Message::OpenCompressModal => {
                self.context_menu = None;
                self.dropdown = None;
                let ordered = self.active_tab().visible_paths();
                let sources = self.active_tab().selection.effective_targets(&ordered);
                if sources.is_empty() {
                    self.status_notice = Some("Select one or more items to compress".into());
                    return Task::none();
                }
                let dest_dir = self.active_tab().current_dir().to_path_buf();
                let filename = if sources.len() == 1 {
                    sources[0]
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "archive".into())
                } else {
                    "archive".to_string()
                };
                self.modal = Some(ActiveModal::Compress(CompressModalState {
                    sources,
                    dest_dir,
                    filename,
                    format: ArchiveFormat::Zip,
                    password: String::new(),
                    confirm_password: String::new(),
                    error: None,
                }));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::CompressField(field, val) => {
                if let Some(ActiveModal::Compress(st)) = &mut self.modal {
                    match field {
                        "name" => st.filename = val,
                        "password" => st.password = val,
                        "confirm" => st.confirm_password = val,
                        _ => {}
                    }
                    st.error = None;
                }
                Task::none()
            }

            Message::CompressFormat(fmt) => {
                if let Some(ActiveModal::Compress(st)) = &mut self.modal {
                    st.format = fmt;
                    if !fmt.supports_password() {
                        st.password.clear();
                        st.confirm_password.clear();
                    }
                    st.error = None;
                }
                Task::none()
            }

            Message::CompressSubmit => {
                let Some(ActiveModal::Compress(mut st)) = self.modal.take() else {
                    return Task::none();
                };
                let trimmed = st.filename.trim();
                if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
                    st.error = Some("Enter a valid archive filename".into());
                    self.modal = Some(ActiveModal::Compress(st));
                    return Task::none();
                }
                let pw = if st.format.supports_password() && !st.password.is_empty() {
                    if st.password != st.confirm_password {
                        st.error = Some("Passwords do not match".into());
                        self.modal = Some(ActiveModal::Compress(st));
                        return Task::none();
                    }
                    Some(st.password)
                } else {
                    None
                };

                let ext_suffix = format!(".{}", st.format.extension());
                let final_name = if trimmed.to_ascii_lowercase().ends_with(&ext_suffix) {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}{ext_suffix}")
                };
                let out = st.dest_dir.join(final_name);
                let count = st.sources.len();
                let fmt = st.format;
                let sources = st.sources;
                self.status_notice = Some(format!("Compressing {count} item(s)..."));
                Task::perform(
                    async move {
                        compress_paths_with_password(sources, out, fmt, pw)
                            .await
                            .map(|p| {
                                let msg = format!("Created archive {}", p.display());
                                (p, msg)
                            })
                            .map_err(|e| e.to_string())
                    },
                    Message::ArchiveCompressFinished,
                )
            }

            Message::CompressSelected(fmt) => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let sources = self.active_tab().selection.effective_targets(&ordered);
                if sources.is_empty() {
                    return Task::none();
                }
                let parent = self.active_tab().current_dir().to_path_buf();
                let base = if sources.len() == 1 {
                    sources[0]
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "archive".into())
                } else {
                    "archive".to_string()
                };
                let out = parent.join(format!("{base}.{}", fmt.extension()));
                self.status_notice = Some(format!("Compressing {} item(s)...", sources.len()));
                Task::perform(
                    async move {
                        compress_paths_with_password(sources, out, fmt, None)
                            .await
                            .map(|p| {
                                let msg = format!("Created archive {}", p.display());
                                (p, msg)
                            })
                            .map_err(|e| e.to_string())
                    },
                    Message::ArchiveCompressFinished,
                )
            }

            Message::ArchiveExtractFinished {
                archive,
                dest_dir,
                result,
            } => match result {
                Ok(msg) => {
                    if self.config.select_after_operation {
                        self.pending_select_paths = vec![dest_dir];
                    }
                    self.status_notice = Some(msg);
                    self.reload_all_tabs()
                }
                Err(ArchiveExtractError::PasswordRequired(err_msg)) => {
                    self.status_notice = Some(err_msg.clone());
                    self.modal = Some(ActiveModal::ArchivePassword(ArchivePasswordModalState {
                        archive,
                        dest_dir,
                        password: String::new(),
                        error: Some(err_msg),
                    }));
                    operation::focus(Id::new(MODAL_INPUT_ID))
                }
                Err(ArchiveExtractError::Other(e)) => {
                    self.status_notice = Some(format!("Archive error: {e}"));
                    Task::none()
                }
            },

            Message::ArchiveCompressFinished(res) => {
                match res {
                    Ok((out_path, msg)) => {
                        if self.config.select_after_operation {
                            self.pending_select_paths = vec![out_path];
                        }
                        self.status_notice = Some(msg);
                    }
                    Err(e) => self.status_notice = Some(format!("Archive error: {e}")),
                }
                self.reload_all_tabs()
            }

            Message::ResetCurrentFolderPref => {
                self.dropdown = None;
                let key = self
                    .active_tab()
                    .current_dir()
                    .to_string_lossy()
                    .into_owned();
                let had_override = self.folder_prefs.folders.remove(&key).is_some();
                self.view_mode = self.config.default_view_mode;
                self.sort = self.config.sort_spec();
                self.show_hidden = self.config.show_hidden;
                self.prefetcher.update_settings(self.prefetch_settings());
                if had_override {
                    let store = self.folder_prefs.clone();
                    let prof = self.profile.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = save_folder_prefs(prof.as_deref(), &store);
                    });
                }
                self.status_notice = Some(if had_override {
                    "Reset folder view settings to global defaults".into()
                } else {
                    "Applied global default view settings to current folder".into()
                });
                let p = self.active_pane;
                let idx = self.panes[p].active_tab;
                self.reload_tab(p, idx, true)
            }

            Message::PruneStaleFolderPrefs => {
                self.dropdown = None;
                let mut store = self.folder_prefs.clone();
                self.status_notice = Some("Checking saved folder settings...".into());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let removed = store.prune_missing();
                            (store.folders, removed)
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(remaining, removed)| Message::FolderPrefsPruned { remaining, removed },
                )
            }

            Message::FolderPrefsPruned { remaining, removed } => {
                if removed > 0 {
                    self.folder_prefs.folders = remaining;
                    let store = self.folder_prefs.clone();
                    let prof = self.profile.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = save_folder_prefs(prof.as_deref(), &store);
                    });
                    self.status_notice =
                        Some(format!("Pruned {removed} stale per-folder view setting(s)"));
                } else {
                    self.status_notice =
                        Some("All saved per-folder settings are up to date".into());
                }
                Task::none()
            }

            Message::OpenCreateLauncherModal => {
                self.context_menu = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::CreateLauncher(CreateLauncherState::default()));
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::LauncherField(field, val) => {
                if let Some(ActiveModal::CreateLauncher(st)) = &mut self.modal {
                    match field {
                        "name" => st.name = val,
                        "exec" => st.exec = val,
                        "comment" => st.comment = val,
                        "icon" => st.icon = val,
                        "categories" => st.categories = val,
                        _ => {}
                    }
                    st.error = None;
                }
                Task::none()
            }

            Message::LauncherTerminalToggled(checked) => {
                if let Some(ActiveModal::CreateLauncher(st)) = &mut self.modal {
                    st.terminal = checked;
                }
                Task::none()
            }

            Message::CreateLauncherSubmit => {
                let Some(ActiveModal::CreateLauncher(mut st)) = self.modal.take() else {
                    return Task::none();
                };
                if st.name.trim().is_empty() {
                    st.error = Some("Launcher name is required".into());
                    self.modal = Some(ActiveModal::CreateLauncher(st));
                    return Task::none();
                }
                if st.exec.trim().is_empty() {
                    st.error = Some("Command (Exec) is required".into());
                    self.modal = Some(ActiveModal::CreateLauncher(st));
                    return Task::none();
                }
                let dir = self.active_tab().current_dir().to_path_buf();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            create_desktop_launcher(
                                &dir,
                                &st.name,
                                &st.exec,
                                &st.comment,
                                &st.icon,
                                &st.categories,
                                st.terminal,
                            )
                            .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::LauncherCreated,
                )
            }

            Message::LauncherCreated(res) => match res {
                Ok(path) => {
                    if self.config.select_after_operation {
                        self.pending_select_paths = vec![path.clone()];
                    }
                    self.status_notice = Some(format!(
                        "Created desktop launcher {}",
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    ));
                    self.reload_all_tabs()
                }
                Err(e) => {
                    self.status_notice = Some(format!("Failed to create launcher: {e}"));
                    Task::none()
                }
            },

            Message::VolumesLoaded(vols) => {
                self.volumes = vols;
                Task::none()
            }

            Message::MountVolume(target) => {
                self.status_notice = Some("Mounting volume...".to_string());
                Task::perform(mount_volume(target), Message::VolumeMounted)
            }

            Message::VolumeMounted(res) => match res {
                Ok(mp) => {
                    self.status_notice = Some(format!("Mounted at {}", mp.display()));
                    Task::batch([
                        Task::perform(list_volumes(), Message::VolumesLoaded),
                        self.navigate_active(mp),
                    ])
                }
                Err(e) => {
                    self.status_notice = Some(format!("Volume error: {e}"));
                    Task::perform(list_volumes(), Message::VolumesLoaded)
                }
            },

            Message::UnmountVolume(obj) => {
                self.status_notice = Some("Unmounting volume...".to_string());
                Task::perform(
                    async move {
                        unmount_volume(obj)
                            .await
                            .map(|()| "Unmounted volume safely".to_string())
                    },
                    Message::VolumeOpFinished,
                )
            }

            Message::EjectDrive(fs_obj, drive_obj) => {
                self.status_notice = Some("Ejecting drive...".to_string());
                Task::perform(
                    async move {
                        eject_drive(fs_obj, drive_obj)
                            .await
                            .map(|()| "Ejected drive safely".to_string())
                    },
                    Message::VolumeOpFinished,
                )
            }

            Message::VolumeOpFinished(res) => {
                match res {
                    Ok(msg) => self.status_notice = Some(msg),
                    Err(e) => self.status_notice = Some(format!("Volume error: {e}")),
                }
                Task::perform(list_volumes(), Message::VolumesLoaded)
            }

            Message::FileManager1Event(req) => match req {
                FileManager1Request::ShowFolders { paths, startup_id } => {
                    if paths.is_empty() {
                        focus_window_with_token(startup_id)
                    } else {
                        self.handle_ipc_command(IpcCommand::OpenPaths(paths), startup_id)
                    }
                }
                FileManager1Request::ShowItems { paths, startup_id } => {
                    self.handle_show_items(paths, startup_id)
                }
                FileManager1Request::ShowItemProperties { paths, startup_id } => {
                    self.handle_show_item_properties(paths, startup_id)
                }
            },

            Message::SyncPortalTheme => {
                self.config.follow_system_theme = true;
                self.persist_config();
                Task::perform(query_portal_appearance(), Message::PortalAppearanceLoaded)
            }

            Message::PortalAppearanceLoaded(maybe) => {
                if let Some(appearance) = maybe {
                    let target_id = if appearance.prefer_dark {
                        "adwaita-dark"
                    } else {
                        "adwaita-light"
                    };
                    self.active_theme = resolve_theme(&self.themes, target_id);
                    self.dark_mode = appearance.prefer_dark;
                    self.status_notice = Some(format!(
                        "Synced system portal theme ({})",
                        self.active_theme.name
                    ));
                }
                Task::none()
            }

            Message::OpenDiskAnalyzer => {
                self.context_menu = None;
                self.dropdown = None;
                let root = self.active_tab().current_dir().to_path_buf();
                let cancel = Arc::new(AtomicBool::new(false));
                let cancel_clone = Arc::clone(&cancel);
                self.modal = Some(ActiveModal::DiskAnalyzer(DiskAnalyzerState {
                    root_path: root.clone(),
                    current_path: root.clone(),
                    tree: None,
                    loading: true,
                    error: None,
                    cancel,
                }));
                Task::perform(
                    analyze_disk_usage(root, cancel_clone),
                    Message::DiskAnalyzerLoaded,
                )
            }

            Message::DiskAnalyzerLoaded(res) => {
                if let Some(ActiveModal::DiskAnalyzer(st)) = &mut self.modal {
                    st.loading = false;
                    match res {
                        Ok(tree) => st.tree = Some(tree),
                        Err(e) => st.error = Some(e),
                    }
                }
                Task::none()
            }

            Message::DiskAnalyzerSelect(path) => {
                if let Some(ActiveModal::DiskAnalyzer(st)) = &mut self.modal {
                    st.current_path = path;
                }
                Task::none()
            }

            Message::OpenDuplicatesModal => {
                self.context_menu = None;
                self.dropdown = None;
                let root = self.active_tab().current_dir().to_path_buf();
                let cancel = Arc::new(AtomicBool::new(false));
                let cancel_clone = Arc::clone(&cancel);
                let include_hidden = self.show_hidden;
                self.modal = Some(ActiveModal::Duplicates(DuplicatesModalState {
                    root_path: root.clone(),
                    groups: Vec::new(),
                    loading: true,
                    error: None,
                    strategy: KeepStrategy::KeepNewest,
                    cancel,
                }));
                Task::perform(
                    find_duplicates(root, 1, include_hidden, cancel_clone),
                    Message::DuplicatesLoaded,
                )
            }

            Message::DuplicatesLoaded(res) => {
                if let Some(ActiveModal::Duplicates(st)) = &mut self.modal {
                    st.loading = false;
                    match res {
                        Ok(groups) => st.groups = groups,
                        Err(e) => st.error = Some(e),
                    }
                }
                Task::none()
            }

            Message::DuplicatesSetStrategy(strat) => {
                if let Some(ActiveModal::Duplicates(st)) = &mut self.modal {
                    st.strategy = strat;
                }
                Task::none()
            }

            Message::DuplicatesTrashSelected => {
                let Some(ActiveModal::Duplicates(st)) = self.modal.take() else {
                    return Task::none();
                };
                let targets = select_duplicates_to_remove(&st.groups, st.strategy);
                if targets.is_empty() {
                    return Task::none();
                }
                self.enqueue_job(JobSpec::Trash { targets });
                Task::none()
            }

            Message::ToggleTerminalDrawer => {
                if self.terminal_drawer_open {
                    self.terminal_drawer_open = false;
                    return Task::none();
                }
                let cwd = self.active_tab().current_dir().to_path_buf();
                if self.embedded_terminal.is_none() {
                    match EmbeddedTerminal::spawn(&cwd) {
                        Ok(term) => {
                            self.embedded_terminal = Some(term);
                            self.terminal_drawer_open = true;
                        }
                        Err(err) => {
                            self.status_notice = Some(err);
                        }
                    }
                } else {
                    if let Some(term) = &mut self.embedded_terminal {
                        term.sync_cwd(&cwd);
                        term.poll_output();
                    }
                    self.terminal_drawer_open = true;
                }
                Task::none()
            }

            Message::TerminalInputChanged(val) => {
                if let Some(term) = &mut self.embedded_terminal {
                    term.poll_output();
                    term.input_line = val;
                }
                Task::none()
            }

            Message::TerminalSubmit => {
                if let Some(term) = &mut self.embedded_terminal {
                    let cmd = std::mem::take(&mut term.input_line);
                    term.send_command(&cmd);
                    std::thread::sleep(Duration::from_millis(30));
                    term.poll_output();
                }
                Task::none()
            }

            Message::WindowOpened(id) => {
                let attach_dnd = window::scale_factor(id).then(move |scale| {
                    window::run(id, move |win| {
                        let _ = dnd::attach_window(win, scale);
                    })
                    .discard()
                });
                if let Some(token) = self.pending_activation_token.take() {
                    return Task::batch([attach_dnd, activate_window_by_id(id, token)]);
                }
                attach_dnd
            }

            Message::TakeScreenshot => window::oldest().then(|id| {
                id.map(|win_id| window::screenshot(win_id).map(Message::ScreenshotCaptured))
                    .unwrap_or_else(Task::none)
            }),

            Message::ScreenshotCaptured(shot) => {
                if let Some(out_path) = self.screenshot_out.take() {
                    let _ = save_rgba_png(&out_path, shot.size.width, shot.size.height, &shot.rgba);
                }
                iced::exit()
            }

            Message::IpcReceived(cmd) => self.handle_ipc_command(cmd, None),

            Message::ModifiersChanged(m) => {
                self.modifiers = m;
                Task::none()
            }

            Message::CursorMoved(pt) => {
                let pt = clamped_point(pt);
                self.cursor_pos = pt;
                if let Some(marquee) = &mut self.marquee {
                    marquee.current = pt;
                    if marquee.is_meaningful() {
                        let rect = marquee.rect();
                        let pane_left = if self.config.sidebar_visible {
                            self.config.sidebar_width + 2.0
                        } else {
                            0.0
                        };
                        let pane_top = 122.0;
                        let vp = self.active_tab().viewport;
                        let ordered = self.active_tab().visible_paths();
                        let hits = match self.view_mode {
                            ViewMode::DetailedList => {
                                marquee_hit_list(ordered.len(), 35.0, vp.scroll_y, rect, pane_top)
                            }
                            ViewMode::Icon => marquee_hit_grid(
                                ordered.len(),
                                116.0,
                                108.0,
                                8.0,
                                vp.width,
                                vp.scroll_y,
                                rect,
                                Point::new(pane_left, pane_top),
                            ),
                            ViewMode::Compact => marquee_hit_grid(
                                ordered.len(),
                                210.0,
                                32.0,
                                6.0,
                                vp.width,
                                vp.scroll_y,
                                rect,
                                Point::new(pane_left, pane_top),
                            ),
                            ViewMode::Thumbnail => marquee_hit_grid(
                                ordered.len(),
                                162.0,
                                172.0,
                                10.0,
                                vp.width,
                                vp.scroll_y,
                                rect,
                                Point::new(pane_left, pane_top),
                            ),
                            ViewMode::MillerColumns => Vec::new(),
                        };
                        let selected_paths: Vec<PathBuf> = hits
                            .into_iter()
                            .filter_map(|i| ordered.get(i).cloned())
                            .collect();
                        let additive = self.modifiers.control();
                        self.active_tab_mut()
                            .selection
                            .set_marquee_selection(selected_paths, additive);
                    }
                } else if let Some(pd) = &self.pending_drag {
                    let dx = pt.x - pd.origin.x;
                    let dy = pt.y - pd.origin.y;
                    if dx * dx + dy * dy >= 36.0
                        && let Some(pd) = self.pending_drag.take()
                    {
                        let copy_preferred = self.modifiers.control();
                        let paths = pd.paths;
                        self.dragging_paths = Some(paths.clone());
                        self.last_click = None;
                        if dnd::start_file_drag(paths, copy_preferred) {
                            self.native_drag_active = true;
                        }
                    }
                }
                Task::none()
            }

            Message::StartMarquee => {
                self.context_menu = None;
                self.dropdown = None;
                self.pending_drag = None;
                let pos = last_cursor_pos();
                self.cursor_pos = pos;
                self.marquee = Some(MarqueeSelection {
                    origin: pos,
                    current: pos,
                });
                Task::none()
            }

            Message::FinishPointerDrag => {
                self.marquee = None;
                if let Some(pd) = self.pending_drag.take() {
                    if pd.collapse_to_single_on_release {
                        self.active_tab_mut()
                            .selection
                            .click(pd.clicked_path.clone());
                        if let Some(c) = &mut self.chooser
                            && c.request.mode == ChooserMode::SaveFile
                            && !pd.clicked_path.is_dir()
                            && let Some(name) = pd.clicked_path.file_name()
                        {
                            c.filename_input = name.to_string_lossy().into_owned();
                            c.confirm_overwrite = None;
                        }
                    }
                    if pd.activate_on_release {
                        self.last_click = None;
                        return self.activate_path(pd.clicked_path);
                    }
                    if let Some(dir) = pd.miller_navigate_dir {
                        return self.navigate_active(dir);
                    }
                    if self.config.preview_pane_visible {
                        return self.request_preview_for_selected();
                    }
                }
                if !self.native_drag_active {
                    self.dragging_paths = None;
                    self.drag_hover_target = None;
                }
                Task::none()
            }

            Message::DragDropOnDir(dest_dir) => {
                if self.native_drag_active {
                    return Task::none();
                }
                let Some(sources) = self.dragging_paths.take() else {
                    return Task::none();
                };
                self.execute_dir_drop(sources, dest_dir, self.modifiers.control(), false);
                Task::none()
            }

            Message::ExternalFileDropped(path) => {
                if path.is_dir() && self.modifiers.is_empty() {
                    return self.navigate_active(path);
                }
                let dest_dir = self.active_tab().current_dir().to_path_buf();
                if path.parent() == Some(dest_dir.as_path()) {
                    return Task::none();
                }
                self.enqueue_job(JobSpec::Copy {
                    sources: vec![path],
                    dest_dir,
                });
                Task::none()
            }

            Message::NativeDnd(ev) => match ev {
                NativeDndEvent::DragStarted => {
                    self.native_drag_active = true;
                    Task::none()
                }
                NativeDndEvent::DragEnded => {
                    self.native_drag_active = false;
                    self.dragging_paths = None;
                    self.pending_drag = None;
                    self.drag_hover_target = None;
                    Task::none()
                }
                NativeDndEvent::DragEntered { x, y } => {
                    self.last_drag_hit_test = Some(Instant::now());
                    hit_test_drop_target(Point::new(x, y)).map(Message::DragHoverTargetResolved)
                }
                NativeDndEvent::DragMoved { x, y } => {
                    let due = self
                        .last_drag_hit_test
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(32));
                    if due {
                        self.last_drag_hit_test = Some(Instant::now());
                        hit_test_drop_target(Point::new(x, y)).map(Message::DragHoverTargetResolved)
                    } else {
                        Task::none()
                    }
                }
                NativeDndEvent::DragLeft => {
                    self.drag_hover_target = None;
                    Task::none()
                }
                NativeDndEvent::SelfDrop { x, y, paths, copy } => {
                    self.drag_hover_target = None;
                    self.dragging_paths = None;
                    self.pending_drag = None;
                    self.native_drag_active = false;
                    hit_test_drop_target(Point::new(x, y)).map(move |dest| {
                        Message::DropTargetResolved(
                            PendingDrop::SelfDrop {
                                paths: paths.clone(),
                                copy,
                            },
                            dest,
                        )
                    })
                }
                NativeDndEvent::ExternalDrop { x, y, paths } => {
                    self.drag_hover_target = None;
                    hit_test_drop_target(Point::new(x, y)).map(move |dest| {
                        Message::DropTargetResolved(
                            PendingDrop::ExternalDrop {
                                paths: paths.clone(),
                            },
                            dest,
                        )
                    })
                }
            },

            Message::DragHoverTargetResolved(dest) => {
                self.drag_hover_target = dest;
                Task::none()
            }

            Message::DropTargetResolved(drop, dest) => match drop {
                PendingDrop::SelfDrop { paths, copy } => {
                    let do_copy = copy || self.modifiers.control();
                    match dest {
                        Some(DropDestination::Trash) => {
                            if !paths.is_empty() {
                                self.enqueue_job(JobSpec::Trash { targets: paths });
                            }
                        }
                        Some(DropDestination::Dir(dest_dir))
                        | Some(DropDestination::PaneDir { dir: dest_dir, .. }) => {
                            self.execute_dir_drop(paths, dest_dir, do_copy, false);
                        }
                        None => {}
                    }
                    Task::none()
                }
                PendingDrop::ExternalDrop { paths } => {
                    if paths.is_empty() {
                        return Task::none();
                    }
                    match dest {
                        Some(DropDestination::Trash) => {
                            self.enqueue_job(JobSpec::Trash { targets: paths });
                            Task::none()
                        }
                        Some(DropDestination::Dir(dest_dir)) => {
                            self.execute_dir_drop(paths, dest_dir, true, true);
                            Task::none()
                        }
                        Some(DropDestination::PaneDir { pane_idx, dir }) => {
                            if pane_idx < 2 && (pane_idx == 0 || self.dual_pane) {
                                self.active_pane = pane_idx;
                            }
                            if paths.len() == 1 && paths[0].is_dir() && self.modifiers.is_empty() {
                                return self.navigate_active(paths[0].clone());
                            }
                            self.execute_dir_drop(paths, dir, true, true);
                            Task::none()
                        }
                        None => {
                            if paths.len() == 1 && paths[0].is_dir() && self.modifiers.is_empty() {
                                return self.navigate_active(paths[0].clone());
                            }
                            let dest_dir = self.active_tab().current_dir().to_path_buf();
                            self.execute_dir_drop(paths, dest_dir, true, true);
                            Task::none()
                        }
                    }
                }
            },

            Message::WindowResized(size) => {
                self.window_size = size;
                let sidebar_w = if self.config.sidebar_visible {
                    self.config.sidebar_width
                } else {
                    0.0
                };
                let est_w =
                    ((size.width - sidebar_w) / if self.dual_pane { 2.0 } else { 1.0 }).max(240.0);
                let est_h = (size.height - 130.0).max(240.0);
                let tab = self.active_tab_mut();
                tab.viewport.width = est_w;
                tab.viewport.height = est_h;
                self.schedule_visible_thumbnails()
            }

            Message::ViewportScrolled(pane_idx, vp) => {
                if pane_idx < 2 {
                    let view_mode = self.view_mode;
                    let tab = self.panes[pane_idx].active_mut();
                    tab.viewport = VirtualViewport::from_scrollable(vp);
                    tab.ensure_display_cached(&mut self.assets, view_mode);
                    if pane_idx == self.active_pane {
                        return self.schedule_visible_thumbnails();
                    }
                }
                Task::none()
            }

            Message::NavigateTo(path) => {
                self.context_menu = None;
                self.dropdown = None;
                self.inline_rename = None;
                self.navigate_active(path)
            }

            Message::GoBack => {
                if self.modal.is_some() {
                    return Task::none();
                }
                self.context_menu = None;
                self.dropdown = None;
                self.inline_rename = None;
                let target = self.active_tab_mut().history.go_back().map(PathBuf::from);
                if let Some(path) = target {
                    self.apply_folder_preference(&path);
                    let pane = self.active_pane;
                    let tab = self.panes[pane].active_tab;
                    self.sync_location_and_reload(pane, tab, path)
                } else {
                    Task::none()
                }
            }

            Message::GoForward => {
                if self.modal.is_some() {
                    return Task::none();
                }
                self.context_menu = None;
                self.dropdown = None;
                self.inline_rename = None;
                let target = self
                    .active_tab_mut()
                    .history
                    .go_forward()
                    .map(PathBuf::from);
                if let Some(path) = target {
                    self.apply_folder_preference(&path);
                    let pane = self.active_pane;
                    let tab = self.panes[pane].active_tab;
                    self.sync_location_and_reload(pane, tab, path)
                } else {
                    Task::none()
                }
            }

            Message::JumpHistory(hist_idx) => {
                self.dropdown = None;
                let target = self
                    .active_tab_mut()
                    .history
                    .jump_to(hist_idx)
                    .map(PathBuf::from);
                if let Some(path) = target {
                    self.apply_folder_preference(&path);
                    let pane = self.active_pane;
                    let tab = self.panes[pane].active_tab;
                    self.sync_location_and_reload(pane, tab, path)
                } else {
                    Task::none()
                }
            }

            Message::GoUp => {
                self.context_menu = None;
                self.inline_rename = None;
                let parent_loc = self.active_tab().location.parent();
                if let Some(loc) = parent_loc {
                    self.navigate_location(loc)
                } else {
                    Task::none()
                }
            }

            Message::GoHome => {
                self.context_menu = None;
                self.navigate_active(fallback_home_dir())
            }

            Message::Refresh => {
                self.context_menu = None;
                self.bookmarks = load_gtk_bookmarks();
                self.templates = list_templates();
                self.custom_actions = load_custom_actions(None);
                let pane = self.active_pane;
                let tab = self.panes[pane].active_tab;
                let current_dir = self.panes[pane].tabs[tab].current_dir().to_path_buf();
                self.prefetcher.invalidate(&current_dir);
                Task::batch([
                    self.reload_tab(pane, tab, false),
                    Task::perform(list_volumes(), Message::VolumesLoaded),
                ])
            }

            Message::StartEditingLocation => {
                let tab = self.active_tab_mut();
                tab.editing_location = true;
                let len = tab.location_input.chars().count();
                let id = Id::new(LOCATION_INPUT_ID);
                Task::batch([
                    operation::focus(id.clone()),
                    operation::select_range(id, 0, len),
                ])
            }

            Message::CancelEditingLocation => {
                let current = self.active_tab().current_dir().display().to_string();
                let tab = self.active_tab_mut();
                tab.editing_location = false;
                tab.location_input = current;
                Task::none()
            }

            Message::LocationInputChanged(value) => {
                self.active_tab_mut().location_input = value;
                Task::none()
            }

            Message::LocationAutocomplete => {
                let raw = self.active_tab().location_input.clone();
                let matches = complete_path_prefix(&raw);
                if let Some(first) = matches.first() {
                    let mut completed = first.display().to_string();
                    if !completed.ends_with('/') {
                        completed.push('/');
                    }
                    let count = matches.len();
                    self.active_tab_mut().location_input = completed;
                    if count > 1 {
                        self.status_notice = Some(format!("{count} matching folders"));
                    }
                }
                Task::none()
            }

            Message::LocationSubmitted => {
                let raw = self.active_tab().location_input.clone();
                self.active_tab_mut().editing_location = false;
                let loc = Location::parse(&raw);
                self.navigate_location(loc)
            }

            Message::FilterChanged(value) => {
                let view_mode = self.view_mode;
                let pane = self.active_pane;
                let tab_idx = self.panes[pane].active_tab;
                let tab = &mut self.panes[pane].tabs[tab_idx];
                tab.filter = value;
                tab.rebuild_visible_cache();
                self.apply_chooser_filter(pane, tab_idx);
                self.panes[pane].tabs[tab_idx].ensure_display_cached(&mut self.assets, view_mode);
                Task::none()
            }

            Message::ClearFilter => {
                let view_mode = self.view_mode;
                let pane = self.active_pane;
                let tab_idx = self.panes[pane].active_tab;
                let tab = &mut self.panes[pane].tabs[tab_idx];
                tab.filter.clear();
                tab.rebuild_visible_cache();
                self.apply_chooser_filter(pane, tab_idx);
                let tab = &mut self.panes[pane].tabs[tab_idx];
                tab.ensure_display_cached(&mut self.assets, view_mode);
                tab.selection.clear();
                self.vim.exit_visual();
                self.status_notice = None;
                Task::none()
            }

            Message::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.config.show_hidden = self.show_hidden;
                self.record_current_folder_pref();
                self.persist_config();
                self.reload_all_tabs()
            }

            Message::ToggleBackupFiles => {
                self.config.show_backup_files = !self.config.show_backup_files;
                self.persist_config();
                self.reload_all_tabs()
            }

            Message::ToggleGroupByKind => {
                self.config.group_by_kind = !self.config.group_by_kind;
                self.persist_config();
                self.resort_all_tabs();
                Task::none()
            }

            Message::ToggleColumn(col) => {
                match col {
                    "type" => self.config.show_type_column = !self.config.show_type_column,
                    "created" => self.config.show_created_column = !self.config.show_created_column,
                    "perms" => {
                        self.config.show_permissions_column = !self.config.show_permissions_column
                    }
                    "owner" => self.config.show_owner_column = !self.config.show_owner_column,
                    _ => {}
                }
                self.persist_config();
                Task::none()
            }

            Message::ToggleTheme => {
                self.dark_mode = !self.dark_mode;
                let next_id = if self.dark_mode {
                    "adwaita-dark"
                } else {
                    "adwaita-light"
                };
                self.active_theme = resolve_theme(&self.themes, next_id);
                self.config.theme = self.active_theme.id.clone();
                self.persist_config();
                Task::none()
            }

            Message::SetThemePack(id) => {
                self.active_theme = resolve_theme(&self.themes, &id);
                self.dark_mode = self.active_theme.is_dark;
                self.config.theme = self.active_theme.id.clone();
                self.config.follow_system_theme = false;
                self.persist_config();
                self.status_notice = Some(format!("Theme: {}", self.active_theme.name));
                Task::none()
            }

            Message::SetViewMode(mode) => {
                self.view_mode = mode;
                self.config.default_view_mode = mode;
                self.record_current_folder_pref();
                self.persist_config();
                self.panes[self.active_pane]
                    .active_mut()
                    .ensure_display_cached(&mut self.assets, mode);
                if mode == ViewMode::MillerColumns {
                    return self.reload_miller_for_active();
                }
                self.schedule_visible_thumbnails()
            }

            Message::SortBy(column) => {
                self.sort.toggle_column(column);
                self.config.set_sort_spec(self.sort);
                self.record_current_folder_pref();
                self.persist_config();
                self.resort_all_tabs();
                Task::none()
            }

            Message::ToggleBookmarkCurrent => {
                self.context_menu = None;
                let dir = self.active_tab().current_dir().to_path_buf();
                self.toggle_bookmark_dir(dir);
                Task::none()
            }

            Message::ToggleBookmarkPath(dir) => {
                self.context_menu = None;
                self.toggle_bookmark_dir(dir);
                Task::none()
            }

            Message::BookmarkRightClicked(dir) => {
                self.dropdown = None;
                self.cursor_pos = last_cursor_pos();
                self.context_menu = Some(ContextMenuState {
                    position: self.cursor_pos,
                    target: Some(dir),
                    target_is_dir: true,
                    target_mime: None,
                    is_bookmark: true,
                    tab_target: None,
                });
                Task::none()
            }

            Message::OpenRenameBookmarkModal(dir) => {
                self.context_menu = None;
                let current_name = self
                    .bookmarks
                    .iter()
                    .find(|b| b.path == dir)
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| {
                        dir.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| dir.display().to_string())
                    });
                let len = current_name.chars().count();
                self.modal = Some(ActiveModal::RenameBookmark {
                    path: dir,
                    name: current_name,
                });
                let id = Id::new(MODAL_INPUT_ID);
                Task::batch([
                    operation::focus(id.clone()),
                    operation::select_range(id, 0, len),
                ])
            }

            Message::RemoveBookmark(dir) => {
                self.context_menu = None;
                let removed_name = self
                    .bookmarks
                    .iter()
                    .find(|b| b.path == dir)
                    .map(|b| b.name.clone());
                self.bookmarks.retain(|b| b.path != dir);
                let snapshot = self.bookmarks.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = save_gtk_bookmarks(&snapshot);
                });
                if let Some(name) = removed_name {
                    self.status_notice = Some(format!("Deleted bookmark '{name}'"));
                }
                Task::none()
            }

            Message::ToggleDropdown(dd) => {
                self.context_menu = None;
                self.dropdown = if self.dropdown.as_ref() == Some(&dd) {
                    None
                } else {
                    Some(dd)
                };
                Task::none()
            }

            Message::DismissDropdown => {
                self.dropdown = None;
                Task::none()
            }

            Message::OpenSaveWorkspaceModal => {
                self.dropdown = None;
                self.modal = Some(ActiveModal::SaveWorkspace {
                    name: String::new(),
                });
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::LoadWorkspace(idx) => {
                self.dropdown = None;
                let Some(ws) = self.workspaces.get(idx).cloned() else {
                    return Task::none();
                };
                self.dual_pane = ws.dual_pane;
                self.split_orientation = ws.orientation;
                self.active_pane = ws.active_pane.min(1);
                for (p_idx, pane_session) in ws.panes.into_iter().take(2).enumerate() {
                    let mut restored = Vec::new();
                    for t in pane_session.tabs {
                        if t.path.is_dir() {
                            let id = self.next_tab_id;
                            self.next_tab_id += 1;
                            restored.push(Tab::new(id, t.path, t.pinned));
                        }
                    }
                    if !restored.is_empty() {
                        let act = pane_session.active_tab.min(restored.len() - 1);
                        self.panes[p_idx] = Pane {
                            tabs: restored,
                            active_tab: act,
                        };
                    }
                }
                self.status_notice = Some(format!("Loaded workspace '{}'", ws.name));
                self.persist_session();
                self.sync_watched_dirs();
                self.reload_all_tabs()
            }

            Message::DeleteWorkspace(idx) => {
                if idx < self.workspaces.len() {
                    let removed = self.workspaces.remove(idx);
                    self.status_notice = Some(format!("Deleted workspace '{}'", removed.name));
                    self.persist_session();
                }
                Task::none()
            }

            Message::MillerEntryClicked(pane_idx, path, is_dir) => {
                self.active_pane = pane_idx.min(1);
                self.context_menu = None;
                self.dropdown = None;
                let now = Instant::now();
                let is_double = !is_dir
                    && self.modifiers.is_empty()
                    && self.last_click.as_ref().is_some_and(|(prev, ts)| {
                        *prev == path && now.duration_since(*ts) <= DOUBLE_CLICK_WINDOW
                    });
                if is_double {
                    self.last_click = None;
                    self.pending_drag = None;
                    return self.activate_path(path);
                }

                self.active_tab_mut().selection.click(path.clone());
                self.last_click = (!is_dir).then(|| (path.clone(), now));
                self.pending_drag = Some(PendingDrag {
                    origin: last_cursor_pos(),
                    paths: vec![path.clone()],
                    clicked_path: path.clone(),
                    collapse_to_single_on_release: false,
                    activate_on_release: !is_dir && self.config.single_click_activate,
                    miller_navigate_dir: is_dir.then_some(path),
                });
                if !is_dir && self.config.preview_pane_visible {
                    return self.request_preview_for_selected();
                }
                Task::none()
            }

            Message::MillerChainLoaded {
                pane_idx,
                tab_id,
                columns,
            } => {
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    tab.miller_columns = columns;
                }
                Task::none()
            }

            Message::EntryClicked(pane_idx, path) => {
                self.active_pane = pane_idx.min(1);
                self.context_menu = None;
                self.dropdown = None;
                if self.inline_rename.as_ref().is_some_and(|r| r.path != path) {
                    self.inline_rename = None;
                }

                let ordered = self.active_tab().visible_paths();
                let mods = self.modifiers;
                let now = Instant::now();
                let is_double = !mods.control()
                    && !mods.shift()
                    && self.last_click.as_ref().is_some_and(|(prev, ts)| {
                        *prev == path && now.duration_since(*ts) <= DOUBLE_CLICK_WINDOW
                    });

                let mut collapse_to_single_on_release = false;
                let mut activate_on_release = false;

                if is_double {
                    self.last_click = None;
                    self.pending_drag = None;
                    self.dragging_paths = None;
                    return self.activate_path(path);
                } else if mods.shift() {
                    self.active_tab_mut().selection.shift_click(
                        path.clone(),
                        &ordered,
                        mods.control(),
                    );
                    self.last_click = None;
                } else if mods.control() {
                    self.active_tab_mut().selection.ctrl_click(path.clone());
                    self.last_click = None;
                } else {
                    let keep_multi = self.active_tab().selection.is_selected(&path)
                        && self.active_tab().selection.len() > 1;
                    if keep_multi {
                        collapse_to_single_on_release = true;
                    } else {
                        self.active_tab_mut().selection.click(path.clone());
                        // In SaveFile chooser mode, single-clicking a file fills the filename box.
                        if let Some(c) = &mut self.chooser
                            && c.request.mode == ChooserMode::SaveFile
                            && !path.is_dir()
                            && let Some(name) = path.file_name()
                        {
                            c.filename_input = name.to_string_lossy().into_owned();
                            c.confirm_overwrite = None;
                        }
                    }
                    activate_on_release = self.config.single_click_activate;
                    self.last_click = Some((path.clone(), now));
                }

                let targets = self.active_tab().selection.effective_targets(&ordered);
                if !targets.is_empty() && self.active_tab().selection.is_selected(&path) {
                    self.pending_drag = Some(PendingDrag {
                        origin: last_cursor_pos(),
                        paths: targets,
                        clicked_path: path,
                        collapse_to_single_on_release,
                        activate_on_release,
                        miller_navigate_dir: None,
                    });
                } else {
                    self.pending_drag = None;
                }

                self.status_notice = None;
                if self.config.preview_pane_visible {
                    return self.request_preview_for_selected();
                }
                Task::none()
            }

            Message::EntryMiddleClicked(pane_idx, path) => {
                self.active_pane = pane_idx.min(1);
                self.context_menu = None;
                self.pending_drag = None;
                let is_dir = self
                    .active_tab()
                    .entries
                    .iter()
                    .find(|e| e.path == path)
                    .map(|e| e.is_directory())
                    .unwrap_or_else(|| path.is_dir());
                if is_dir {
                    self.open_tab_in_pane(pane_idx, path)
                } else {
                    Task::none()
                }
            }

            Message::EntryRightClicked(pane_idx, path) => {
                self.active_pane = pane_idx.min(1);
                self.dropdown = None;
                self.pending_drag = None;
                let entry_ref = self.active_tab().entries.iter().find(|e| e.path == path);
                let is_dir = entry_ref
                    .map(|e| e.is_directory())
                    .unwrap_or_else(|| path.is_dir());
                let target_mime = entry_ref.map(|e| self.assets.guess_mime(e));
                self.active_tab_mut()
                    .selection
                    .ensure_context_target(path.clone());
                self.cursor_pos = last_cursor_pos();
                self.context_menu = Some(ContextMenuState {
                    position: self.cursor_pos,
                    target: Some(path),
                    target_is_dir: is_dir,
                    target_mime,
                    is_bookmark: false,
                    tab_target: None,
                });
                Task::none()
            }

            Message::EmptyAreaRightClicked(pane_idx) => {
                self.active_pane = pane_idx.min(1);
                self.dropdown = None;
                self.cursor_pos = last_cursor_pos();
                self.context_menu = Some(ContextMenuState {
                    position: self.cursor_pos,
                    target: None,
                    target_is_dir: false,
                    target_mime: None,
                    is_bookmark: false,
                    tab_target: None,
                });
                Task::none()
            }

            Message::DismissContextMenu => {
                self.context_menu = None;
                Task::none()
            }

            Message::OpenSelected => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                if let Some(path) = self.active_tab().selection.primary(&ordered) {
                    self.activate_path(path)
                } else {
                    Task::none()
                }
            }

            Message::OpenWithDesktopApp(app) => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    return Task::none();
                }
                let name = app.name.clone();
                let mime_for_recent = self
                    .active_tab()
                    .entries
                    .iter()
                    .find(|e| e.path == targets[0])
                    .map(|e| self.assets.guess_mime(e))
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                let first_recent = targets[0].clone();
                tokio::task::spawn_blocking(move || {
                    if first_recent.is_file() {
                        record_recent_file(&first_recent, &mime_for_recent);
                    }
                });
                self.status_notice = Some(format!("Opening with {name}..."));
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || launch_desktop_app(&app, &targets))
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::OpenFileResult,
                )
            }

            Message::OpenPathInNewTab(path) => {
                self.context_menu = None;
                self.open_tab_in_pane(self.active_pane, path)
            }

            Message::NewTab(pane_idx) => {
                let p = pane_idx.min(1);
                self.active_pane = p;
                let current = self.panes[p].active().current_dir().to_path_buf();
                self.open_tab_in_pane(p, current)
            }

            Message::ReopenClosedTab => {
                let Some(path) = self.closed_tabs.pop() else {
                    self.status_notice = Some("No closed tabs to reopen".to_string());
                    return Task::none();
                };
                self.open_tab_in_pane(self.active_pane, path)
            }

            Message::SelectTab(pane_idx, index) => {
                let p = pane_idx.min(1);
                self.active_pane = p;
                self.context_menu = None;
                self.inline_rename = None;
                if index < self.panes[p].tabs.len() {
                    self.panes[p].active_tab = index;
                    self.status_notice = None;
                    let dir = self.active_tab().current_dir().to_path_buf();
                    self.apply_folder_preference(&dir);
                    self.persist_session();
                    self.sync_watched_dirs();
                }
                Task::none()
            }

            Message::TogglePinTab(pane_idx, index) => {
                let p = pane_idx.min(1);
                if index < self.panes[p].tabs.len() {
                    let next = !self.panes[p].tabs[index].pinned;
                    self.panes[p].tabs[index].pinned = next;
                    self.persist_session();
                }
                Task::none()
            }

            Message::NextTab => {
                let p = self.active_pane;
                let len = self.panes[p].tabs.len();
                if len > 1 {
                    self.panes[p].active_tab = (self.panes[p].active_tab + 1) % len;
                    self.persist_session();
                }
                Task::none()
            }

            Message::PrevTab => {
                let p = self.active_pane;
                let len = self.panes[p].tabs.len();
                if len > 1 {
                    self.panes[p].active_tab = (self.panes[p].active_tab + len - 1) % len;
                    self.persist_session();
                }
                Task::none()
            }

            Message::TabRightClicked(pane_idx, tab_idx) => {
                let p = pane_idx.min(1);
                if tab_idx < self.panes[p].tabs.len() {
                    self.active_pane = p;
                    self.dropdown = None;
                    self.cursor_pos = last_cursor_pos();
                    self.context_menu = Some(ContextMenuState {
                        position: self.cursor_pos,
                        target: None,
                        target_is_dir: false,
                        target_mime: None,
                        is_bookmark: false,
                        tab_target: Some((p, tab_idx)),
                    });
                }
                Task::none()
            }

            Message::DuplicateTab(pane_idx, tab_idx) => {
                self.context_menu = None;
                let p = pane_idx.min(1);
                if let Some(tab) = self.panes[p].tabs.get(tab_idx) {
                    let loc = tab.location.clone();
                    return self.open_location_tab_in_pane(p, loc);
                }
                Task::none()
            }

            Message::CloseOtherTabs(pane_idx, keep_idx) => {
                self.context_menu = None;
                let p = pane_idx.min(1);
                if keep_idx >= self.panes[p].tabs.len() {
                    return Task::none();
                }
                let keep_id = self.panes[p].tabs[keep_idx].id;
                let mut i = 0;
                while i < self.panes[p].tabs.len() {
                    let tab = &self.panes[p].tabs[i];
                    if tab.id != keep_id && !tab.pinned {
                        let removed = self.panes[p].tabs.remove(i);
                        if let Some(st) = &removed.search_tab {
                            st.cancel.store(true, Ordering::Relaxed);
                        }
                        self.closed_tabs.push(removed.current_dir().to_path_buf());
                    } else {
                        i += 1;
                    }
                }
                if let Some(pos) = self.panes[p].tabs.iter().position(|t| t.id == keep_id) {
                    self.panes[p].active_tab = pos;
                } else {
                    self.panes[p].active_tab = 0;
                }
                self.persist_session();
                self.sync_watched_dirs();
                Task::none()
            }

            Message::CloseTabsToRight(pane_idx, idx) => {
                self.context_menu = None;
                let p = pane_idx.min(1);
                if idx + 1 >= self.panes[p].tabs.len() {
                    return Task::none();
                }
                let mut i = idx + 1;
                while i < self.panes[p].tabs.len() {
                    if !self.panes[p].tabs[i].pinned {
                        let removed = self.panes[p].tabs.remove(i);
                        if let Some(st) = &removed.search_tab {
                            st.cancel.store(true, Ordering::Relaxed);
                        }
                        self.closed_tabs.push(removed.current_dir().to_path_buf());
                    } else {
                        i += 1;
                    }
                }
                if self.panes[p].active_tab >= self.panes[p].tabs.len() {
                    self.panes[p].active_tab = self.panes[p].tabs.len().saturating_sub(1);
                }
                self.persist_session();
                self.sync_watched_dirs();
                Task::none()
            }

            Message::MoveTabToOtherPane(pane_idx, tab_idx) => {
                self.context_menu = None;
                let src = pane_idx.min(1);
                let dst = 1 - src;
                if tab_idx >= self.panes[src].tabs.len() {
                    return Task::none();
                }
                let loc = self.panes[src].tabs[tab_idx].location.clone();
                if !self.dual_pane {
                    self.dual_pane = true;
                }
                let task = self.open_location_tab_in_pane(dst, loc);
                if self.panes[src].tabs.len() > 1 && !self.panes[src].tabs[tab_idx].pinned {
                    self.panes[src].tabs.remove(tab_idx);
                    if self.panes[src].active_tab >= self.panes[src].tabs.len() {
                        self.panes[src].active_tab = self.panes[src].tabs.len() - 1;
                    }
                }
                self.active_pane = dst;
                self.persist_session();
                self.sync_watched_dirs();
                task
            }

            Message::CloseTab(pane_idx, index) => {
                let p = pane_idx.min(1);
                self.context_menu = None;
                if self.panes[p].tabs.len() <= 1 || index >= self.panes[p].tabs.len() {
                    return Task::none();
                }
                if self.panes[p].tabs[index].pinned {
                    self.status_notice = Some("Unpin tab before closing".to_string());
                    return Task::none();
                }
                let removed = self.panes[p].tabs.remove(index);
                if let Some(st) = &removed.search_tab {
                    st.cancel.store(true, Ordering::Relaxed);
                }
                self.closed_tabs.push(removed.current_dir().to_path_buf());
                if self.closed_tabs.len() > 25 {
                    self.closed_tabs.remove(0);
                }
                if self.panes[p].active_tab >= self.panes[p].tabs.len() {
                    self.panes[p].active_tab = self.panes[p].tabs.len() - 1;
                }
                self.persist_session();
                self.sync_watched_dirs();
                Task::none()
            }

            Message::SelectAll => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut().selection.select_all(&ordered);
                Task::none()
            }

            Message::DeselectAll => {
                self.context_menu = None;
                self.active_tab_mut().selection.clear_all();
                Task::none()
            }

            Message::ZoomIn => {
                let next = (self.config.zoom_level + 1).min(MAX_ZOOM_LEVEL);
                if next != self.config.zoom_level {
                    self.config.zoom_level = next;
                    self.persist_config();
                    self.status_notice = Some(format!("Zoom: {}%", zoom_percent(next)));
                    return self.schedule_visible_thumbnails();
                }
                Task::none()
            }

            Message::ZoomOut => {
                let next = (self.config.zoom_level - 1).max(MIN_ZOOM_LEVEL);
                if next != self.config.zoom_level {
                    self.config.zoom_level = next;
                    self.persist_config();
                    self.status_notice = Some(format!("Zoom: {}%", zoom_percent(next)));
                }
                Task::none()
            }

            Message::ZoomReset => {
                if self.config.zoom_level != 0 {
                    self.config.zoom_level = 0;
                    self.persist_config();
                    self.status_notice = Some("Zoom: 100%".to_string());
                }
                Task::none()
            }

            Message::OpenPreferencesModal => {
                self.context_menu = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::Preferences(PreferencesModalState::from_app(
                    self,
                )));
                Task::none()
            }

            Message::OpenShortcutsModal => {
                self.context_menu = None;
                self.dropdown = None;
                self.modal = Some(ActiveModal::Shortcuts);
                Task::none()
            }

            Message::PrefSelectTab(tab) => {
                if let Some(ActiveModal::Preferences(st)) = &mut self.modal {
                    st.active_tab = tab;
                }
                Task::none()
            }

            Message::PrefToggle(key, val) => {
                let mut resort = false;
                let mut reload = false;
                match key {
                    "single_click" => self.config.single_click_activate = val,
                    "confirm_delete" => self.config.confirm_permanent_delete = val,
                    "restore_session" => self.config.restore_session = val,
                    "switch_to_new_tab" => self.config.switch_to_new_tab = val,
                    "select_after_op" => self.config.select_after_operation = val,
                    "dim_hidden" => self.config.dim_hidden_files = val,
                    "show_backup" => {
                        self.config.show_backup_files = val;
                        reload = true;
                    }
                    "git_badges" => {
                        self.config.show_git_badges = val;
                        reload = true;
                    }
                    "thumbs_enabled" => {
                        self.config.thumbnails_enabled = val;
                        self.persist_config();
                        if val {
                            return self.schedule_visible_thumbnails();
                        }
                        return Task::none();
                    }
                    "thumbs_local" => self.config.thumbnails_local_only = val,
                    "dirs_first" => {
                        self.config.dirs_first = val;
                        self.sort.dirs_first = val;
                        resort = true;
                    }
                    "natural_sort" => {
                        self.config.natural_sort = val;
                        self.sort.natural = val;
                        resort = true;
                    }
                    "hidden_last" => {
                        self.config.hidden_last = val;
                        self.sort.hidden_last = val;
                        resort = true;
                    }
                    "group_by_kind" => {
                        self.config.group_by_kind = val;
                        resort = true;
                    }
                    "follow_system_theme" => {
                        self.config.follow_system_theme = val;
                    }
                    _ => {}
                }
                self.persist_config();
                if resort {
                    for pane in &mut self.panes {
                        for tab in &mut pane.tabs {
                            sort_entries(&mut tab.entries, self.sort);
                            if self.config.group_by_kind {
                                tab.entries.sort_by_key(entry_group_rank);
                            }
                            tab.reset_display_cache();
                            tab.ensure_display_cached(&mut self.assets, self.view_mode);
                        }
                    }
                }
                if reload {
                    return self.reload_all_tabs();
                }
                Task::none()
            }

            Message::PrefDefaultViewMode(mode) => {
                self.config.default_view_mode = mode;
                self.view_mode = mode;
                self.persist_config();
                self.schedule_visible_thumbnails()
            }

            Message::PrefTerminalChanged(val) => {
                if let Some(ActiveModal::Preferences(st)) = &mut self.modal {
                    st.terminal_input = val.clone();
                }
                let trimmed = val.trim().to_string();
                self.config.terminal = (!trimmed.is_empty()).then_some(trimmed);
                self.persist_config();
                Task::none()
            }

            Message::PrefThumbMaxMbChanged(val) => {
                if let Some(ActiveModal::Preferences(st)) = &mut self.modal {
                    st.thumb_max_mb_input = val.clone();
                }
                if let Ok(mb) = val.trim().parse::<u64>()
                    && (1..=2048).contains(&mb)
                {
                    self.config.thumbnail_max_size_mb = mb;
                    self.persist_config();
                }
                Task::none()
            }

            Message::PrefResetDefaults => {
                self.config = AppConfig::default();
                self.sort = self.config.sort_spec();
                self.view_mode = self.config.default_view_mode;
                self.show_hidden = self.config.show_hidden;
                self.active_theme = resolve_theme(&self.themes, &self.config.theme);
                self.dark_mode = self.active_theme.is_dark;
                self.persist_config();
                if let Some(ActiveModal::Preferences(st)) = &mut self.modal {
                    st.terminal_input.clear();
                    st.thumb_max_mb_input = self.config.thumbnail_max_size_mb.to_string();
                }
                self.status_notice = Some("Preferences reset to defaults".to_string());
                self.reload_all_tabs()
            }

            Message::InvertSelection => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut().selection.invert(&ordered);
                Task::none()
            }

            Message::CopySelected => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    return Task::none();
                }
                let payload = ClipboardPayload {
                    op: ClipboardOp::Copy,
                    paths: targets.clone(),
                };
                self.clipboard = Some(payload.clone());
                self.status_notice = Some(format!("Copied {} item(s)", targets.len()));
                tokio::task::spawn_blocking(move || write_files_to_system_clipboard(&payload));
                Task::none()
            }

            Message::CutSelected => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    return Task::none();
                }
                let payload = ClipboardPayload {
                    op: ClipboardOp::Cut,
                    paths: targets.clone(),
                };
                self.clipboard = Some(payload.clone());
                self.status_notice = Some(format!("Cut {} item(s)", targets.len()));
                tokio::task::spawn_blocking(move || write_files_to_system_clipboard(&payload));
                Task::none()
            }

            Message::Paste => {
                self.context_menu = None;
                let payload = self
                    .clipboard
                    .clone()
                    .or_else(read_files_from_system_clipboard);
                let Some(payload) = payload else {
                    self.status_notice = Some("Clipboard is empty".to_string());
                    return Task::none();
                };
                if payload.paths.is_empty() {
                    return Task::none();
                }
                let dest_dir = self.active_tab().current_dir().to_path_buf();
                let spec = match payload.op {
                    ClipboardOp::Copy => JobSpec::Copy {
                        sources: payload.paths,
                        dest_dir,
                    },
                    ClipboardOp::Cut => {
                        self.clipboard = None;
                        JobSpec::Move {
                            sources: payload.paths,
                            dest_dir,
                        }
                    }
                };
                self.enqueue_job(spec);
                Task::none()
            }

            Message::CopySelectedPaths => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                let text_to_copy = if targets.is_empty() {
                    self.active_tab().current_dir().display().to_string()
                } else {
                    targets
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let count = targets.len().max(1);
                match copy_text_to_system_clipboard(&text_to_copy) {
                    Ok(()) => {
                        self.status_notice = Some(format!("Copied {count} path(s) to clipboard"));
                    }
                    Err(e) => {
                        self.status_notice = Some(format!("Clipboard error: {e}"));
                    }
                }
                Task::none()
            }

            Message::TrashSelected => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    return Task::none();
                }
                self.enqueue_job(JobSpec::Trash { targets });
                Task::none()
            }

            Message::RequestPermanentDelete => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let targets = self.active_tab().selection.effective_targets(&ordered);
                if targets.is_empty() {
                    return Task::none();
                }
                if self.config.confirm_permanent_delete {
                    self.modal = Some(ActiveModal::ConfirmPermanentDelete { targets });
                } else {
                    self.enqueue_job(JobSpec::PermanentDelete { targets });
                }
                Task::none()
            }

            Message::StartInlineRename => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let Some(path) = self.active_tab().selection.primary(&ordered) else {
                    return Task::none();
                };
                let entry = self.active_tab().entries.iter().find(|e| e.path == path);
                let (name, is_dir) = match entry {
                    Some(e) => (e.name.clone(), e.is_directory()),
                    None => (
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        path.is_dir(),
                    ),
                };
                let (start, end) = filename_stem_range(&name, is_dir);
                self.inline_rename = Some(InlineRenameState { path, value: name });
                let id = Id::new(INLINE_RENAME_INPUT_ID);
                Task::batch([
                    operation::focus(id.clone()),
                    operation::select_range(id, start, end),
                ])
            }

            Message::InlineRenameChanged(val) => {
                if let Some(rename) = &mut self.inline_rename {
                    rename.value = val;
                }
                Task::none()
            }

            Message::CommitInlineRename => {
                let Some(rename) = self.inline_rename.take() else {
                    return Task::none();
                };
                let trimmed = rename.value.trim().to_string();
                let old_name = rename
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if trimmed.is_empty() || trimmed == old_name {
                    return Task::none();
                }
                self.enqueue_job(JobSpec::Rename {
                    from: rename.path,
                    new_name: trimmed,
                });
                Task::none()
            }

            Message::CancelInlineRename => {
                self.inline_rename = None;
                Task::none()
            }

            Message::OpenCreateDirModal => {
                self.context_menu = None;
                self.modal = Some(ActiveModal::CreateDir {
                    name: String::new(),
                });
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::OpenCreateFileModal(template) => {
                self.context_menu = None;
                let suggested = template
                    .as_ref()
                    .and_then(|t| t.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (start, end) = filename_stem_range(&suggested, false);
                self.modal = Some(ActiveModal::CreateFile {
                    name: suggested,
                    template,
                });
                let id = Id::new(MODAL_INPUT_ID);
                Task::batch([
                    operation::focus(id.clone()),
                    operation::select_range(id, start, end),
                ])
            }

            Message::OpenCreateSymlinkModal => {
                self.context_menu = None;
                let ordered = self.active_tab().visible_paths();
                let Some(target) = self.active_tab().selection.primary(&ordered) else {
                    return Task::none();
                };
                let base = target
                    .file_name()
                    .map(|n| format!("Link to {}", n.to_string_lossy()))
                    .unwrap_or_else(|| "symlink".to_string());
                self.modal = Some(ActiveModal::CreateSymlink {
                    target,
                    link_name: base,
                });
                operation::focus(Id::new(MODAL_INPUT_ID))
            }

            Message::OpenSelectPatternModal => {
                self.context_menu = None;
                self.modal = Some(ActiveModal::SelectByPattern {
                    pattern: "*".to_string(),
                });
                let id = Id::new(MODAL_INPUT_ID);
                Task::batch([
                    operation::focus(id.clone()),
                    operation::select_range(id, 0, 1),
                ])
            }

            Message::ModalInputChanged(val) => {
                match &mut self.modal {
                    Some(ActiveModal::CreateDir { name })
                    | Some(ActiveModal::CreateFile { name, .. })
                    | Some(ActiveModal::SaveWorkspace { name })
                    | Some(ActiveModal::RenameBookmark { name, .. }) => *name = val,
                    Some(ActiveModal::CreateSymlink { link_name, .. }) => *link_name = val,
                    Some(ActiveModal::SelectByPattern { pattern }) => *pattern = val,
                    Some(ActiveModal::Palette {
                        query, selected, ..
                    }) => {
                        *query = val;
                        *selected = 0;
                    }
                    _ => {}
                }
                Task::none()
            }

            Message::ModalConfirm => {
                let Some(modal) = self.modal.take() else {
                    return Task::none();
                };
                match modal {
                    ActiveModal::CreateDir { name } => {
                        let trimmed = name.trim().to_string();
                        if !trimmed.is_empty() {
                            self.enqueue_job(JobSpec::CreateDir {
                                parent: self.active_tab().current_dir().to_path_buf(),
                                name: trimmed,
                            });
                        }
                    }
                    ActiveModal::CreateFile { name, template } => {
                        let trimmed = name.trim().to_string();
                        if !trimmed.is_empty() {
                            self.enqueue_job(JobSpec::CreateFile {
                                parent: self.active_tab().current_dir().to_path_buf(),
                                name: trimmed,
                                template,
                            });
                        }
                    }
                    ActiveModal::CreateSymlink { target, link_name } => {
                        let trimmed = link_name.trim().to_string();
                        if !trimmed.is_empty() {
                            let link_path = self.active_tab().current_dir().join(&trimmed);
                            self.enqueue_job(JobSpec::CreateSymlink { target, link_path });
                        }
                    }
                    ActiveModal::ConfirmPermanentDelete { targets } => {
                        self.enqueue_job(JobSpec::PermanentDelete { targets });
                    }
                    ActiveModal::SelectByPattern { pattern } => {
                        let ordered = self.active_tab().visible_paths();
                        let count = self
                            .active_tab_mut()
                            .selection
                            .select_by_pattern(&pattern, &ordered);
                        self.status_notice =
                            Some(format!("Selected {count} item(s) matching '{pattern}'"));
                    }
                    ActiveModal::SaveWorkspace { name } => {
                        let trimmed = name.trim().to_string();
                        if !trimmed.is_empty() {
                            let layout = WorkspaceLayout {
                                name: trimmed.clone(),
                                dual_pane: self.dual_pane,
                                orientation: self.split_orientation,
                                panes: self
                                    .panes
                                    .iter()
                                    .map(|p| PaneSession {
                                        tabs: p
                                            .tabs
                                            .iter()
                                            .map(|t| TabSession {
                                                path: t.current_dir().to_path_buf(),
                                                pinned: t.pinned,
                                            })
                                            .collect(),
                                        active_tab: p.active_tab,
                                    })
                                    .collect(),
                                active_pane: self.active_pane,
                            };
                            self.workspaces.retain(|w| w.name != trimmed);
                            self.workspaces.push(layout);
                            self.persist_session();
                            self.status_notice = Some(format!("Saved workspace '{trimmed}'"));
                        }
                    }
                    ActiveModal::RenameBookmark { path, name } => {
                        if rename_bookmark(&mut self.bookmarks, &path, &name) {
                            let snapshot = self.bookmarks.clone();
                            tokio::task::spawn_blocking(move || {
                                let _ = save_gtk_bookmarks(&snapshot);
                            });
                            let final_name = self
                                .bookmarks
                                .iter()
                                .find(|b| b.path == path)
                                .map(|b| b.name.clone())
                                .unwrap_or(name);
                            self.status_notice =
                                Some(format!("Renamed bookmark to '{final_name}'"));
                        }
                    }
                    ActiveModal::Palette {
                        mode,
                        query,
                        selected,
                    } => {
                        let entries = build_palette_entries(self, mode, &query);
                        if let Some(item) =
                            entries.get(selected.min(entries.len().saturating_sub(1)))
                        {
                            return self.update(item.action.clone());
                        }
                    }
                    ActiveModal::FindFiles(form) => {
                        return self.start_find_files_tab(form);
                    }
                    ActiveModal::ConnectServer(st) => {
                        if let Some(uri) = st.build_uri() {
                            return self.connect_to_server_uri(uri);
                        }
                        self.modal = Some(ActiveModal::ConnectServer(ConnectServerState {
                            error: Some("Enter a server hostname or URI".to_string()),
                            ..st
                        }));
                    }
                    ActiveModal::Compress(st) => {
                        self.modal = Some(ActiveModal::Compress(st));
                        return self.update(Message::CompressSubmit);
                    }
                    ActiveModal::ExtractTo(st) => {
                        self.modal = Some(ActiveModal::ExtractTo(st));
                        return self.update(Message::ExtractToSubmit);
                    }
                    ActiveModal::ArchivePassword(st) => {
                        self.modal = Some(ActiveModal::ArchivePassword(st));
                        return self.update(Message::ArchivePasswordSubmit);
                    }
                    ActiveModal::CreateLauncher(st) => {
                        self.modal = Some(ActiveModal::CreateLauncher(st));
                        return self.update(Message::CreateLauncherSubmit);
                    }
                    ActiveModal::QuickLook { .. }
                    | ActiveModal::BulkRename(_)
                    | ActiveModal::Properties(_)
                    | ActiveModal::DiskAnalyzer(_)
                    | ActiveModal::Duplicates(_)
                    | ActiveModal::Preferences(_)
                    | ActiveModal::Shortcuts
                    | ActiveModal::OpenWith(_) => {}
                    ActiveModal::Conflict(c) => {
                        self.modal = Some(ActiveModal::Conflict(c));
                    }
                }
                Task::none()
            }

            Message::DismissModal => {
                match self.modal.take() {
                    Some(ActiveModal::Conflict(c)) => {
                        send_conflict_resolution(&c, ConflictAction::Cancel);
                        self.advance_conflict_queue();
                    }
                    Some(ActiveModal::Properties(p)) => {
                        p.stats_cancel.store(true, Ordering::Relaxed);
                    }
                    Some(ActiveModal::DiskAnalyzer(d)) => {
                        d.cancel.store(true, Ordering::Relaxed);
                    }
                    Some(ActiveModal::Duplicates(d)) => {
                        d.cancel.store(true, Ordering::Relaxed);
                    }
                    _ => {}
                }
                Task::none()
            }

            Message::ConflictApplyAllToggled(checked) => {
                if let Some(ActiveModal::Conflict(c)) = &mut self.modal {
                    c.apply_to_all = checked;
                }
                Task::none()
            }

            Message::ResolveConflict(action) => {
                if let Some(ActiveModal::Conflict(c)) = self.modal.take() {
                    let job_id = c.job_id;
                    send_conflict_resolution(&c, action);
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.state = if action == ConflictAction::Cancel {
                            TrackedJobState::Cancelled
                        } else {
                            TrackedJobState::Running
                        };
                    }
                    self.advance_conflict_queue();
                }
                Task::none()
            }

            Message::TogglePauseJob(job_id) => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                    let next = !job.control.is_paused();
                    job.control.set_paused(next);
                    job.state = if next {
                        TrackedJobState::Paused
                    } else {
                        TrackedJobState::Running
                    };
                }
                Task::none()
            }

            Message::CancelJob(job_id) => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                    job.control.cancel();
                    job.state = TrackedJobState::Cancelled;
                }
                Task::none()
            }

            Message::DismissJob(job_id) => {
                self.jobs.retain(|j| j.id != job_id);
                if self.jobs.is_empty() {
                    self.jobs_drawer_open = false;
                }
                Task::none()
            }

            Message::ToggleJobsDrawer => {
                self.jobs_drawer_open = !self.jobs_drawer_open;
                Task::none()
            }

            Message::Undo => {
                self.context_menu = None;
                let Some(action) = self.undo_journal.pop_undo() else {
                    self.status_notice = Some("Nothing to undo".to_string());
                    return Task::none();
                };
                self.status_notice = Some(format!("Undoing: {}...", action.description()));
                Task::perform(
                    async move {
                        execute_undo(action)
                            .await
                            .map(|a| (a, true))
                            .map_err(|e| e.to_string())
                    },
                    Message::UndoFinished,
                )
            }

            Message::Redo => {
                self.context_menu = None;
                let Some(action) = self.undo_journal.pop_redo() else {
                    self.status_notice = Some("Nothing to redo".to_string());
                    return Task::none();
                };
                self.status_notice = Some(format!("Redoing: {}...", action.description()));
                Task::perform(
                    async move {
                        execute_redo(action)
                            .await
                            .map(|a| (a, false))
                            .map_err(|e| e.to_string())
                    },
                    Message::UndoFinished,
                )
            }

            Message::UndoFinished(result) => match result {
                Ok((action, was_undo)) => {
                    let desc = action.description();
                    if was_undo {
                        self.undo_journal.push_redo(action);
                        self.status_notice = Some(format!("Undid: {desc}"));
                    } else {
                        self.undo_journal.push_undo_without_clearing_redo(action);
                        self.status_notice = Some(format!("Redid: {desc}"));
                    }
                    self.reload_all_tabs()
                }
                Err(err) => {
                    self.status_notice = Some(format!("Undo/Redo failed: {err}"));
                    Task::none()
                }
            },

            Message::OpenTerminal => {
                self.context_menu = None;
                self.dropdown = None;
                let dir = self.active_tab().current_dir().to_path_buf();
                let override_cmd = self.config.terminal.clone();
                match open_terminal_in(&dir, override_cmd.as_deref()) {
                    Ok(bin) => {
                        self.status_notice = Some(format!("Opened terminal ({bin})"));
                    }
                    Err(e) => {
                        self.status_notice = Some(e.to_string());
                    }
                }
                Task::none()
            }

            Message::OpenAdminTerminal => {
                self.context_menu = None;
                self.dropdown = None;
                let dir = self.active_tab().current_dir().to_path_buf();
                let override_cmd = self.config.terminal.clone();
                match open_admin_terminal_in(&dir, override_cmd.as_deref()) {
                    Ok(bin) => {
                        self.status_notice = Some(format!("Opened admin terminal ({bin})"));
                    }
                    Err(e) => {
                        self.status_notice = Some(e.to_string());
                    }
                }
                Task::none()
            }

            Message::DesktopAppsLoaded(apps) => {
                self.desktop_apps = apps;
                Task::none()
            }

            Message::ThumbnailLoaded { path, bytes } => {
                match bytes {
                    Ok(png) => self.assets.insert_thumbnail(path, png),
                    Err(_) => self.assets.mark_thumbnail_failed(path),
                }
                if self.assets.thumbnails_in_flight.len() <= 4 {
                    return self.schedule_visible_thumbnails();
                }
                Task::none()
            }

            Message::WatchStreamEvent(ev) => match ev {
                UiWatchEvent::Ready(tx) => {
                    self.watch_sync_tx = Some(tx);
                    self.sync_watched_dirs();
                    Task::none()
                }
                UiWatchEvent::Changed(changed_dir) => {
                    self.prefetcher.invalidate(&changed_dir);
                    // Traverse up if an open local directory was removed/moved away; otherwise
                    // silently reload open tabs viewing `changed_dir`.
                    let mut tasks = Vec::new();
                    let mut recovered_any = false;
                    for p in 0..2 {
                        let tab_count = self.panes[p].tabs.len();
                        for t in 0..tab_count {
                            let local_dir = self.panes[p].tabs[t]
                                .location
                                .as_local()
                                .map(Path::to_path_buf);
                            if let Some(dir) = local_dir {
                                if !dir.is_dir() {
                                    if let Some(task) = self.recover_missing_tab_dir(p, t) {
                                        tasks.push(task);
                                        recovered_any = true;
                                    }
                                } else if dir == changed_dir {
                                    tasks.push(self.reload_tab(p, t, true));
                                }
                            }
                        }
                    }
                    if recovered_any {
                        self.persist_session();
                        self.sync_watched_dirs();
                    }
                    Task::batch(tasks)
                }
            },

            Message::JobStreamEvent(ev) => match ev {
                UiJobEvent::ChannelReady(tx) => {
                    self.job_tx = Some(tx);
                    let queued = std::mem::take(&mut self.pending_jobs);
                    for spec in queued {
                        self.enqueue_job(spec);
                    }
                    Task::none()
                }
                UiJobEvent::Progress { job_id, progress } => {
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.progress = progress;
                    }
                    Task::none()
                }
                UiJobEvent::Conflict {
                    job_id,
                    info,
                    responder,
                } => {
                    if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.state = TrackedJobState::WaitingConflict;
                    }
                    let conflict = PendingConflict {
                        job_id,
                        info,
                        responder,
                        apply_to_all: false,
                    };
                    if matches!(self.modal, Some(ActiveModal::Conflict(_))) {
                        self.conflict_queue.push_back(conflict);
                    } else {
                        self.modal = Some(ActiveModal::Conflict(conflict));
                    }
                    Task::none()
                }
                UiJobEvent::Finished { job_id, result } => {
                    match result {
                        Ok(outcome) => {
                            if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                                job.progress.items_done = job.progress.items_total.max(1);
                                job.progress.bytes_done = job.progress.bytes_total;
                                job.state = TrackedJobState::Completed(outcome.summary.clone());
                            }
                            self.status_notice = Some(outcome.summary);
                            if self.config.select_after_operation
                                && !outcome.affected_paths.is_empty()
                            {
                                self.pending_select_paths = outcome.affected_paths;
                            }
                            if let Some(undo) = outcome.undo {
                                self.undo_journal.record(undo);
                            }
                        }
                        Err(err) => {
                            let is_cancel = err.contains("cancelled");
                            if let Some(job) = self.jobs.iter_mut().find(|j| j.id == job_id) {
                                job.state = if is_cancel {
                                    TrackedJobState::Cancelled
                                } else {
                                    TrackedJobState::Failed(err.clone())
                                };
                            }
                            self.status_notice = Some(if is_cancel {
                                "Operation cancelled".to_string()
                            } else {
                                format!("Operation failed: {err}")
                            });
                        }
                    }
                    self.reload_all_tabs()
                }
            },

            Message::DirectoryLoaded {
                pane_idx,
                tab_id,
                request_id,
                result,
            } => {
                let mut loaded_active = false;
                let mut recover_missing = false;
                let active_tab_id = (pane_idx < 2).then(|| self.panes[pane_idx].active().id);
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    if tab.request_id != request_id {
                        return Task::none();
                    }
                    tab.loading = false;
                    match result {
                        Ok(mut listing) => {
                            sort_entries(&mut listing.entries, self.sort);
                            if self.config.group_by_kind {
                                listing.entries.sort_by_key(entry_group_rank);
                            }
                            let valid_paths: Vec<PathBuf> =
                                listing.entries.iter().map(|e| e.path.clone()).collect();
                            let local_cache_path = tab.location.as_local().map(Path::to_path_buf);
                            let cache_entries = listing.entries.clone();
                            let cache_hidden = listing.hidden_count;
                            tab.entries = listing.entries;
                            tab.reset_display_cache();
                            tab.hidden_count = listing.hidden_count;
                            tab.error = None;
                            tab.selection.retain_existing(&valid_paths);
                            loaded_active =
                                pane_idx == self.active_pane && active_tab_id == Some(tab.id);
                            if loaded_active && !self.pending_select_paths.is_empty() {
                                let matches: Vec<PathBuf> = self
                                    .pending_select_paths
                                    .iter()
                                    .filter(|p| valid_paths.contains(p))
                                    .cloned()
                                    .collect();
                                if !matches.is_empty() {
                                    select_paths_in(&mut tab.selection, &matches);
                                    self.pending_select_paths.clear();
                                }
                            }
                            if let Some(dir_path) = local_cache_path {
                                let settings = PrefetchSettings {
                                    show_hidden: self.show_hidden,
                                    show_backup: self.config.show_backup_files,
                                    sort: self.sort,
                                    group_by_kind: self.config.group_by_kind,
                                };
                                self.prefetcher.insert(
                                    dir_path,
                                    cache_entries,
                                    cache_hidden,
                                    settings,
                                );
                            }
                        }
                        Err(err) => {
                            if tab.location.as_local().is_some_and(|p| !p.is_dir()) {
                                recover_missing = true;
                            } else {
                                tab.entries.clear();
                                tab.reset_display_cache();
                                tab.hidden_count = 0;
                                tab.error = Some(err);
                                tab.selection.clear_all();
                            }
                        }
                    }
                }
                if recover_missing
                    && pane_idx < 2
                    && let Some(tab_pos) = self.panes[pane_idx]
                        .tabs
                        .iter()
                        .position(|t| t.id == tab_id)
                    && let Some(task) = self.recover_missing_tab_dir(pane_idx, tab_pos)
                {
                    self.persist_session();
                    self.sync_watched_dirs();
                    return task;
                }
                if loaded_active {
                    let view_mode = self.view_mode;
                    let active_tab_idx = self.panes[self.active_pane].active_tab;
                    self.apply_chooser_filter(self.active_pane, active_tab_idx);
                    self.panes[self.active_pane]
                        .active_mut()
                        .ensure_display_cached(&mut self.assets, view_mode);
                    if self.view_mode == ViewMode::MillerColumns {
                        return self.reload_miller_for_active();
                    }
                    return self.schedule_visible_thumbnails();
                }
                if pane_idx < 2
                    && let Some(tab) = self.panes[pane_idx]
                        .tabs
                        .iter_mut()
                        .find(|t| t.id == tab_id)
                {
                    tab.ensure_display_cached(&mut self.assets, self.view_mode);
                }
                Task::none()
            }

            Message::OpenFileResult(result) => {
                if let Err(err) = result {
                    self.status_notice = Some(format!("Could not open file: {err}"));
                }
                Task::none()
            }

            Message::TypeAhead(typed) => {
                if self.modal.is_some()
                    || self.inline_rename.is_some()
                    || self.active_tab().editing_location
                {
                    return Task::none();
                }

                // Route through Vim state machine when Vim keymap is enabled!
                if self.config.keymap == KeymapMode::Vim
                    && let Some(ch) = typed.chars().next()
                    && typed.chars().count() == 1
                {
                    if let Some(action) = self.vim.handle_char(ch) {
                        return self.execute_vim_action(action);
                    }
                    return Task::none();
                }

                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .type_ahead(&typed, &ordered, Instant::now());
                Task::none()
            }

            Message::KeyboardShortcut(shortcut) => self.handle_shortcut(shortcut),

            Message::ChooserFilenameChanged(val) => {
                if let Some(c) = &mut self.chooser {
                    c.filename_input = val;
                    c.confirm_overwrite = None;
                }
                Task::none()
            }

            Message::ChooserCycleFilter => {
                if let Some(c) = &mut self.chooser
                    && !c.request.filters.is_empty()
                {
                    c.active_filter = match c.active_filter {
                        None => Some(0),
                        Some(i) if i + 1 < c.request.filters.len() => Some(i + 1),
                        Some(_) => None,
                    };
                    let pane = self.active_pane;
                    let tab_idx = self.panes[pane].active_tab;
                    let view_mode = self.view_mode;
                    self.panes[pane].tabs[tab_idx].rebuild_visible_cache();
                    self.apply_chooser_filter(pane, tab_idx);
                    self.panes[pane].tabs[tab_idx]
                        .ensure_display_cached(&mut self.assets, view_mode);
                }
                Task::none()
            }

            Message::ChooserAccept => self.finish_chooser_accept(false),

            Message::ChooserConfirmOverwrite => self.finish_chooser_accept(true),

            Message::ChooserDismissOverwrite => {
                if let Some(c) = &mut self.chooser {
                    c.confirm_overwrite = None;
                }
                Task::none()
            }

            Message::ChooserCancel => {
                if let Some(c) = &self.chooser {
                    let _ = save_chooser_response(&c.response_path, &ChooserResponse::cancelled());
                }
                iced::exit()
            }
        }
    }

    fn execute_vim_action(&mut self, action: VimAction) -> Task<Message> {
        let ordered = self.active_tab().visible_paths();
        match action {
            VimAction::MoveDown { extend } => {
                self.active_tab_mut()
                    .selection
                    .move_cursor(1, &ordered, extend);
                Task::none()
            }
            VimAction::MoveUp { extend } => {
                self.active_tab_mut()
                    .selection
                    .move_cursor(-1, &ordered, extend);
                Task::none()
            }
            VimAction::ParentDir => self.update(Message::GoUp),
            VimAction::OpenSelected => self.update(Message::OpenSelected),
            VimAction::JumpTop { extend } => {
                self.active_tab_mut()
                    .selection
                    .move_to_start(&ordered, extend);
                Task::none()
            }
            VimAction::JumpBottom { extend } => {
                self.active_tab_mut()
                    .selection
                    .move_to_end(&ordered, extend);
                Task::none()
            }
            VimAction::ToggleVisual => {
                self.status_notice = Some(if self.vim.visual_mode {
                    "-- VISUAL --".to_string()
                } else {
                    "-- NORMAL --".to_string()
                });
                Task::none()
            }
            VimAction::FocusFilter => operation::focus(Id::new(FILTER_INPUT_ID)),
            VimAction::CommandPalette => self.update(Message::OpenPalette(PaletteMode::Commands)),
            VimAction::Yank => self.update(Message::CopySelected),
            VimAction::Cut => self.update(Message::CutSelected),
            VimAction::Paste => self.update(Message::Paste),
            VimAction::Undo => self.update(Message::Undo),
            VimAction::ExitVisual => {
                self.vim.exit_visual();
                Task::none()
            }
        }
    }

    fn handle_shortcut(&mut self, shortcut: Shortcut) -> Task<Message> {
        if matches!(shortcut, Shortcut::TabKey) {
            if self.active_tab().editing_location {
                return self.update(Message::LocationAutocomplete);
            }
            if self.dual_pane && self.modal.is_none() && self.inline_rename.is_none() {
                return self.update(Message::SwitchActivePane);
            }
            return Task::none();
        }

        if matches!(shortcut, Shortcut::Escape) {
            if self.context_menu.is_some() {
                self.context_menu = None;
                return Task::none();
            }
            if self.dropdown.is_some() {
                self.dropdown = None;
                return Task::none();
            }
            if self.inline_rename.is_some() {
                return self.update(Message::CancelInlineRename);
            }
            if self.active_tab().editing_location {
                return self.update(Message::CancelEditingLocation);
            }
            if self.modal.is_some() {
                return self.update(Message::DismissModal);
            }
            if self.vim.visual_mode {
                self.vim.exit_visual();
                self.status_notice = Some("-- NORMAL --".to_string());
                return Task::none();
            }
            if !self.active_tab().filter.is_empty() {
                return self.update(Message::ClearFilter);
            }
            if let Some(c) = &mut self.chooser {
                if c.confirm_overwrite.is_some() {
                    c.confirm_overwrite = None;
                    return Task::none();
                }
                return self.update(Message::ChooserCancel);
            }
            return self.update(Message::ClearFilter);
        }

        if matches!(shortcut, Shortcut::FocusLocation) && self.modal.is_none() {
            return self.update(Message::StartEditingLocation);
        }

        if matches!(self.modal, Some(ActiveModal::Palette { .. })) {
            return match shortcut {
                Shortcut::MoveUp(_) => self.update(Message::PaletteMove(-1)),
                Shortcut::MoveDown(_) => self.update(Message::PaletteMove(1)),
                Shortcut::OpenSelected => self.update(Message::ModalConfirm),
                _ => Task::none(),
            };
        }

        if matches!(self.modal, Some(ActiveModal::QuickLook { .. })) {
            return match shortcut {
                Shortcut::QuickLook => self.update(Message::DismissModal),
                Shortcut::ArrowLeftKey | Shortcut::MoveUp(_) => {
                    self.update(Message::QuickLookStep(-1))
                }
                Shortcut::ArrowRightKey | Shortcut::MoveDown(_) => {
                    self.update(Message::QuickLookStep(1))
                }
                Shortcut::OpenSelected => self.update(Message::QuickLookOpen),
                Shortcut::Rename => self.update(Message::QuickLookRename),
                Shortcut::Trash => self.update(Message::QuickLookTrash),
                _ => Task::none(),
            };
        }

        if matches!(
            self.modal,
            Some(
                ActiveModal::ConfirmPermanentDelete { .. }
                    | ActiveModal::CreateDir { .. }
                    | ActiveModal::CreateFile { .. }
                    | ActiveModal::CreateSymlink { .. }
                    | ActiveModal::SelectByPattern { .. }
                    | ActiveModal::SaveWorkspace { .. }
                    | ActiveModal::RenameBookmark { .. }
                    | ActiveModal::FindFiles(_)
                    | ActiveModal::Compress(_)
                    | ActiveModal::ExtractTo(_)
                    | ActiveModal::ArchivePassword(_)
                    | ActiveModal::CreateLauncher(_)
            )
        ) {
            return match shortcut {
                Shortcut::OpenSelected => self.update(Message::ModalConfirm),
                _ => Task::none(),
            };
        }

        if self.modal.is_some()
            || self.inline_rename.is_some()
            || self.active_tab().editing_location
        {
            return Task::none();
        }

        match shortcut {
            Shortcut::Back => self.update(Message::GoBack),
            Shortcut::Forward => self.update(Message::GoForward),
            Shortcut::Up => self.update(Message::GoUp),
            Shortcut::Refresh => self.update(Message::Refresh),
            Shortcut::F5Key => {
                if self.dual_pane {
                    self.update(Message::CrossPaneCopy)
                } else {
                    self.update(Message::Refresh)
                }
            }
            Shortcut::F6Key => {
                if self.dual_pane {
                    self.update(Message::CrossPaneMove)
                } else {
                    Task::none()
                }
            }
            Shortcut::ToggleDualPane => self.update(Message::ToggleDualPane),
            Shortcut::ToggleSplitOrientation => self.update(Message::ToggleSplitOrientation),
            Shortcut::ToggleSidebar => self.update(Message::ToggleSidebar),
            Shortcut::ToggleHidden => self.update(Message::ToggleHidden),
            Shortcut::ToggleBookmark => self.update(Message::ToggleBookmarkCurrent),
            Shortcut::ViewMode(m) => self.update(Message::SetViewMode(m)),
            Shortcut::NewTab => self.update(Message::NewTab(self.active_pane)),
            Shortcut::ReopenClosedTab => self.update(Message::ReopenClosedTab),
            Shortcut::CloseTab => {
                let p = self.active_pane;
                let t = self.panes[p].active_tab;
                self.update(Message::CloseTab(p, t))
            }
            Shortcut::NextTab => self.update(Message::NextTab),
            Shortcut::PrevTab => self.update(Message::PrevTab),
            Shortcut::SelectTabNumber(idx) => {
                if idx < self.panes[self.active_pane].tabs.len() {
                    return self.update(Message::SelectTab(self.active_pane, idx));
                }
                Task::none()
            }
            Shortcut::ZoomIn => self.update(Message::ZoomIn),
            Shortcut::ZoomOut => self.update(Message::ZoomOut),
            Shortcut::ZoomReset => self.update(Message::ZoomReset),
            Shortcut::DeselectAll => self.update(Message::DeselectAll),
            Shortcut::OpenPreferences => self.update(Message::OpenPreferencesModal),
            Shortcut::OpenShortcuts => self.update(Message::OpenShortcutsModal),
            Shortcut::OpenConnectServer => self.update(Message::OpenConnectServerModal),
            Shortcut::OpenSelected => self.update(Message::OpenSelected),
            Shortcut::MoveUp(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_cursor(-1, &ordered, extend);
                Task::none()
            }
            Shortcut::MoveDown(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_cursor(1, &ordered, extend);
                Task::none()
            }
            Shortcut::PageUp(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_cursor(-15, &ordered, extend);
                Task::none()
            }
            Shortcut::PageDown(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_cursor(15, &ordered, extend);
                Task::none()
            }
            Shortcut::Home(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_to_start(&ordered, extend);
                Task::none()
            }
            Shortcut::End(extend) => {
                let ordered = self.active_tab().visible_paths();
                self.active_tab_mut()
                    .selection
                    .move_to_end(&ordered, extend);
                Task::none()
            }
            Shortcut::SelectAll => self.update(Message::SelectAll),
            Shortcut::SelectByPattern => self.update(Message::OpenSelectPatternModal),
            Shortcut::Copy => self.update(Message::CopySelected),
            Shortcut::Cut => self.update(Message::CutSelected),
            Shortcut::Paste => self.update(Message::Paste),
            Shortcut::Rename => self.update(Message::StartInlineRename),
            Shortcut::NewFolder => self.update(Message::OpenCreateDirModal),
            Shortcut::Trash => self.update(Message::TrashSelected),
            Shortcut::PermanentDelete => self.update(Message::RequestPermanentDelete),
            Shortcut::Undo => self.update(Message::Undo),
            Shortcut::Redo => self.update(Message::Redo),
            Shortcut::OpenTerminal => self.update(Message::OpenTerminal),
            Shortcut::OpenPalette(mode) => self.update(Message::OpenPalette(mode)),
            Shortcut::OpenFindFiles => self.update(Message::OpenFindFilesModal),
            Shortcut::FocusFilter => self.update(Message::FocusFilterBar),
            Shortcut::TogglePreviewPane => self.update(Message::TogglePreviewPane),
            Shortcut::QuickLook => self.update(Message::OpenQuickLook),
            Shortcut::Properties => self.update(Message::OpenPropertiesModal),
            Shortcut::ToggleTerminalDrawer => self.update(Message::ToggleTerminalDrawer),
            Shortcut::Escape
            | Shortcut::FocusLocation
            | Shortcut::TabKey
            | Shortcut::ArrowLeftKey
            | Shortcut::ArrowRightKey => Task::none(),
        }
    }

    fn reload_miller_for_active(&self) -> Task<Message> {
        let pane_idx = self.active_pane;
        let tab = self.active_tab();
        let tab_id = tab.id;
        let current = tab.current_dir().to_path_buf();
        let selected_child = tab
            .selection
            .cursor()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf);
        let show_hidden = self.show_hidden;
        let show_backup = self.config.show_backup_files;
        let sort = self.sort;

        Task::perform(
            load_miller_chain(current, selected_child, show_hidden, show_backup, sort),
            move |columns| Message::MillerChainLoaded {
                pane_idx,
                tab_id,
                columns,
            },
        )
    }

    fn sync_watched_dirs(&self) {
        let Some(tx) = &self.watch_sync_tx else {
            return;
        };
        let mut set = HashSet::new();
        for p in 0..2 {
            if p == 1 && !self.dual_pane {
                continue;
            }
            for tab in &self.panes[p].tabs {
                if let Some(dir) = tab.location.as_local() {
                    // Watch the open directory and its ancestors so external deletion or rename
                    // of the folder (or any parent) triggers immediate recovery up the tree.
                    for anc in dir.ancestors() {
                        if !anc.as_os_str().is_empty() {
                            set.insert(anc.to_path_buf());
                        }
                    }
                }
            }
        }
        let _ = tx.send(set.into_iter().collect());
    }

    fn schedule_visible_thumbnails(&mut self) -> Task<Message> {
        if !self.config.thumbnails_enabled
            || !matches!(
                self.view_mode,
                ViewMode::Thumbnail | ViewMode::Icon | ViewMode::DetailedList | ViewMode::Compact
            )
        {
            return Task::none();
        }

        let tab = self.active_tab();
        let visible = tab.visible_entries();
        if visible.is_empty() {
            return Task::none();
        }

        let sidebar_w = if self.config.sidebar_visible {
            self.config.sidebar_width
        } else {
            0.0
        };
        let est_w = ((self.window_size.width - sidebar_w) / if self.dual_pane { 2.0 } else { 1.0 })
            .max(240.0);
        let est_h = (self.window_size.height - 130.0).max(240.0);
        let vp_w = if tab.viewport.scroll_y == 0.0 {
            tab.viewport.width.max(est_w)
        } else {
            tab.viewport.width
        };
        let vp_h = if tab.viewport.scroll_y == 0.0 {
            tab.viewport.height.max(est_h)
        } else {
            tab.viewport.height
        };

        let range = match self.view_mode {
            ViewMode::Thumbnail => visible_grid_slice(
                visible.len(),
                162.0,
                172.0,
                10.0,
                tab.viewport.scroll_y,
                vp_w,
                vp_h,
                3,
            )
            .item_range(visible.len()),
            ViewMode::Icon => visible_grid_slice(
                visible.len(),
                116.0,
                108.0,
                8.0,
                tab.viewport.scroll_y,
                vp_w,
                vp_h,
                4,
            )
            .item_range(visible.len()),
            ViewMode::Compact => visible_grid_slice(
                visible.len(),
                216.0,
                34.0,
                6.0,
                tab.viewport.scroll_y,
                vp_w,
                vp_h,
                6,
            )
            .item_range(visible.len()),
            ViewMode::DetailedList => {
                visible_list_range(visible.len(), 35.0, tab.viewport.scroll_y, vp_h, 16)
            }
            ViewMode::MillerColumns => return Task::none(),
        };

        let mut candidates = Vec::new();
        for entry in &visible[range] {
            if !entry.is_directory()
                && is_thumbnailable_path(&entry.path)
                && self.assets.needs_thumbnail(&entry.path)
            {
                candidates.push(entry.path.clone());
            }
        }

        // For small/medium folders, warm the remaining off-screen media after the visible window
        // so scrolling is instant without waiting for scroll events.
        if candidates.is_empty() && visible.len() <= 200 {
            for entry in &visible {
                if !entry.is_directory()
                    && is_thumbnailable_path(&entry.path)
                    && self.assets.needs_thumbnail(&entry.path)
                {
                    candidates.push(entry.path.clone());
                    if candidates.len() >= 16 {
                        break;
                    }
                }
            }
        }

        if candidates.is_empty() {
            return Task::none();
        }

        let size = if self.view_mode == ViewMode::Thumbnail {
            ThumbnailSize::Large
        } else {
            ThumbnailSize::Normal
        };
        let cfg = ThumbnailConfig {
            max_file_size_bytes: self.config.thumbnail_max_size_mb * 1024 * 1024,
            local_only: self.config.thumbnails_local_only,
            size,
            cache_root: None,
        };

        let mut tasks = Vec::with_capacity(candidates.len().min(24));
        for path in candidates.into_iter().take(24) {
            self.assets.thumbnails_in_flight.insert(path.clone());
            let pool = self.thumb_pool.clone();
            let cfg_clone = cfg.clone();
            let p_clone = path.clone();
            tasks.push(Task::perform(
                async move {
                    pool.generate(p_clone, cfg_clone)
                        .await
                        .map(|r| r.png_bytes)
                        .map_err(|e| e.to_string())
                },
                move |bytes| Message::ThumbnailLoaded {
                    path: path.clone(),
                    bytes,
                },
            ));
        }

        Task::batch(tasks)
    }

    fn apply_folder_preference(&mut self, dir: &Path) {
        let key = dir.to_string_lossy().into_owned();
        if let Some(pref) = self.folder_prefs.folders.get(&key) {
            self.view_mode = pref.view_mode;
            self.sort.column = pref.sort_column;
            self.sort.order = pref.sort_order;
            self.show_hidden = pref.show_hidden;
        }
    }

    fn record_current_folder_pref(&mut self) {
        let key = self
            .active_tab()
            .current_dir()
            .to_string_lossy()
            .into_owned();
        self.folder_prefs.folders.insert(
            key,
            FolderPreference {
                view_mode: self.view_mode,
                sort_column: self.sort.column,
                sort_order: self.sort.order,
                show_hidden: self.show_hidden,
            },
        );
        let store = self.folder_prefs.clone();
        let prof = self.profile.clone();
        tokio::task::spawn_blocking(move || {
            let _ = save_folder_prefs(prof.as_deref(), &store);
        });
    }

    fn enqueue_job(&mut self, spec: JobSpec) {
        let Some(tx) = self.job_tx.clone() else {
            self.pending_jobs.push(spec);
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        let title = spec.title();
        let show_drawer = matches!(
            spec,
            JobSpec::Copy { .. }
                | JobSpec::Move { .. }
                | JobSpec::Trash { .. }
                | JobSpec::PermanentDelete { .. }
        );
        let control = spawn_job(id, spec, tx);
        self.jobs.push(TrackedJob {
            id,
            title,
            progress: JobProgress::default(),
            state: TrackedJobState::Running,
            control,
        });
        if self.jobs.len() > 20 {
            self.jobs.remove(0);
        }
        if show_drawer {
            self.jobs_drawer_open = true;
        }
    }

    fn advance_conflict_queue(&mut self) {
        if let Some(next) = self.conflict_queue.pop_front() {
            self.modal = Some(ActiveModal::Conflict(next));
        }
    }

    fn open_tab_in_pane(&mut self, pane_idx: usize, path: PathBuf) -> Task<Message> {
        if directory_permission_denied(&path) {
            self.status_notice = Some(format!("Permission denied: cannot open {}", path.display()));
            return Task::none();
        }
        let p = pane_idx.min(1);
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.panes[p].tabs.push(Tab::new(id, path, false));
        let new_idx = self.panes[p].tabs.len() - 1;
        if self.config.switch_to_new_tab {
            self.panes[p].active_tab = new_idx;
        }
        self.persist_session();
        self.sync_watched_dirs();
        self.reload_tab(p, new_idx, false)
    }

    fn open_location_tab_in_pane(&mut self, pane_idx: usize, loc: Location) -> Task<Message> {
        if let Location::Local(path) = loc {
            return self.open_tab_in_pane(pane_idx, path);
        }
        let p = pane_idx.min(1);
        if let Some(existing) = self.panes[p].tabs.iter().position(|t| t.location == loc) {
            self.panes[p].active_tab = existing;
            return self.reload_tab(p, existing, false);
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.panes[p].tabs.push(Tab::new_location(id, loc, false));
        let new_idx = self.panes[p].tabs.len() - 1;
        self.panes[p].active_tab = new_idx;
        self.persist_session();
        self.sync_watched_dirs();
        self.reload_tab(p, new_idx, false)
    }

    fn handle_ipc_command(&mut self, cmd: IpcCommand, token: Option<String>) -> Task<Message> {
        match cmd {
            IpcCommand::WithToken {
                token: wrapped_token,
                command,
            } => self.handle_ipc_command(*command, Some(wrapped_token)),
            IpcCommand::OpenPaths(paths) => {
                let mut tasks = Vec::new();
                for raw in paths {
                    match Location::parse(&raw.to_string_lossy()) {
                        Location::Local(p) if p.is_dir() => {
                            if is_ubuntu_dock_mount_path(&p) {
                                unstick_ubuntu_dock_mounts_async();
                            }
                            tasks.push(self.open_tab_in_pane(self.active_pane, p));
                        }
                        Location::Local(p) => {
                            if let Some(parent) = p.parent().map(Path::to_path_buf) {
                                tasks.push(self.open_tab_in_pane(self.active_pane, parent));
                                self.active_tab_mut().selection.click(p);
                            }
                        }
                        virtual_loc => {
                            if matches!(virtual_loc, Location::Trash) {
                                unstick_ubuntu_dock_trash_async();
                            }
                            tasks.push(
                                self.open_location_tab_in_pane(self.active_pane, virtual_loc),
                            );
                        }
                    }
                }
                tasks.push(focus_window_with_token(token));
                Task::batch(tasks)
            }
            IpcCommand::ShowItems(paths) => self.handle_show_items(paths, token),
            IpcCommand::ShowItemProperties(paths) => self.handle_show_item_properties(paths, token),
            IpcCommand::FindFiles(root) => {
                let nav = if root.is_dir() {
                    self.open_tab_in_pane(self.active_pane, root)
                } else {
                    Task::none()
                };
                let open = self.update(Message::OpenFindFilesModal);
                Task::batch([nav, open, focus_window_with_token(token)])
            }
            IpcCommand::FocusWindow => {
                self.status_notice = Some("Focused existing QuickFM instance".to_string());
                focus_window_with_token(token)
            }
        }
    }

    fn open_properties_for_targets(&mut self, targets: Vec<PathBuf>) -> Task<Message> {
        self.context_menu = None;
        if targets.is_empty() {
            return Task::none();
        }
        let first = targets[0].clone();
        let entry_ref = self.active_tab().entries.iter().find(|e| e.path == first);
        let is_dir = entry_ref
            .map(|e| e.is_directory())
            .unwrap_or_else(|| first.is_dir());
        let mime_type = entry_ref
            .map(|e| self.assets.guess_mime(e))
            .unwrap_or_else(|| {
                if is_dir {
                    "inode/directory".to_string()
                } else {
                    "application/octet-stream".to_string()
                }
            });
        let symlink_target = entry_ref
            .and_then(|e| e.symlink_target.clone())
            .or_else(|| std::fs::read_link(&first).ok());
        let created = entry_ref.and_then(|e| e.created);
        let mode = entry_ref.and_then(|e| e.mode).unwrap_or(0o644);
        let default_app_id = default_app_for_mime(&mime_type);
        let cancel = Arc::new(AtomicBool::new(false));
        let targets_for_stats = targets.clone();
        let cancel_clone = Arc::clone(&cancel);

        self.modal = Some(ActiveModal::Properties(PropertiesModalState {
            targets,
            active_tab: PropertiesTab::General,
            mime_type,
            symlink_target,
            created,
            is_dir,
            stats: None,
            stats_loading: true,
            stats_cancel: cancel,
            mode,
            octal_input: format!("{:04o}", mode & 0o7777),
            recursive_chmod: false,
            default_app_id,
            checksums: None,
            checksums_loading: false,
            verify_hash_input: String::new(),
        }));

        Task::perform(
            compute_recursive_stats(targets_for_stats, cancel_clone),
            Message::PropertiesStatsLoaded,
        )
    }

    fn handle_show_items(&mut self, paths: Vec<PathBuf>, token: Option<String>) -> Task<Message> {
        let Some(first) = paths.first() else {
            return Task::none();
        };
        let open_dir = first
            .parent()
            .filter(|par| par.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| first.is_dir().then(|| first.clone()));
        let Some(dir) = open_dir else {
            return Task::none();
        };
        let same_parent: Vec<PathBuf> = paths
            .iter()
            .filter(|p| p.parent() == Some(dir.as_path()))
            .cloned()
            .collect();
        let t = self.open_tab_in_pane(self.active_pane, dir);
        select_paths_in(&mut self.active_tab_mut().selection, &same_parent);
        Task::batch([t, focus_window_with_token(token)])
    }

    fn handle_show_item_properties(
        &mut self,
        paths: Vec<PathBuf>,
        token: Option<String>,
    ) -> Task<Message> {
        let Some(first) = paths.first() else {
            return Task::none();
        };
        let open_dir = first
            .parent()
            .filter(|par| par.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| first.is_dir().then(|| first.clone()));
        let nav = if let Some(dir) = open_dir {
            let same_parent: Vec<PathBuf> = paths
                .iter()
                .filter(|p| p.parent() == Some(dir.as_path()))
                .cloned()
                .collect();
            let t = self.navigate_active(dir);
            select_paths_in(&mut self.active_tab_mut().selection, &same_parent);
            t
        } else {
            Task::none()
        };
        let props = self.open_properties_for_targets(paths);
        Task::batch([nav, props, focus_window_with_token(token)])
    }

    fn activate_path(&mut self, path: PathBuf) -> Task<Message> {
        let raw_str = path.to_string_lossy();
        if raw_str.starts_with("archive://")
            || raw_str.starts_with("sftp://")
            || raw_str.starts_with("smb://")
            || raw_str.starts_with("dav://")
            || raw_str.starts_with("davs://")
        {
            let is_dir = self
                .active_tab()
                .entries
                .iter()
                .find(|e| e.path == path)
                .is_some_and(|e| e.is_directory());
            if is_dir {
                return self.navigate_location(Location::parse(&raw_str));
            }
            return Task::none();
        }

        if matches!(self.active_tab().location, Location::Trash) {
            return Task::none();
        }

        let entry_ref = self.active_tab().entries.iter().find(|e| e.path == path);
        let is_dir = entry_ref
            .map(|e| e.is_directory())
            .unwrap_or_else(|| path.is_dir());
        let no_access = entry_ref.is_some_and(|e| e.access == AccessLevel::NoAccess);
        let entry_mime = entry_ref
            .map(|e| self.assets.guess_mime(e))
            .unwrap_or_else(|| "application/octet-stream".to_string());

        if is_dir {
            if no_access || directory_permission_denied(&path) {
                self.status_notice =
                    Some(format!("Permission denied: cannot open {}", path.display()));
                return Task::none();
            }
            self.navigate_active(path)
        } else if let Some(c) = &mut self.chooser {
            match c.request.mode {
                ChooserMode::OpenFile if !c.request.directory => {
                    let _ = save_chooser_response(
                        &c.response_path,
                        &ChooserResponse::accepted(vec![path]),
                    );
                    iced::exit()
                }
                ChooserMode::SaveFile => {
                    if let Some(name) = path.file_name() {
                        c.filename_input = name.to_string_lossy().into_owned();
                    }
                    self.finish_chooser_accept(false)
                }
                _ => Task::none(),
            }
        } else if is_browsable_archive(&path) {
            self.navigate_location(Location::Archive {
                archive: path,
                inner: PathBuf::new(),
            })
        } else {
            let mime = entry_mime;
            self.status_notice = Some(format!("Opening {}...", path.display()));
            Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let res = open::that(&path);
                        if res.is_ok() {
                            record_recent_file(&path, &mime);
                        }
                        res
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())
                },
                Message::OpenFileResult,
            )
        }
    }

    fn connect_to_server_uri(&mut self, uri: String) -> Task<Message> {
        let trimmed = uri.trim().to_string();
        if trimmed.is_empty() {
            return Task::none();
        }
        self.recent_servers.retain(|u| u != &trimmed);
        self.recent_servers.insert(0, trimmed.clone());
        self.recent_servers.truncate(12);
        self.persist_session();

        let loc = Location::parse(&trimmed);
        match &loc {
            Location::Remote { scheme, .. } if scheme != "sftp" => {
                if let Some(ActiveModal::ConnectServer(st)) = &mut self.modal {
                    st.connecting = true;
                    st.error = None;
                }
                self.status_notice = Some(format!("Mounting {trimmed}..."));
                let uri_cmd = trimmed.clone();
                Task::perform(
                    async move {
                        let run = tokio::time::timeout(
                            Duration::from_secs(15),
                            tokio::process::Command::new("gio")
                                .args(["mount", &uri_cmd])
                                .output(),
                        )
                        .await;
                        match run {
                            Ok(Ok(out)) if out.status.success() => Ok(()),
                            Ok(Ok(out)) => {
                                let stderr =
                                    String::from_utf8_lossy(&out.stderr).trim().to_string();
                                if stderr.to_ascii_lowercase().contains("already mounted") {
                                    Ok(())
                                } else if stderr.is_empty() {
                                    Err(format!("gio mount exited with {}", out.status))
                                } else {
                                    Err(stderr)
                                }
                            }
                            Ok(Err(e)) => Err(format!("Cannot run 'gio mount': {e}")),
                            Err(_) => Err("Connection timed out after 15s".to_string()),
                        }
                    },
                    move |result| Message::ConnectServerMountFinished {
                        uri: trimmed.clone(),
                        result,
                    },
                )
            }
            _ => {
                self.modal = None;
                self.navigate_location(loc)
            }
        }
    }

    fn navigate_location(&mut self, loc: Location) -> Task<Message> {
        if let Location::Local(p) = loc {
            return self.navigate_active(p);
        }
        self.status_notice = None;
        let pane = self.active_pane;
        let idx = self.panes[pane].active_tab;
        let uri = loc.to_uri();
        let tab = &mut self.panes[pane].tabs[idx];
        tab.location = loc;
        tab.location_input = uri;
        tab.editing_location = false;
        tab.search_tab = None;
        tab.git_status = None;
        tab.filter.clear();
        tab.selection.clear_all();
        tab.viewport.scroll_y = 0.0;
        self.reload_tab(pane, idx, false)
    }

    fn start_find_files_tab(&mut self, form: FindFilesForm) -> Task<Message> {
        let root = if form.global_scope {
            fallback_home_dir()
        } else {
            self.active_tab().current_dir().to_path_buf()
        };
        let pane_idx = self.active_pane;
        let id = self.next_tab_id;
        self.next_tab_id += 1;

        let trimmed_name = form.name_pattern.trim().to_string();
        if !trimmed_name.is_empty() {
            self.config.search_history.retain(|s| s != &trimmed_name);
            self.config.search_history.insert(0, trimmed_name.clone());
            self.config.search_history.truncate(20);
            self.persist_config();
        }

        let label = if !trimmed_name.is_empty() {
            trimmed_name
        } else if !form.content_regex.trim().is_empty() {
            format!("/{}/", form.content_regex.trim())
        } else if !form.file_types.is_empty() {
            form.file_types
                .iter()
                .map(|c| c.label())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            "*".to_string()
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let mut tab = Tab::new(id, root.clone(), false);
        tab.search_tab = Some(SearchTabState {
            label,
            root: root.clone(),
            matched_lines: HashMap::new(),
            cancel: Arc::clone(&cancel),
            cancelled: false,
        });
        tab.loading = true;
        self.panes[pane_idx].tabs.push(tab);
        self.panes[pane_idx].active_tab = self.panes[pane_idx].tabs.len() - 1;

        let query = SearchQuery {
            root,
            name_pattern: form.name_pattern,
            content_regex: Some(form.content_regex).filter(|s| !s.trim().is_empty()),
            file_types: form.file_types,
            min_size: form
                .min_size_kb
                .trim()
                .parse::<u64>()
                .ok()
                .map(|kb| kb * 1024),
            max_size: form
                .max_size_kb
                .trim()
                .parse::<u64>()
                .ok()
                .map(|kb| kb * 1024),
            modified_within_days: form.modified_days.trim().parse::<u64>().ok(),
            respect_gitignore: form.respect_gitignore,
            include_hidden: form.include_hidden,
            max_results: 2_000,
        };

        self.status_notice = Some("Searching...".to_string());
        let search_stream = stream::channel(64, async move |mut output| {
            let mut rx = spawn_search_stream(query, cancel);
            while let Some(ev) = rx.recv().await {
                let msg = match ev {
                    SearchStreamEvent::Batch(hits) => Message::SearchBatchReceived {
                        pane_idx,
                        tab_id: id,
                        hits,
                    },
                    SearchStreamEvent::Done { total, cancelled } => Message::SearchFinished {
                        pane_idx,
                        tab_id: id,
                        total,
                        cancelled,
                        error: None,
                    },
                    SearchStreamEvent::Error(err) => Message::SearchFinished {
                        pane_idx,
                        tab_id: id,
                        total: 0,
                        cancelled: false,
                        error: Some(err),
                    },
                };
                if output.send(msg).await.is_err() {
                    break;
                }
            }
        });
        Task::run(search_stream, std::convert::identity)
    }

    fn request_preview_for_selected(&mut self) -> Task<Message> {
        let ordered = self.active_tab().visible_paths();
        let Some(path) = self.active_tab().selection.primary(&ordered) else {
            self.preview_data = None;
            self.preview_loading = false;
            return Task::none();
        };
        self.preview_request_id += 1;
        let req_id = self.preview_request_id;
        self.preview_loading = true;
        let dark = self.dark_mode;
        Task::perform(
            async move { load_quick_look(path, dark).await.map_err(|e| e.to_string()) },
            move |result| Message::PreviewLoaded {
                request_id: req_id,
                result,
            },
        )
    }

    fn navigate_active(&mut self, path: PathBuf) -> Task<Message> {
        if directory_permission_denied(&path) {
            self.status_notice = Some(format!("Permission denied: cannot open {}", path.display()));
            return Task::none();
        }
        self.status_notice = None;
        self.apply_folder_preference(&path);
        self.frecency.record_visit(path.clone());
        let frec_snapshot = self.frecency.clone();
        let prof = self.profile.clone();
        tokio::task::spawn_blocking(move || {
            let _ = frec_snapshot.save_to(&state_dir(prof.as_deref()).join("frecency.toml"));
        });
        if self.terminal_drawer_open
            && let Some(term) = &mut self.embedded_terminal
        {
            term.sync_cwd(&path);
        }
        let pane = self.active_pane;
        let idx = self.panes[pane].active_tab;
        self.panes[pane].tabs[idx].location = Location::Local(path.clone());
        self.panes[pane].tabs[idx].search_tab = None;
        self.panes[pane].tabs[idx].history.visit(path.clone());
        self.panes[pane].tabs[idx].filter.clear();
        self.panes[pane].tabs[idx].selection.clear_all();
        self.panes[pane].tabs[idx].viewport.scroll_y = 0.0;
        self.persist_session();
        self.sync_watched_dirs();
        self.sync_location_and_reload(pane, idx, path)
    }

    fn sync_location_and_reload(
        &mut self,
        pane_idx: usize,
        tab_index: usize,
        path: PathBuf,
    ) -> Task<Message> {
        let scroll_id = {
            let tab = &mut self.panes[pane_idx].tabs[tab_index];
            tab.location = Location::Local(path.clone());
            tab.location_input = path.display().to_string();
            tab.editing_location = false;
            tab.viewport.scroll_y = 0.0;
            tab.scroll_id.clone()
        };
        self.sync_watched_dirs();
        Task::batch([
            self.reload_tab(pane_idx, tab_index, false),
            operation::snap_to(scroll_id, scrollable::RelativeOffset::START),
        ])
    }

    fn prefetch_settings(&self) -> PrefetchSettings {
        PrefetchSettings {
            show_hidden: self.show_hidden,
            show_backup: self.config.show_backup_files,
            sort: self.sort,
            group_by_kind: self.config.group_by_kind,
        }
    }

    fn recover_missing_tab_dir(
        &mut self,
        pane_idx: usize,
        tab_index: usize,
    ) -> Option<Task<Message>> {
        let missing = self.panes[pane_idx].tabs[tab_index]
            .location
            .as_local()
            .filter(|p| !p.is_dir())
            .map(Path::to_path_buf)?;
        let fallback = nearest_existing_ancestor(&missing);
        if fallback == missing {
            return None;
        }
        self.prefetcher.invalidate(&missing);
        let scroll_id = {
            let tab = &mut self.panes[pane_idx].tabs[tab_index];
            tab.location = Location::Local(fallback.clone());
            tab.location_input = fallback.display().to_string();
            tab.editing_location = false;
            tab.search_tab = None;
            tab.git_status = None;
            tab.filter.clear();
            tab.error = None;
            tab.selection.clear_all();
            tab.history.visit(fallback.clone());
            tab.viewport.scroll_y = 0.0;
            tab.scroll_id.clone()
        };
        if pane_idx == self.active_pane && tab_index == self.panes[pane_idx].active_tab {
            self.apply_folder_preference(&fallback);
            self.status_notice = Some(format!("Folder removed — moved to {}", fallback.display()));
        }
        Some(Task::batch([
            self.reload_tab(pane_idx, tab_index, false),
            operation::snap_to(scroll_id, scrollable::RelativeOffset::START),
        ]))
    }

    fn reload_tab(&mut self, pane_idx: usize, tab_index: usize, silent: bool) -> Task<Message> {
        if let Some(task) = self.recover_missing_tab_dir(pane_idx, tab_index) {
            self.persist_session();
            self.sync_watched_dirs();
            return task;
        }
        let settings = self.prefetch_settings();
        self.prefetcher.update_settings(settings);
        let show_hidden = settings.show_hidden;
        let show_backup = settings.show_backup;
        let show_git = self.config.show_git_badges;
        let view_mode = self.view_mode;

        let tab = &mut self.panes[pane_idx].tabs[tab_index];
        tab.request_id += 1;
        let tab_id = tab.id;
        let request_id = tab.request_id;
        let loc = tab.location.clone();
        let local_for_git = loc.as_local().map(Path::to_path_buf);

        // Instant 0 ms transition when the hovered/recently-visited folder is warm in the 10s cache.
        if !silent
            && let Location::Local(ref local_path) = loc
            && let Some((entries, hidden_count)) = self.prefetcher.get_fresh(local_path, &settings)
        {
            let valid_paths: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
            tab.loading = false;
            tab.error = None;
            tab.entries = entries;
            tab.reset_display_cache();
            tab.hidden_count = hidden_count;
            tab.selection.retain_existing(&valid_paths);
            self.apply_chooser_filter(pane_idx, tab_index);
            self.panes[pane_idx].tabs[tab_index].ensure_display_cached(&mut self.assets, view_mode);

            let is_active =
                pane_idx == self.active_pane && tab_id == self.panes[pane_idx].active().id;

            let mut tasks = Vec::new();
            if show_git && let Some(path_for_git) = local_for_git {
                tasks.push(Task::perform(
                    query_git_status(path_for_git),
                    move |status| Message::GitStatusLoaded {
                        pane_idx,
                        tab_id,
                        status,
                    },
                ));
            }
            if is_active {
                if view_mode == ViewMode::MillerColumns {
                    tasks.push(self.reload_miller_for_active());
                } else {
                    tasks.push(self.schedule_visible_thumbnails());
                }
            }
            return Task::batch(tasks);
        }

        if !silent {
            tab.loading = true;
            tab.error = None;
        }

        let dir_task = match loc {
            Location::Recent => Task::perform(
                async move {
                    tokio::task::spawn_blocking(|| {
                        let entries = load_recent_files(200)
                            .into_iter()
                            .filter_map(|r| {
                                let mut entry = entry_from_path_sync(&r.path)?;
                                if let Some(m) = r.mime_type {
                                    entry.mime_type = Some(m);
                                }
                                if let Some(v) = r.visited {
                                    entry.modified = Some(v);
                                }
                                Some(entry)
                            })
                            .collect();
                        Ok(DirectoryListing {
                            path: PathBuf::from("recent:///"),
                            entries,
                            hidden_count: 0,
                        })
                    })
                    .await
                    .map_err(|e| e.to_string())?
                },
                move |result| Message::DirectoryLoaded {
                    pane_idx,
                    tab_id,
                    request_id,
                    result,
                },
            ),
            Location::Starred => {
                let starred_paths = self.starred.paths.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let entries = starred_paths
                                .iter()
                                .filter_map(|p| entry_from_path_sync(p))
                                .collect();
                            Ok(DirectoryListing {
                                path: PathBuf::from("starred:///"),
                                entries,
                                hidden_count: 0,
                            })
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |result| Message::DirectoryLoaded {
                        pane_idx,
                        tab_id,
                        request_id,
                        result,
                    },
                )
            }
            _ => Task::perform(
                async move {
                    let router = VfsRouter::new();
                    router
                        .list(
                            &loc,
                            ListOptions {
                                show_hidden,
                                show_backup,
                            },
                        )
                        .await
                        .map_err(|err| err.to_string())
                },
                move |result| Message::DirectoryLoaded {
                    pane_idx,
                    tab_id,
                    request_id,
                    result,
                },
            ),
        };

        if show_git && let Some(path_for_git) = local_for_git {
            let git_task = Task::perform(query_git_status(path_for_git), move |status| {
                Message::GitStatusLoaded {
                    pane_idx,
                    tab_id,
                    status,
                }
            });
            Task::batch([dir_task, git_task])
        } else {
            dir_task
        }
    }

    fn resort_all_tabs(&mut self) {
        let sort = self.sort;
        let group = self.config.group_by_kind;
        let view_mode = self.view_mode;
        self.prefetcher.update_settings(self.prefetch_settings());
        for pane in &mut self.panes {
            for tab in &mut pane.tabs {
                sort_entries(&mut tab.entries, sort);
                if group {
                    tab.entries.sort_by_key(entry_group_rank);
                }
                tab.reset_display_cache();
                tab.ensure_display_cached(&mut self.assets, view_mode);
            }
        }
    }

    fn reload_all_tabs(&mut self) -> Task<Message> {
        self.prefetcher.invalidate_all();
        self.prefetcher.update_settings(self.prefetch_settings());
        let mut tasks = Vec::new();
        for p in 0..2 {
            if p == 1 && !self.dual_pane {
                continue;
            }
            for t in 0..self.panes[p].tabs.len() {
                tasks.push(self.reload_tab(p, t, false));
            }
        }
        Task::batch(tasks)
    }

    fn toggle_bookmark_dir(&mut self, dir: PathBuf) {
        let added = toggle_bookmark(&mut self.bookmarks, &dir);
        let snapshot = self.bookmarks.clone();
        tokio::task::spawn_blocking(move || {
            let _ = save_gtk_bookmarks(&snapshot);
        });
        self.status_notice = Some(if added {
            format!("Bookmarked {}", dir.display())
        } else {
            format!("Removed bookmark {}", dir.display())
        });
    }

    fn persist_config(&self) {
        let cfg = self.config.clone();
        let prof = self.profile.clone();
        tokio::task::spawn_blocking(move || {
            let _ = save_config(prof.as_deref(), &cfg);
        });
    }

    fn apply_chooser_filter(&mut self, pane_idx: usize, tab_index: usize) {
        let Some(filter) = self
            .chooser
            .as_ref()
            .and_then(|c| c.active_filter.and_then(|i| c.request.filters.get(i)))
            .cloned()
        else {
            return;
        };
        let tab = &mut self.panes[pane_idx].tabs[tab_index];
        let assets = &mut self.assets;
        tab.visible_indices.retain(|&idx| {
            let Some(entry) = tab.entries.get(idx) else {
                return false;
            };
            if entry.is_directory() {
                return true;
            }
            let mime = assets.guess_mime_cached(entry);
            filter.matches(&entry.name, &mime, false)
        });
    }

    fn finish_chooser_accept(&mut self, force_overwrite: bool) -> Task<Message> {
        let Some(c) = &self.chooser else {
            return Task::none();
        };
        let mode = c.request.mode;
        let pick_dir = c.request.directory;
        let multiple = c.request.multiple;
        let save_files = c.request.save_files.clone();
        let filename_input = c.filename_input.trim().to_string();
        let resp_path = c.response_path.clone();

        let current_dir = self.active_tab().current_dir().to_path_buf();
        let ordered = self.active_tab().visible_paths();
        let selected = self.active_tab().selection.effective_targets(&ordered);

        match mode {
            ChooserMode::OpenFile if pick_dir => {
                let dirs: Vec<PathBuf> = selected.into_iter().filter(|p| p.is_dir()).collect();
                let chosen = if dirs.is_empty() {
                    vec![current_dir]
                } else if multiple {
                    dirs
                } else {
                    vec![dirs[0].clone()]
                };
                let _ = save_chooser_response(&resp_path, &ChooserResponse::accepted(chosen));
                iced::exit()
            }
            ChooserMode::OpenFile => {
                let files: Vec<PathBuf> = selected.into_iter().filter(|p| !p.is_dir()).collect();
                if files.is_empty() {
                    if let Some(dir) = self
                        .active_tab()
                        .selection
                        .primary(&ordered)
                        .filter(|p| p.is_dir())
                    {
                        return self.navigate_active(dir);
                    }
                    self.status_notice = Some("Select a file to open".to_string());
                    return Task::none();
                }
                let chosen = if multiple {
                    files
                } else {
                    vec![files[0].clone()]
                };
                let _ = save_chooser_response(&resp_path, &ChooserResponse::accepted(chosen));
                iced::exit()
            }
            ChooserMode::SaveFile => {
                if filename_input.is_empty() {
                    self.status_notice = Some("Enter a filename to save".to_string());
                    return Task::none();
                }
                let target = if Path::new(&filename_input).is_absolute() {
                    PathBuf::from(&filename_input)
                } else {
                    current_dir.join(&filename_input)
                };
                if target.is_dir() {
                    return self.navigate_active(target);
                }
                if target.exists() && !force_overwrite {
                    if let Some(chooser) = &mut self.chooser {
                        chooser.confirm_overwrite = Some(target);
                    }
                    return Task::none();
                }
                let _ = save_chooser_response(&resp_path, &ChooserResponse::accepted(vec![target]));
                iced::exit()
            }
            ChooserMode::SaveFiles => {
                let target_dir = selected
                    .into_iter()
                    .find(|p| p.is_dir())
                    .unwrap_or(current_dir);
                let chosen: Vec<PathBuf> = if save_files.is_empty() {
                    vec![target_dir]
                } else {
                    save_files.into_iter().map(|f| target_dir.join(f)).collect()
                };
                let _ = save_chooser_response(&resp_path, &ChooserResponse::accepted(chosen));
                iced::exit()
            }
        }
    }

    fn persist_session(&self) {
        if self.chooser.is_some() {
            return;
        }
        let session = SessionState {
            tabs: self.panes[0]
                .tabs
                .iter()
                .map(|t| TabSession {
                    path: t.current_dir().to_path_buf(),
                    pinned: t.pinned,
                })
                .collect(),
            active_tab: self.panes[0].active_tab,
            dual_pane: self.dual_pane,
            split_orientation: self.split_orientation,
            secondary_tabs: self.panes[1]
                .tabs
                .iter()
                .map(|t| TabSession {
                    path: t.current_dir().to_path_buf(),
                    pinned: t.pinned,
                })
                .collect(),
            secondary_active_tab: self.panes[1].active_tab,
            workspaces: self.workspaces.clone(),
            recent_servers: self.recent_servers.clone(),
        };
        let prof = self.profile.clone();
        tokio::task::spawn_blocking(move || {
            let _ = save_session(prof.as_deref(), &session);
        });
    }
}

fn send_conflict_resolution(conflict: &PendingConflict, action: ConflictAction) {
    if let Ok(mut guard) = conflict.responder.lock()
        && let Some(tx) = guard.take()
    {
        let _ = tx.send(ConflictResolution {
            action,
            apply_to_all: conflict.apply_to_all,
        });
    }
}

fn default_extract_dest(archive: &Path, fallback_dir: &Path) -> PathBuf {
    let parent = archive
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| fallback_dir.to_path_buf());
    let stem_name = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "extracted".into());
    let (_, stem_end) = filename_stem_range(&stem_name, false);
    let folder_name: String = stem_name.chars().take(stem_end).collect();
    parent.join(if folder_name.is_empty() {
        "extracted".to_string()
    } else {
        folder_name
    })
}

fn spawn_extract_task(archive: PathBuf, dest: PathBuf, password: Option<String>) -> Task<Message> {
    let archive_ret = archive.clone();
    let dest_ret = dest.clone();
    Task::perform(
        async move {
            extract_archive_with_password(archive, dest.clone(), password)
                .await
                .map(|n| format!("Extracted {n} item(s) into {}", dest.display()))
                .map_err(|e| match e {
                    VfsError::PasswordRequired(msg) => ArchiveExtractError::PasswordRequired(msg),
                    other => ArchiveExtractError::Other(other.to_string()),
                })
        },
        move |result| Message::ArchiveExtractFinished {
            archive: archive_ret,
            dest_dir: dest_ret,
            result,
        },
    )
}

fn job_event_stream() -> impl iced::futures::Stream<Item = UiJobEvent> {
    stream::channel(64, async |mut output| {
        let (tx, mut rx) = mpsc::unbounded_channel::<JobEvent>();
        let _ = output.send(UiJobEvent::ChannelReady(tx)).await;

        while let Some(ev) = rx.recv().await {
            let ui_ev = match ev {
                JobEvent::Progress { job_id, progress } => {
                    UiJobEvent::Progress { job_id, progress }
                }
                JobEvent::Conflict(prompt) => UiJobEvent::Conflict {
                    job_id: prompt.job_id,
                    info: prompt.info,
                    responder: Arc::new(Mutex::new(Some(prompt.responder))),
                },
                JobEvent::Finished { job_id, result } => UiJobEvent::Finished { job_id, result },
            };
            if output.send(ui_ev).await.is_err() {
                break;
            }
        }
    })
}

fn watch_event_stream() -> impl iced::futures::Stream<Item = UiWatchEvent> {
    stream::channel(64, async |mut output| {
        let (sync_tx, mut sync_rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();
        let (changed_tx, mut changed_rx) = mpsc::unbounded_channel::<PathBuf>();
        let _ = output.send(UiWatchEvent::Ready(sync_tx)).await;

        let mut watcher = DirectoryWatcher::new(changed_tx).ok();

        loop {
            tokio::select! {
                Some(dirs) = sync_rx.recv() => {
                    if let Some(w) = &mut watcher {
                        w.sync_directories(&dirs);
                    }
                }
                Some(changed) = changed_rx.recv() => {
                    if output.send(UiWatchEvent::Changed(changed)).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    })
}

fn file_manager1_stream() -> impl iced::futures::Stream<Item = FileManager1Request> {
    stream::channel(32, async |mut output| {
        let (tx, mut rx) = mpsc::unbounded_channel::<FileManager1Request>();
        let Ok(_conn) = serve_file_manager1(tx).await else {
            std::future::pending::<()>().await;
            return;
        };
        while let Some(req) = rx.recv().await {
            if output.send(req).await.is_err() {
                break;
            }
        }
    })
}

#[allow(clippy::ptr_arg)]
fn ipc_event_stream(
    socket_path: &PathBuf,
) -> impl iced::futures::Stream<Item = IpcCommand> + use<> {
    let sock = socket_path.clone();
    stream::channel(32, async move |mut output| {
        let (tx, mut rx) = mpsc::unbounded_channel::<IpcCommand>();
        let sock_bg = sock.clone();
        tokio::spawn(async move {
            let _ = run_ipc_server(sock_bg, tx).await;
        });
        while let Some(cmd) = rx.recv().await {
            if output.send(cmd).await.is_err() {
                break;
            }
        }
    })
}

fn friendly_type_label(mime: &str, is_dir: bool) -> String {
    if is_dir {
        return "Folder".to_string();
    }
    match mime {
        "application/pdf" => "PDF Document".into(),
        "image/jpeg" => "JPEG Image".into(),
        "image/png" => "PNG Image".into(),
        "image/svg+xml" => "SVG Vector".into(),
        "image/webp" => "WebP Image".into(),
        "image/gif" => "GIF Image".into(),
        "image/bmp" => "BMP Image".into(),
        "image/tiff" => "TIFF Image".into(),
        "text/plain" => "Plain Text".into(),
        "text/markdown" => "Markdown".into(),
        "text/x-rust" | "text/rust" => "Rust Source".into(),
        "text/x-python" => "Python Script".into(),
        "text/javascript" | "application/javascript" => "JavaScript".into(),
        "text/typescript" => "TypeScript".into(),
        "text/html" => "HTML Document".into(),
        "text/css" => "Stylesheet".into(),
        "application/json" => "JSON Data".into(),
        "application/toml" | "text/x-toml" => "TOML Config".into(),
        "application/x-yaml" | "text/yaml" => "YAML Config".into(),
        "application/xml" | "text/xml" => "XML Document".into(),
        "application/x-shellscript" => "Shell Script".into(),
        "application/zip" => "ZIP Archive".into(),
        "application/x-tar" => "TAR Archive".into(),
        "application/gzip" => "GZip Archive".into(),
        "application/zstd" => "Zstd Archive".into(),
        "application/x-xz" => "XZ Archive".into(),
        "application/x-7z-compressed" => "7z Archive".into(),
        "application/vnd.rar" => "RAR Archive".into(),
        "audio/mpeg" => "MP3 Audio".into(),
        "audio/flac" => "FLAC Audio".into(),
        "audio/ogg" => "OGG Audio".into(),
        "audio/wav" => "WAV Audio".into(),
        "video/mp4" => "MP4 Video".into(),
        "video/x-matroska" => "MKV Video".into(),
        "video/webm" => "WebM Video".into(),
        "application/octet-stream" => "Binary File".into(),
        other => {
            if let Some((major, minor)) = other.split_once('/') {
                let clean = minor
                    .strip_prefix("x-")
                    .or_else(|| minor.strip_prefix("vnd."))
                    .unwrap_or(minor);
                match major {
                    "image" => format!("{} Image", clean.to_uppercase()),
                    "video" => format!("{} Video", clean.to_uppercase()),
                    "audio" => format!("{} Audio", clean.to_uppercase()),
                    "text" => format!("{} Text", clean.to_uppercase()),
                    _ => clean.to_string(),
                }
            } else {
                other.to_string()
            }
        }
    }
}

fn select_paths_in(selection: &mut SelectionState, paths: &[PathBuf]) {
    let Some((first, rest)) = paths.split_first() else {
        return;
    };
    selection.click(first.clone());
    for p in rest {
        if !selection.is_selected(p) {
            selection.ctrl_click(p.clone());
        }
    }
}

fn focus_main_window() -> Task<Message> {
    window::oldest().then(|id| id.map(window::gain_focus).unwrap_or_else(Task::none))
}

fn activate_window_by_id(id: window::Id, token: String) -> Task<Message> {
    let activate = window::run(id, move |win| {
        let _ = wayland_activation::activate_window_with_token(win, &token);
    })
    .discard();
    Task::batch([activate, window::gain_focus(id)])
}

fn focus_window_with_token(token: Option<String>) -> Task<Message> {
    match token {
        Some(tok) => window::oldest().then(move |id| match id {
            Some(win_id) => activate_window_by_id(win_id, tok.clone()),
            None => Task::none(),
        }),
        None => focus_main_window(),
    }
}

fn directory_permission_denied(path: &Path) -> bool {
    matches!(
        std::fs::read_dir(path),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    )
}

fn fallback_home_dir() -> PathBuf {
    dirs::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}
