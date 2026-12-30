use crate::app::{Message, QuickFm};
use crate::modals::MODAL_INPUT_ID;
use chrono::{DateTime, Local};
use humansize::{BINARY, format_size};
use iced::widget::{
    Id, button, checkbox, column, container, image, mouse_area, opaque, row, rule, scrollable,
    space, text, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Shadow, Theme, Vector};
use quickfm_core::{SidebarMode, ViewMode};
use quickfm_preview::{PreviewBody, QuickLookPreview};
use quickfm_search::{FileTypeCategory, fuzzy_rank_indices};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteMode {
    Commands,
    FrecencyJump,
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub label: String,
    pub hint: String,
    pub action: Message,
}

#[derive(Debug, Clone)]
pub struct FindFilesForm {
    pub name_pattern: String,
    pub content_regex: String,
    pub file_types: Vec<FileTypeCategory>,
    pub min_size_kb: String,
    pub max_size_kb: String,
    pub modified_days: String,
    pub global_scope: bool,
    pub respect_gitignore: bool,
    pub include_hidden: bool,
}

impl Default for FindFilesForm {
    fn default() -> Self {
        Self {
            name_pattern: String::new(),
            content_regex: String::new(),
            file_types: Vec::new(),
            min_size_kb: String::new(),
            max_size_kb: String::new(),
            modified_days: String::new(),
            global_scope: false,
            respect_gitignore: true,
            include_hidden: false,
        }
    }
}

/// Builds the full fuzzy-searchable command catalog for `Ctrl+Shift+P` or `Ctrl+P`.
pub fn build_palette_entries(app: &QuickFm, mode: PaletteMode, query: &str) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    match mode {
        PaletteMode::Commands => {
            entries.extend([
                cmd(
                    "View: Icon View",
                    "Ctrl+1",
                    Message::SetViewMode(ViewMode::Icon),
                ),
                cmd(
                    "View: Compact View",
                    "Ctrl+2",
                    Message::SetViewMode(ViewMode::Compact),
                ),
                cmd(
                    "View: Thumbnail View",
                    "Ctrl+3",
                    Message::SetViewMode(ViewMode::Thumbnail),
                ),
                cmd(
                    "View: Detailed List",
                    "Ctrl+4",
                    Message::SetViewMode(ViewMode::DetailedList),
                ),
                cmd(
                    "View: Miller Columns",
                    "Ctrl+5",
                    Message::SetViewMode(ViewMode::MillerColumns),
                ),
                cmd(
                    "Pane: Toggle Dual-Pane Split",
                    "F3",
                    Message::ToggleDualPane,
                ),
                cmd(
                    "Pane: Toggle Split Orientation (H/V)",
                    "Shift+F3",
                    Message::ToggleSplitOrientation,
                ),
                cmd("Pane: Cross-Pane Copy", "F5", Message::CrossPaneCopy),
                cmd("Pane: Cross-Pane Move", "F6", Message::CrossPaneMove),
                cmd("Sidebar: Toggle Visibility", "F9", Message::ToggleSidebar),
                cmd(
                    "Sidebar: Places & Bookmarks Mode",
                    "",
                    Message::SetSidebarMode(SidebarMode::Places),
                ),
                cmd(
                    "Sidebar: Directory Tree Mode",
                    "",
                    Message::SetSidebarMode(SidebarMode::Tree),
                ),
                cmd(
                    "Preview: Toggle Inspector Pane",
                    "Ctrl+I",
                    Message::TogglePreviewPane,
                ),
                cmd(
                    "Preview: Quick Look Selected",
                    "Space",
                    Message::OpenQuickLook,
                ),
                cmd(
                    "Search: Find Files Recursively...",
                    "Ctrl+Shift+F",
                    Message::OpenFindFilesModal,
                ),
                cmd(
                    "Jump: Teleport to Directory (Frecency)",
                    "Ctrl+P",
                    Message::OpenPalette(PaletteMode::FrecencyJump),
                ),
                cmd("Tab: New Tab", "Ctrl+T", Message::NewTab(app.active_pane)),
                cmd(
                    "Tab: Reopen Closed Tab",
                    "Ctrl+Shift+T",
                    Message::ReopenClosedTab,
                ),
                cmd(
                    "File: Create New Folder...",
                    "Ctrl+Shift+N",
                    Message::OpenCreateDirModal,
                ),
                cmd(
                    "File: Create Empty File...",
                    "",
                    Message::OpenCreateFileModal(None),
                ),
                cmd(
                    "File: Create Desktop Launcher (.desktop)...",
                    "",
                    Message::OpenCreateLauncherModal,
                ),
                cmd("File: Rename Selected", "F2", Message::StartInlineRename),
                cmd(
                    "File: Bulk Rename Studio...",
                    "",
                    Message::OpenBulkRenameModal,
                ),
                cmd(
                    "File: Properties & Checksums",
                    "Alt+Enter",
                    Message::OpenPropertiesModal,
                ),
                cmd(
                    "File: Open Current Folder in Terminal",
                    "F4",
                    Message::OpenTerminal,
                ),
                cmd(
                    "Admin: Open Current Folder in Admin Terminal",
                    "",
                    Message::OpenAdminTerminal,
                ),
                cmd("Edit: Undo Last Action", "Ctrl+Z", Message::Undo),
                cmd("Edit: Redo Action", "Ctrl+Shift+Z", Message::Redo),
                cmd("Edit: Select All", "Ctrl+A", Message::SelectAll),
                cmd(
                    "Edit: Select by Pattern...",
                    "Ctrl+S",
                    Message::OpenSelectPatternModal,
                ),
                cmd("Edit: Invert Selection", "", Message::InvertSelection),
                cmd(
                    "Bookmark: Toggle Bookmark for Current Folder",
                    "Ctrl+D",
                    Message::ToggleBookmarkCurrent,
                ),
                cmd(
                    "Workspace: Save Current Layout...",
                    "",
                    Message::OpenSaveWorkspaceModal,
                ),
                cmd(
                    "Filter: Toggle Hidden Files",
                    "Ctrl+H",
                    Message::ToggleHidden,
                ),
                cmd(
                    "Filter: Toggle Backup Files (~)",
                    "",
                    Message::ToggleBackupFiles,
                ),
                cmd("Sort: Toggle Group by Kind", "", Message::ToggleGroupByKind),
                cmd("Keymap: Toggle Vim Mode", "", Message::ToggleVimMode),
                cmd(
                    "Tools: Disk Usage Analyzer (Treemap)",
                    "",
                    Message::OpenDiskAnalyzer,
                ),
                cmd(
                    "Tools: Find Duplicate Files (BLAKE3)",
                    "",
                    Message::OpenDuplicatesModal,
                ),
                cmd(
                    "Tools: Toggle Embedded Terminal Drawer",
                    "Ctrl+`",
                    Message::ToggleTerminalDrawer,
                ),
                cmd("VFS: Open Trash (trash:///)", "", Message::OpenTrash),
                cmd(
                    "VFS: Open Recent Files (recent:///)",
                    "",
                    Message::OpenRecent,
                ),
                cmd(
                    "VFS: Open Starred Files (starred:///)",
                    "",
                    Message::OpenStarred,
                ),
                cmd(
                    "Network: Connect to Server...",
                    "Ctrl+K",
                    Message::OpenConnectServerModal,
                ),
                cmd(
                    "Archive: Compress Selected...",
                    "",
                    Message::OpenCompressModal,
                ),
                cmd(
                    "Archive: Compress Selected to .zip",
                    "",
                    Message::CompressSelected(quickfm_vfs::ArchiveFormat::Zip),
                ),
                cmd(
                    "Archive: Compress Selected to .tar.zst",
                    "",
                    Message::CompressSelected(quickfm_vfs::ArchiveFormat::TarZst),
                ),
                cmd(
                    "Folder: Reset View Settings to Global Defaults",
                    "",
                    Message::ResetCurrentFolderPref,
                ),
                cmd(
                    "Settings: Prune Stale Per-Folder Settings",
                    "",
                    Message::PruneStaleFolderPrefs,
                ),
                cmd(
                    "Theme: Sync with Desktop Portal",
                    "",
                    Message::SyncPortalTheme,
                ),
                cmd("Theme: Toggle Dark / Light Mode", "", Message::ToggleTheme),
                cmd("View: Zoom In", "Ctrl++", Message::ZoomIn),
                cmd("View: Zoom Out", "Ctrl+-", Message::ZoomOut),
                cmd("View: Reset Zoom (100%)", "Ctrl+0", Message::ZoomReset),
                cmd("Edit: Deselect All", "Ctrl+Shift+A", Message::DeselectAll),
                cmd(
                    "Settings: Preferences...",
                    "Ctrl+,",
                    Message::OpenPreferencesModal,
                ),
                cmd(
                    "Help: Keyboard Shortcuts...",
                    "F1",
                    Message::OpenShortcutsModal,
                ),
            ]);

            for pack in &app.themes {
                entries.push(cmd(
                    &format!("Theme: {}", pack.name),
                    if pack.is_dark { "dark" } else { "light" },
                    Message::SetThemePack(pack.id.clone()),
                ));
            }

            for (idx, ws) in app.workspaces.iter().enumerate() {
                entries.push(cmd(
                    &format!("Workspace: Switch to {}", ws.name),
                    "workspace",
                    Message::LoadWorkspace(idx),
                ));
            }
            for bm in &app.bookmarks {
                entries.push(cmd(
                    &format!("Bookmark: {}", bm.name),
                    &bm.path.display().to_string(),
                    Message::NavigateTo(bm.path.clone()),
                ));
            }
            for act in &app.custom_actions {
                entries.push(cmd(
                    &format!("Action: {}", act.name),
                    "custom action",
                    Message::RunCustomAction(act.clone()),
                ));
            }
        }
        PaletteMode::FrecencyJump => {
            // Open tabs across panes first
            for (p_idx, pane) in app.panes.iter().enumerate() {
                if p_idx == 1 && !app.dual_pane {
                    continue;
                }
                for (t_idx, tab) in pane.tabs.iter().enumerate() {
                    entries.push(PaletteEntry {
                        label: format!("[Tab] {}", tab.current_dir().display()),
                        hint: format!("Pane {} Tab {}", p_idx + 1, t_idx + 1),
                        action: Message::SelectTab(p_idx, t_idx),
                    });
                }
            }

            // Frecency-ranked directories
            for dir in app.frecency.query(query, 24) {
                entries.push(PaletteEntry {
                    label: dir.display().to_string(),
                    hint: "frecency".to_string(),
                    action: Message::NavigateTo(dir),
                });
            }

            // Places & bookmarks fallback
            for place in &app.places {
                let p_str = place.path.display().to_string();
                if !entries.iter().any(|e| e.label == p_str) {
                    entries.push(PaletteEntry {
                        label: p_str,
                        hint: place.name.clone(),
                        action: Message::NavigateTo(place.path.clone()),
                    });
                }
            }
        }
    }

    if mode == PaletteMode::FrecencyJump && query.trim().is_empty() {
        entries.truncate(16);
        return entries;
    }

    let ranked = fuzzy_rank_indices(&entries, query, |e| &e.label);
    ranked
        .into_iter()
        .take(16)
        .map(|(idx, _)| entries[idx].clone())
        .collect()
}

fn cmd(label: &str, hint: &str, action: Message) -> PaletteEntry {
    PaletteEntry {
        label: label.to_string(),
        hint: hint.to_string(),
        action,
    }
}

pub fn view_palette_overlay<'a>(
    app: &'a QuickFm,
    mode: PaletteMode,
    query: &'a str,
    selected_idx: usize,
) -> Element<'a, Message> {
    let entries = build_palette_entries(app, mode, query);
    let clamped = selected_idx.min(entries.len().saturating_sub(1));
    let title = match mode {
        PaletteMode::Commands => "Command Palette (Ctrl+Shift+P)",
        PaletteMode::FrecencyJump => "Quick Jump / Tabs (Ctrl+P)",
    };

    let mut list = column![].spacing(2);
    if entries.is_empty() {
        list = list.push(container(text("No matching entries").size(12)).padding(10));
    } else {
        for (idx, item) in entries.into_iter().enumerate() {
            let is_sel = idx == clamped;
            list = list.push(
                button(
                    row![
                        text(item.label).size(13).width(Length::Fill),
                        text(item.hint).size(11),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([6, 10])
                .style(if is_sel {
                    button::primary
                } else {
                    button::subtle
                })
                .on_press(Message::ExecutePaletteAction(Box::new(item.action))),
            );
        }
    }

    let card = mouse_area(
        container(
            column![
                text(title).size(13),
                text_input("Type to fuzzy-search...", query)
                    .id(Id::new(MODAL_INPUT_ID))
                    .on_input(Message::ModalInputChanged)
                    .on_submit(Message::ModalConfirm)
                    .padding([8, 10])
                    .size(14),
                rule::horizontal(1),
                scrollable(list).height(Length::Fixed(320.0)),
            ]
            .spacing(8),
        )
        .width(Length::Fixed(580.0))
        .padding(14)
        .style(card_style),
    )
    .on_press(Message::Noop);

    opaque(
        mouse_area(
            container(card)
                .center_x(Length::Fill)
                .padding(iced::Padding {
                    top: 72.0,
                    left: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .style(backdrop_style),
        )
        .on_press(Message::DismissModal),
    )
}

pub fn view_find_files_modal<'a>(
    form: &'a FindFilesForm,
    root: &std::path::Path,
    search_history: &'a [String],
) -> Element<'a, Message> {
    let scope_display = if form.global_scope {
        dirs::home_dir()
            .unwrap_or_else(|| root.to_path_buf())
            .display()
            .to_string()
    } else {
        root.display().to_string()
    };

    let scope_row = row![
        text("Scope:").size(12).width(Length::Fixed(120.0)),
        button(text("Current Folder").size(12))
            .padding([5, 10])
            .style(if !form.global_scope {
                button::primary
            } else {
                button::secondary
            })
            .on_press(Message::FindFormToggle("global", false)),
        button(text("Global (Home)").size(12))
            .padding([5, 10])
            .style(if form.global_scope {
                button::primary
            } else {
                button::secondary
            })
            .on_press(Message::FindFormToggle("global", true)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let mut types_row = row![text("File Types:").size(12).width(Length::Fixed(120.0))]
        .spacing(5)
        .align_y(Alignment::Center);
    for &cat in FileTypeCategory::ALL {
        let active = form.file_types.contains(&cat);
        types_row = types_row.push(
            button(text(cat.label()).size(11))
                .padding([4, 8])
                .style(if active {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press(Message::FindFormToggleType(cat)),
        );
    }

    let mut content = column![
        text(format!("Find Files in {scope_display}")).size(15),
        rule::horizontal(1),
        scope_row,
        row![
            text("Name / Glob:").size(12).width(Length::Fixed(120.0)),
            text_input("e.g. *.rs or report", &form.name_pattern)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::FindFormChanged("name", v))
                .on_submit(Message::ModalConfirm)
                .padding([6, 8])
                .size(13),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Content Regex:").size(12).width(Length::Fixed(120.0)),
            text_input("Optional grep pattern...", &form.content_regex)
                .on_input(|v| Message::FindFormChanged("content", v))
                .on_submit(Message::ModalConfirm)
                .padding([6, 8])
                .size(13),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        types_row,
        row![
            text("Min / Max KB:").size(12).width(Length::Fixed(120.0)),
            text_input("Min KB", &form.min_size_kb)
                .on_input(|v| Message::FindFormChanged("min_kb", v))
                .padding([6, 8])
                .size(12)
                .width(Length::FillPortion(1)),
            text_input("Max KB", &form.max_size_kb)
                .on_input(|v| Message::FindFormChanged("max_kb", v))
                .padding([6, 8])
                .size(12)
                .width(Length::FillPortion(1)),
            text_input("Days", &form.modified_days)
                .on_input(|v| Message::FindFormChanged("days", v))
                .padding([6, 8])
                .size(12)
                .width(Length::FillPortion(1)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            checkbox(form.respect_gitignore)
                .label("Respect .gitignore")
                .on_toggle(|b| Message::FindFormToggle("gitignore", b))
                .size(15),
            checkbox(form.include_hidden)
                .label("Include hidden files")
                .on_toggle(|b| Message::FindFormToggle("hidden", b))
                .size(15),
        ]
        .spacing(16),
    ]
    .spacing(10);

    if !search_history.is_empty() {
        let mut hist_row = row![text("Recent:").size(11.5)]
            .spacing(5)
            .align_y(Alignment::Center);
        for item in search_history.iter().take(6) {
            hist_row = hist_row.push(
                button(text(item.as_str()).size(11))
                    .padding([3, 7])
                    .style(button::subtle)
                    .on_press(Message::FindFormPickHistory(item.clone())),
            );
        }
        hist_row = hist_row.push(space::horizontal()).push(
            button(text("Clear").size(10.5))
                .padding([3, 6])
                .style(button::text)
                .on_press(Message::FindFormClearHistory),
        );
        content = content.push(rule::horizontal(1)).push(hist_row);
    }

    content = content.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(13))
                .padding([6, 14])
                .style(button::secondary)
                .on_press(Message::DismissModal),
            button(text("Search").size(13))
                .padding([6, 14])
                .style(button::primary)
                .on_press(Message::ModalConfirm),
        ]
        .spacing(8),
    );

    let card = mouse_area(
        container(content)
            .width(Length::Fixed(610.0))
            .padding(16)
            .style(card_style),
    )
    .on_press(Message::Noop);

    opaque(
        mouse_area(
            container(card)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(backdrop_style),
        )
        .on_press(Message::DismissModal),
    )
}

pub fn view_quick_look_modal<'a>(
    preview: Option<&'a QuickLookPreview>,
    loading: bool,
    zoom: f32,
) -> Element<'a, Message> {
    let header_title = preview.map(|p| p.name.as_str()).unwrap_or("Quick Look");

    let mut header = row![
        button(text("◀").size(11))
            .padding([3, 8])
            .style(button::secondary)
            .on_press(Message::QuickLookStep(-1)),
        button(text("▶").size(11))
            .padding([3, 8])
            .style(button::secondary)
            .on_press(Message::QuickLookStep(1)),
        text(header_title).size(15),
        space::horizontal(),
    ]
    .align_y(Alignment::Center);
    if matches!(preview.map(|p| &p.body), Some(PreviewBody::Image { .. })) {
        header = header
            .push(
                button(text("-").size(12))
                    .padding([3, 8])
                    .style(button::secondary)
                    .on_press(Message::QuickLookZoom(-0.25)),
            )
            .push(text(format!("{}%", (zoom * 100.0).round() as u32)).size(11))
            .push(
                button(text("+").size(12))
                    .padding([3, 8])
                    .style(button::secondary)
                    .on_press(Message::QuickLookZoom(0.25)),
            );
    }
    header = header
        .push(
            button(text("Open").size(11))
                .padding([4, 9])
                .style(button::primary)
                .on_press(Message::QuickLookOpen),
        )
        .push(
            button(text("Rename").size(11))
                .padding([4, 9])
                .style(button::secondary)
                .on_press(Message::QuickLookRename),
        )
        .push(
            button(text("Trash").size(11))
                .padding([4, 9])
                .style(button::danger)
                .on_press(Message::QuickLookTrash),
        )
        .push(
            button(text("Close (Esc)").size(11))
                .padding([4, 10])
                .style(button::secondary)
                .on_press(Message::DismissModal),
        );

    let body: Element<'a, Message> = if loading {
        container(text("Loading preview...").size(13))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(p) = preview {
        render_preview_content(p, zoom, 640.0)
    } else {
        container(text("No preview available").size(13))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    };

    let card = mouse_area(
        container(
            column![header.spacing(6), rule::horizontal(1), body]
                .spacing(8)
                .height(Length::Fixed(580.0)),
        )
        .width(Length::Fixed(820.0))
        .padding(14)
        .style(card_style),
    )
    .on_press(Message::Noop);

    opaque(
        mouse_area(
            container(card)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(backdrop_style),
        )
        .on_press(Message::DismissModal),
    )
}

/// Renders the right-side toggleable Inspector / Preview Pane (`Ctrl+I`).
pub fn view_inspector_pane<'a>(
    preview: Option<&'a QuickLookPreview>,
    loading: bool,
    selected_path: Option<PathBuf>,
) -> Element<'a, Message> {
    let mut header =
        row![text("INSPECTOR").size(11), space::horizontal()].align_y(Alignment::Center);
    if selected_path.is_some() {
        header = header.push(
            button(text("Quick Look").size(10))
                .padding([2, 6])
                .style(button::subtle)
                .on_press(Message::OpenQuickLook),
        );
    }
    header = header.push(
        button(text("x").size(11))
            .padding([2, 5])
            .style(button::text)
            .on_press(Message::TogglePreviewPane),
    );

    let body: Element<'a, Message> = if loading {
        container(text("Loading preview...").size(12))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(p) = preview {
        render_preview_content(p, 1.0, 270.0)
    } else {
        container(text("Select a file to inspect").size(12))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    };

    container(
        column![header.spacing(4), rule::horizontal(1), body]
            .spacing(6)
            .padding([8, 8]),
    )
    .width(Length::Fixed(310.0))
    .height(Length::Fill)
    .into()
}

pub fn render_preview_content<'a>(
    preview: &'a QuickLookPreview,
    zoom: f32,
    base_img_px: f32,
) -> Element<'a, Message> {
    let created_part = preview
        .created
        .map(|c| format!(" • Created: {}", fmt_time(Some(c))))
        .unwrap_or_default();
    let mut meta = column![
        text(&preview.name).size(13),
        text(format!(
            "Size: {} • Perms: {} • Modified: {}{created_part}",
            format_size(preview.size, BINARY),
            preview.permissions,
            fmt_time(preview.modified),
        ))
        .size(11),
    ]
    .spacing(3);

    if let Some(target) = &preview.symlink_target {
        meta = meta.push(text(format!("Symlink -> {}", target.display())).size(11));
    }

    let detail: Element<'a, Message> = match &preview.body {
        PreviewBody::Image {
            png_bytes,
            width,
            height,
            color_info,
        } => {
            let scaled = (base_img_px * zoom).clamp(120.0, 1400.0);
            let handle = image::Handle::from_bytes(png_bytes.clone());
            scrollable(
                column![
                    text(format!("{width} x {height} px • {color_info}")).size(11),
                    container(
                        image::Image::new(handle)
                            .width(Length::Fixed(scaled))
                            .height(Length::Fixed(scaled))
                    )
                    .center_x(Length::Fill),
                ]
                .spacing(6),
            )
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
        }
        PreviewBody::Code {
            language,
            lines,
            truncated,
        } => {
            let mut code_col = column![
                text(format!(
                    "{language}{}",
                    if *truncated { " (head preview)" } else { "" }
                ))
                .size(11)
            ]
            .spacing(1);

            for line in lines.iter().take(240) {
                let mut r = row![
                    text(format!("{:>4} ", line.line_number))
                        .font(Font::MONOSPACE)
                        .size(11)
                ];
                for span in &line.spans {
                    let (cr, cg, cb) = span.rgb;
                    r = r.push(
                        text(&span.text)
                            .font(Font::MONOSPACE)
                            .size(11)
                            .color(Color::from_rgb8(cr, cg, cb)),
                    );
                }
                code_col = code_col.push(r);
            }
            scrollable(code_col)
                .height(Length::Fill)
                .width(Length::Fill)
                .into()
        }
        PreviewBody::Archive {
            format,
            total_entries,
            total_uncompressed,
            entries,
        } => {
            let mut list = column![
                text(format!(
                    "{format} • {total_entries} entries ({} uncompressed)",
                    format_size(*total_uncompressed, BINARY)
                ))
                .size(12),
                rule::horizontal(1),
            ]
            .spacing(3);
            for item in entries.iter().take(180) {
                let tag = if item.is_dir { "[D]" } else { "   " };
                list = list.push(
                    row![
                        text(format!("{tag} {}", item.name))
                            .font(Font::MONOSPACE)
                            .size(11)
                            .width(Length::Fill),
                        text(if item.is_dir {
                            "--".to_string()
                        } else {
                            format_size(item.size, BINARY)
                        })
                        .size(11),
                    ]
                    .spacing(6),
                );
            }
            scrollable(list)
                .height(Length::Fill)
                .width(Length::Fill)
                .into()
        }
        PreviewBody::Directory {
            item_count,
            sample_names,
        } => {
            let mut list =
                column![text(format!("Directory • {item_count} items")).size(12)].spacing(3);
            for name in sample_names {
                list = list.push(text(format!("  • {name}")).size(12));
            }
            scrollable(list)
                .height(Length::Fill)
                .width(Length::Fill)
                .into()
        }
        PreviewBody::Binary { hex_head } => scrollable(
            column![
                text("Binary File (first 512 bytes)").size(11),
                text(hex_head).font(Font::MONOSPACE).size(11),
            ]
            .spacing(4),
        )
        .height(Length::Fill)
        .width(Length::Fill)
        .into(),
    };

    column![meta, rule::horizontal(1), detail]
        .spacing(8)
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

fn backdrop_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.55))),
        ..Default::default()
    }
}

fn card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(palette.background.weak.color)),
        text_color: Some(palette.background.weak.text),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 8.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
        },
        snap: true,
    }
}

fn fmt_time(ts: Option<SystemTime>) -> String {
    match ts {
        Some(t) => {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        }
        None => "--".to_string(),
    }
}
