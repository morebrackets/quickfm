use crate::app::{
    ActiveDropdown, ActiveModal, ArchivePasswordModalState, CompressModalState, ConnectServerState,
    ContextMenuState, CreateLauncherState, ExtractToModalState, Message, OpenWithModalState,
    PendingConflict, QuickFm, ServerProtocol,
};
use crate::palette::{
    PaletteMode, view_find_files_modal, view_palette_overlay, view_quick_look_modal,
};
use crate::preferences::{view_preferences_modal, view_shortcuts_modal};
use crate::tools::{view_bulk_rename_modal, view_properties_modal};
use crate::ui_icons::{IconTone, UiIcon, icon};
use crate::ui_theme::{self, UiPalette};
use crate::utilities::{view_disk_analyzer_modal, view_duplicates_modal};
use chrono::{DateTime, Local};
use humansize::{BINARY, format_size};
use iced::widget::{
    Id, button, checkbox, column, container, mouse_area, opaque, row, rule, scrollable, space,
    text, text_input,
};
use iced::{Alignment, Background, Color, Element, Length, Padding, Point, Theme};
use quickfm_core::{ConflictAction, FileTemplate, KeymapMode};
use quickfm_linux::{CustomAction, DesktopApp, apps_for_mime};
use quickfm_vfs::{ArchiveFormat, is_browsable_archive, is_extractable_archive};
use std::path::PathBuf;
use std::time::SystemTime;

pub const MODAL_INPUT_ID: &str = "modal-primary-input";

pub fn view_modal_overlay<'a>(
    app: &'a QuickFm,
    modal: &'a ActiveModal,
    templates: &'a [FileTemplate],
) -> Element<'a, Message> {
    match modal {
        ActiveModal::Palette {
            mode,
            query,
            selected,
        } => return view_palette_overlay(app, *mode, query, *selected),
        ActiveModal::FindFiles(form) => {
            return view_find_files_modal(
                form,
                app.active_tab().current_dir(),
                &app.config.search_history,
            );
        }
        ActiveModal::QuickLook { zoom } => {
            return view_quick_look_modal(app.preview_data.as_ref(), app.preview_loading, *zoom);
        }
        ActiveModal::BulkRename(state) => return view_bulk_rename_modal(state),
        ActiveModal::Properties(state) => {
            let matching = apps_for_mime(&app.desktop_apps, &state.mime_type);
            return view_properties_modal(state, &matching);
        }
        ActiveModal::DiskAnalyzer(state) => return view_disk_analyzer_modal(state),
        ActiveModal::Duplicates(state) => return view_duplicates_modal(state),
        ActiveModal::Preferences(state) => return view_preferences_modal(app, state),
        ActiveModal::Shortcuts => return view_shortcuts_modal(),
        ActiveModal::ConnectServer(state) => return view_connect_server_modal(app, state),
        ActiveModal::OpenWith(state) => return view_open_with_modal(app, state),
        ActiveModal::Compress(state) => return view_compress_modal(state),
        ActiveModal::ExtractTo(state) => return view_extract_to_modal(state),
        ActiveModal::ArchivePassword(state) => return view_archive_password_modal(state),
        ActiveModal::CreateLauncher(state) => return view_create_launcher_modal(state),
        _ => {}
    }

    let dialog: Element<'a, Message> = match modal {
        ActiveModal::CreateDir { name } => view_text_prompt(
            "Create New Folder",
            "Folder name...",
            name,
            "Create",
            Message::ModalInputChanged,
            Message::ModalConfirm,
        ),
        ActiveModal::CreateFile { name, template } => {
            let title = match template {
                Some(t) => format!(
                    "New File from {}",
                    t.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
                None => "Create Empty File".to_string(),
            };
            view_text_prompt(
                &title,
                "File name...",
                name,
                "Create",
                Message::ModalInputChanged,
                Message::ModalConfirm,
            )
        }
        ActiveModal::CreateSymlink { target, link_name } => {
            let content = column![
                text("Create Symbolic Link").size(16),
                rule::horizontal(1).style(ui_theme::hairline_rule),
                text(format!("Target: {}", target.display()))
                    .size(12)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_secondary),
                    }),
                text_input("Link name...", link_name)
                    .id(Id::new(MODAL_INPUT_ID))
                    .on_input(Message::ModalInputChanged)
                    .on_submit(Message::ModalConfirm)
                    .style(ui_theme::pill_input)
                    .padding([9, 12])
                    .size(13),
                row![
                    space::horizontal(),
                    button(text("Cancel").size(13))
                        .padding([7, 16])
                        .style(ui_theme::secondary_cta_btn)
                        .on_press(Message::DismissModal),
                    button(text("Create Link").size(13))
                        .padding([7, 16])
                        .style(ui_theme::primary_cta_btn)
                        .on_press(Message::ModalConfirm),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(14);

            modal_card(content.into(), 460.0)
        }
        ActiveModal::ConfirmPermanentDelete { targets } => {
            let preview_list: String = targets
                .iter()
                .take(5)
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| p.display().to_string())
                })
                .collect::<Vec<_>>()
                .join(", ");
            let extra = if targets.len() > 5 {
                format!(" and {} more", targets.len() - 5)
            } else {
                String::new()
            };

            let content = column![
                text("Permanently Delete Items?").size(16),
                rule::horizontal(1).style(ui_theme::hairline_rule),
                text(format!(
                    "This will permanently erase {} item(s) and cannot be undone:",
                    targets.len()
                ))
                .size(13)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_secondary),
                }),
                container(text(format!("{preview_list}{extra}")).size(12.5))
                    .padding([8, 10])
                    .width(Length::Fill)
                    .style(ui_theme::breadcrumb_bar),
                row![
                    space::horizontal(),
                    button(text("Cancel").size(13))
                        .padding([7, 16])
                        .style(ui_theme::secondary_cta_btn)
                        .on_press(Message::DismissModal),
                    button(text("Delete Permanently").size(13))
                        .padding([7, 16])
                        .style(ui_theme::danger_cta_btn)
                        .on_press(Message::ModalConfirm),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(14);

            modal_card(content.into(), 470.0)
        }
        ActiveModal::SelectByPattern { pattern } => view_text_prompt(
            "Select by Pattern",
            "e.g. *.rs or report*",
            pattern,
            "Select",
            Message::ModalInputChanged,
            Message::ModalConfirm,
        ),
        ActiveModal::SaveWorkspace { name } => view_text_prompt(
            "Save Workspace Layout",
            "Workspace name (e.g. Dev, Media)...",
            name,
            "Save",
            Message::ModalInputChanged,
            Message::ModalConfirm,
        ),
        ActiveModal::RenameBookmark { name, .. } => view_text_prompt(
            "Rename Bookmark",
            "Bookmark name...",
            name,
            "Rename",
            Message::ModalInputChanged,
            Message::ModalConfirm,
        ),
        ActiveModal::Conflict(conflict) => view_conflict_dialog(conflict),
        ActiveModal::Palette { .. }
        | ActiveModal::FindFiles(_)
        | ActiveModal::QuickLook { .. }
        | ActiveModal::BulkRename(_)
        | ActiveModal::Properties(_)
        | ActiveModal::DiskAnalyzer(_)
        | ActiveModal::Duplicates(_)
        | ActiveModal::Preferences(_)
        | ActiveModal::Shortcuts
        | ActiveModal::ConnectServer(_)
        | ActiveModal::OpenWith(_)
        | ActiveModal::Compress(_)
        | ActiveModal::ExtractTo(_)
        | ActiveModal::ArchivePassword(_)
        | ActiveModal::CreateLauncher(_) => space().into(),
    };

    let _ = templates;

    opaque(
        mouse_area(
            container(dialog)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
        )
        .on_press(Message::DismissModal),
    )
}

fn view_text_prompt<'a>(
    title: &str,
    placeholder: &str,
    value: &str,
    confirm_label: &str,
    on_input: fn(String) -> Message,
    on_confirm: Message,
) -> Element<'a, Message> {
    let content = column![
        text(title.to_string()).size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        text_input(placeholder, value)
            .id(Id::new(MODAL_INPUT_ID))
            .on_input(on_input)
            .on_submit(on_confirm.clone())
            .style(ui_theme::pill_input)
            .padding([9, 12])
            .size(13),
        row![
            space::horizontal(),
            button(text("Cancel").size(13))
                .padding([7, 16])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text(confirm_label.to_string()).size(13))
                .padding([7, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(on_confirm),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(14);

    modal_card(content.into(), 430.0)
}

fn view_conflict_dialog(conflict: &PendingConflict) -> Element<'_, Message> {
    let info = &conflict.info;
    let src_col = container(
        column![
            text("Source (Incoming)").size(13),
            text(info.source.display().to_string())
                .size(11)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_secondary),
                }),
            text(format!("Size: {}", format_size(info.source_size, BINARY))).size(12),
            text(format!("Modified: {}", fmt_time(info.source_modified))).size(12),
        ]
        .spacing(4),
    )
    .padding(12)
    .width(Length::FillPortion(1))
    .style(ui_theme::breadcrumb_bar);

    let dst_col = container(
        column![
            text("Destination (Existing)").size(13),
            text(info.dest.display().to_string())
                .size(11)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_secondary),
                }),
            text(format!("Size: {}", format_size(info.dest_size, BINARY))).size(12),
            text(format!("Modified: {}", fmt_time(info.dest_modified))).size(12),
        ]
        .spacing(4),
    )
    .padding(12)
    .width(Length::FillPortion(1))
    .style(ui_theme::breadcrumb_bar);

    let content = column![
        text("File Conflict").size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        text("An item with the same name already exists in the destination:")
            .size(13)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_secondary),
            }),
        row![src_col, dst_col].spacing(10),
        checkbox(conflict.apply_to_all)
            .label("Apply this choice to all remaining conflicts")
            .on_toggle(Message::ConflictApplyAllToggled)
            .size(16),
        row![
            button(text("Overwrite").size(12))
                .padding([7, 12])
                .style(ui_theme::danger_cta_btn)
                .on_press(Message::ResolveConflict(ConflictAction::Overwrite)),
            button(text("If Newer").size(12))
                .padding([7, 12])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::ResolveConflict(ConflictAction::OverwriteIfNewer)),
            button(text("Auto-Rename").size(12))
                .padding([7, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::ResolveConflict(ConflictAction::AutoRename)),
            button(text("Skip").size(12))
                .padding([7, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::ResolveConflict(ConflictAction::Skip)),
            space::horizontal(),
            button(text("Cancel Job").size(12))
                .padding([7, 10])
                .style(|t, s| ui_theme::menu_row_btn(t, s, false))
                .on_press(Message::ResolveConflict(ConflictAction::Cancel)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(14);

    modal_card(content.into(), 590.0)
}

#[allow(clippy::too_many_arguments)]
pub fn view_context_menu<'a>(
    menu: &'a ContextMenuState,
    has_clipboard: bool,
    show_containing_folder: bool,
    in_recent_view: bool,
    target_is_starred: bool,
    target_is_bookmarked: bool,
    current_dir_is_bookmarked: bool,
    templates: &'a [FileTemplate],
    open_with_apps: &[&'a DesktopApp],
    custom_actions: &[&'a CustomAction],
    window_size: iced::Size,
) -> Element<'a, Message> {
    let mut items = column![].spacing(2);

    if let Some((pane_idx, tab_idx)) = menu.tab_target {
        items = items.push(menu_item(
            "Duplicate Tab",
            None,
            Message::DuplicateTab(pane_idx, tab_idx),
        ));
        items = items.push(menu_item(
            "Pin / Unpin Tab",
            None,
            Message::TogglePinTab(pane_idx, tab_idx),
        ));
        items = items.push(menu_item(
            "Move Tab to Other Pane",
            None,
            Message::MoveTabToOtherPane(pane_idx, tab_idx),
        ));
        items = items.push(menu_divider());
        items = items.push(menu_item(
            "Close Other Tabs",
            None,
            Message::CloseOtherTabs(pane_idx, tab_idx),
        ));
        items = items.push(menu_item(
            "Close Tabs to Right",
            None,
            Message::CloseTabsToRight(pane_idx, tab_idx),
        ));
        items = items.push(menu_item_danger(
            "Close Tab",
            Some("Ctrl+W"),
            Message::CloseTab(pane_idx, tab_idx),
        ));
    } else if menu.is_bookmark
        && let Some(bm_path) = &menu.target
    {
        items = items.push(menu_item(
            "Open",
            None,
            Message::NavigateTo(bm_path.clone()),
        ));
        items = items.push(menu_item(
            "Open in New Tab",
            None,
            Message::OpenPathInNewTab(bm_path.clone()),
        ));
        items = items.push(menu_divider());
        items = items.push(menu_item(
            "Rename Bookmark...",
            None,
            Message::OpenRenameBookmarkModal(bm_path.clone()),
        ));
        items = items.push(menu_item_danger(
            "Delete Bookmark",
            None,
            Message::RemoveBookmark(bm_path.clone()),
        ));
    } else if let Some(target) = &menu.target {
        items = items.push(menu_item("Open", Some("Enter"), Message::OpenSelected));
        items = items.push(menu_item(
            "Quick Look",
            Some("Space"),
            Message::OpenQuickLook,
        ));
        items = items.push(menu_item(
            "Properties",
            Some("Alt+Enter"),
            Message::OpenPropertiesModal,
        ));
        if show_containing_folder {
            items = items.push(menu_item(
                "Open Containing Folder",
                None,
                Message::OpenContainingFolder(target.clone()),
            ));
        }
        if in_recent_view {
            items = items.push(menu_item(
                "Remove from Recent",
                None,
                Message::RemoveRecentPath(target.clone()),
            ));
        }
        items = items.push(menu_item(
            if target_is_starred {
                "Remove from Starred"
            } else {
                "Add to Starred"
            },
            None,
            Message::ToggleStarPath(target.clone()),
        ));
        if menu.target_is_dir {
            items = items.push(menu_item(
                "Open in New Tab",
                None,
                Message::OpenPathInNewTab(target.clone()),
            ));
            items = items.push(menu_item(
                if target_is_bookmarked {
                    "Remove from Bookmarks"
                } else {
                    "Add to Bookmarks"
                },
                None,
                Message::ToggleBookmarkPath(target.clone()),
            ));
        } else {
            if !open_with_apps.is_empty() {
                items = items.push(section_heading("OPEN WITH"));
                for app in open_with_apps.iter().take(4) {
                    items = items.push(menu_item(
                        &app.name,
                        None,
                        Message::OpenWithDesktopApp((*app).clone()),
                    ));
                }
            }
            items = items.push(menu_item(
                "Open With Other Application...",
                None,
                Message::OpenWithDialog(target.clone()),
            ));
        }
        if !custom_actions.is_empty() {
            items = items.push(section_heading("ACTIONS"));
            for act in custom_actions.iter().take(4) {
                items = items.push(menu_item(
                    &act.name,
                    None,
                    Message::RunCustomAction((*act).clone()),
                ));
            }
        }
        items = items.push(menu_divider());
        if is_extractable_archive(target) {
            if is_browsable_archive(target) {
                items = items.push(menu_item(
                    "Browse Archive",
                    None,
                    Message::BrowseArchive(target.clone()),
                ));
            }
            items = items.push(menu_item(
                "Extract Here",
                None,
                Message::ExtractArchiveHere(target.clone()),
            ));
            items = items.push(menu_item(
                "Extract To...",
                None,
                Message::OpenExtractToModal(target.clone()),
            ));
        } else {
            items = items.push(menu_item("Compress...", None, Message::OpenCompressModal));
            items = items.push(menu_item(
                "Compress to .zip",
                None,
                Message::CompressSelected(ArchiveFormat::Zip),
            ));
        }
        items = items.push(menu_divider());
        items = items.push(menu_item("Cut", Some("Ctrl+X"), Message::CutSelected));
        items = items.push(menu_item("Copy", Some("Ctrl+C"), Message::CopySelected));
        if has_clipboard {
            items = items.push(menu_item("Paste", Some("Ctrl+V"), Message::Paste));
        }
        items = items.push(menu_divider());
        items = items.push(menu_item("Rename", Some("F2"), Message::StartInlineRename));
        items = items.push(menu_item(
            "Bulk Rename Studio...",
            None,
            Message::OpenBulkRenameModal,
        ));
        items = items.push(menu_item(
            "Create Symlink...",
            None,
            Message::OpenCreateSymlinkModal,
        ));
        items = items.push(menu_item("Copy Path", None, Message::CopySelectedPaths));
        items = items.push(menu_divider());
        items = items.push(menu_item(
            "Move to Trash",
            Some("Del"),
            Message::TrashSelected,
        ));
        items = items.push(menu_item_danger(
            "Delete Permanently",
            Some("Shift+Del"),
            Message::RequestPermanentDelete,
        ));
        items = items.push(menu_divider());
        items = items.push(menu_item(
            "Open in Terminal",
            Some("F4"),
            Message::OpenTerminal,
        ));
        items = items.push(menu_item(
            "Open in Admin Terminal",
            None,
            Message::OpenAdminTerminal,
        ));
    } else {
        items = items.push(menu_item(
            "New Folder...",
            Some("Ctrl+Shift+N"),
            Message::OpenCreateDirModal,
        ));
        items = items.push(menu_item(
            "New Empty File...",
            None,
            Message::OpenCreateFileModal(None),
        ));
        items = items.push(menu_item(
            "New Desktop Launcher...",
            None,
            Message::OpenCreateLauncherModal,
        ));
        if !templates.is_empty() {
            items = items.push(menu_divider());
            items = items.push(section_heading("CREATE FROM TEMPLATE"));
            for tmpl in templates.iter().take(6) {
                items = items.push(menu_item(
                    &tmpl.label,
                    None,
                    Message::OpenCreateFileModal(Some(tmpl.path.clone())),
                ));
            }
        }
        items = items.push(menu_divider());
        if has_clipboard {
            items = items.push(menu_item("Paste", Some("Ctrl+V"), Message::Paste));
        }
        items = items.push(menu_item("Select All", Some("Ctrl+A"), Message::SelectAll));
        items = items.push(menu_item(
            "Select by Pattern...",
            Some("Ctrl+S"),
            Message::OpenSelectPatternModal,
        ));
        items = items.push(menu_item(
            "Invert Selection",
            None,
            Message::InvertSelection,
        ));
        items = items.push(menu_divider());
        items = items.push(menu_item(
            "Disk Usage Analyzer...",
            None,
            Message::OpenDiskAnalyzer,
        ));
        items = items.push(menu_item(
            "Find Duplicate Files...",
            None,
            Message::OpenDuplicatesModal,
        ));
        items = items.push(menu_item(
            if current_dir_is_bookmarked {
                "Remove Folder Bookmark"
            } else {
                "Bookmark This Folder"
            },
            Some("Ctrl+D"),
            Message::ToggleBookmarkCurrent,
        ));
        items = items.push(menu_item(
            "Open in Terminal",
            Some("F4"),
            Message::OpenTerminal,
        ));
        items = items.push(menu_item(
            "Open in Admin Terminal",
            None,
            Message::OpenAdminTerminal,
        ));
        items = items.push(menu_item("Refresh", Some("F5"), Message::Refresh));
    }

    let menu_width = 252.0_f32;
    let est_height = if menu.is_bookmark {
        165.0_f32
    } else {
        380.0_f32
    };
    let x = menu
        .position
        .x
        .clamp(8.0, (window_size.width - menu_width - 8.0).max(8.0));
    let y = menu
        .position
        .y
        .clamp(8.0, (window_size.height - est_height - 8.0).max(8.0));

    let popup = mouse_area(
        container(items)
            .width(Length::Fixed(menu_width))
            .padding(6)
            .style(ui_theme::card_popover),
    )
    .on_press(Message::Noop);

    let positioned = container(popup)
        .padding(Padding {
            top: y,
            left: x,
            right: 0.0,
            bottom: 0.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    mouse_area(positioned)
        .on_press(Message::DismissContextMenu)
        .on_right_press(Message::DismissContextMenu)
        .into()
}

fn section_heading<'a>(label: &str) -> Element<'a, Message> {
    container(
        text(label.to_string())
            .size(10)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_muted),
            }),
    )
    .padding([5, 10])
    .into()
}

fn menu_divider<'a>() -> Element<'a, Message> {
    container(rule::horizontal(1).style(ui_theme::hairline_rule))
        .padding([3, 4])
        .into()
}

fn menu_item<'a>(label: &str, shortcut: Option<&str>, msg: Message) -> Element<'a, Message> {
    let mut r = row![text(label.to_string()).size(12.5)].align_y(Alignment::Center);
    if let Some(sc) = shortcut {
        r = r
            .push(space::horizontal())
            .push(
                text(sc.to_string())
                    .size(11)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_muted),
                    }),
            );
    }
    button(r)
        .width(Length::Fill)
        .padding([6, 10])
        .style(|t, s| ui_theme::menu_row_btn(t, s, false))
        .on_press(msg)
        .into()
}

fn menu_item_danger<'a>(label: &str, shortcut: Option<&str>, msg: Message) -> Element<'a, Message> {
    let mut r = row![text(label.to_string()).size(12.5)].align_y(Alignment::Center);
    if let Some(sc) = shortcut {
        r = r
            .push(space::horizontal())
            .push(
                text(sc.to_string())
                    .size(11)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_muted),
                    }),
            );
    }
    button(r)
        .width(Length::Fill)
        .padding([6, 10])
        .style(|t, s| ui_theme::menu_row_btn(t, s, true))
        .on_press(msg)
        .into()
}

fn menu_toggle<'a>(
    label: &str,
    checked: bool,
    shortcut: Option<&str>,
    msg: Message,
) -> Element<'a, Message> {
    let check_el: Element<'a, Message> = if checked {
        icon(UiIcon::Check, 13.0, IconTone::Accent)
    } else {
        space().width(Length::Fixed(13.0)).into()
    };

    let mut r = row![check_el, text(label.to_string()).size(12.5)]
        .spacing(8)
        .align_y(Alignment::Center);

    if let Some(sc) = shortcut {
        r = r
            .push(space::horizontal())
            .push(
                text(sc.to_string())
                    .size(11)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_muted),
                    }),
            );
    }

    button(r)
        .width(Length::Fill)
        .padding([6, 10])
        .style(|t, s| ui_theme::menu_row_btn(t, s, false))
        .on_press(msg)
        .into()
}

fn modal_card<'a>(inner: Element<'a, Message>, width: f32) -> Element<'a, Message> {
    mouse_area(
        container(inner)
            .width(Length::Fixed(width))
            .padding(20)
            .style(ui_theme::card_popover),
    )
    .on_press(Message::Noop)
    .into()
}

fn fmt_time(ts: Option<SystemTime>) -> String {
    match ts {
        Some(t) => {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M:%S").to_string()
        }
        None => "--".to_string(),
    }
}

pub fn view_dropdown_overlay<'a>(
    app: &'a QuickFm,
    dropdown: &'a ActiveDropdown,
    back_items: &[(usize, PathBuf)],
    forward_items: &[(usize, PathBuf)],
) -> Element<'a, Message> {
    let mut list = column![].spacing(2);
    let (popup_width, left_offset, top_offset) = match dropdown {
        ActiveDropdown::BackHistory => {
            list = list.push(section_heading("BACK HISTORY"));
            for (idx, path) in back_items.iter().take(12) {
                list = list.push(menu_item(
                    &path.display().to_string(),
                    None,
                    Message::JumpHistory(*idx),
                ));
            }
            (300.0, 12.0, 52.0)
        }
        ActiveDropdown::ForwardHistory => {
            list = list.push(section_heading("FORWARD HISTORY"));
            for (idx, path) in forward_items.iter().take(12) {
                list = list.push(menu_item(
                    &path.display().to_string(),
                    None,
                    Message::JumpHistory(*idx),
                ));
            }
            (300.0, 48.0, 52.0)
        }
        ActiveDropdown::Workspaces => {
            list = list.push(section_heading("WORKSPACES"));
            list = list.push(menu_item(
                "Save Current Layout...",
                None,
                Message::OpenSaveWorkspaceModal,
            ));
            if !app.workspaces.is_empty() {
                list = list.push(menu_divider());
                for (idx, ws) in app.workspaces.iter().enumerate() {
                    let load_btn = button(text(&ws.name).size(12.5))
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(|t, s| ui_theme::menu_row_btn(t, s, false))
                        .on_press(Message::LoadWorkspace(idx));
                    let del_btn = button(icon(UiIcon::Close, 12.0, IconTone::Muted))
                        .padding([6, 7])
                        .style(|t, s| ui_theme::icon_btn(t, s, false))
                        .on_press(Message::DeleteWorkspace(idx));
                    list = list.push(
                        row![load_btn, del_btn]
                            .spacing(4)
                            .align_y(Alignment::Center),
                    );
                }
            }
            let x = (app.window_size.width - 280.0 - 12.0).max(12.0);
            (280.0, x, 52.0)
        }
        ActiveDropdown::Columns => {
            list = list.push(section_heading("COLUMNS & GROUPING"));
            list = list.push(menu_toggle(
                "Type Column",
                app.config.show_type_column,
                None,
                Message::ToggleColumn("type"),
            ));
            list = list.push(menu_toggle(
                "Created Column",
                app.config.show_created_column,
                None,
                Message::ToggleColumn("created"),
            ));
            list = list.push(menu_toggle(
                "Permissions Column",
                app.config.show_permissions_column,
                None,
                Message::ToggleColumn("perms"),
            ));
            list = list.push(menu_toggle(
                "Owner Column",
                app.config.show_owner_column,
                None,
                Message::ToggleColumn("owner"),
            ));
            list = list.push(menu_divider());
            list = list.push(menu_toggle(
                "Group by File Kind",
                app.config.group_by_kind,
                None,
                Message::ToggleGroupByKind,
            ));
            list = list.push(menu_divider());
            list = list.push(section_heading("FOLDER VIEW SETTINGS"));
            list = list.push(menu_item(
                "Reset Folder to Defaults",
                None,
                Message::ResetCurrentFolderPref,
            ));
            list = list.push(menu_item(
                "Prune Stale Folder Settings",
                None,
                Message::PruneStaleFolderPrefs,
            ));
            let x = (app.window_size.width - 240.0 - 12.0).max(12.0);
            (240.0, x, 118.0)
        }
        ActiveDropdown::MainMenu => {
            list = list.push(section_heading("VIEW OPTIONS"));
            list = list.push(menu_toggle(
                "Show Hidden Files",
                app.show_hidden,
                Some("Ctrl+H"),
                Message::ToggleHidden,
            ));
            list = list.push(menu_toggle(
                "Show Backup Files (~)",
                app.config.show_backup_files,
                None,
                Message::ToggleBackupFiles,
            ));
            list = list.push(menu_toggle(
                "Group by File Kind",
                app.config.group_by_kind,
                None,
                Message::ToggleGroupByKind,
            ));
            list = list.push(menu_toggle(
                "Vim Keybindings",
                app.config.keymap == KeymapMode::Vim,
                None,
                Message::ToggleVimMode,
            ));

            list = list.push(menu_divider());
            list = list.push(section_heading("TOOLS & NAVIGATION"));
            list = list.push(menu_item(
                "Find Files...",
                Some("Ctrl+Shift+F"),
                Message::OpenFindFilesModal,
            ));
            list = list.push(menu_item(
                "Command Palette...",
                Some("Ctrl+Shift+P"),
                Message::OpenPalette(PaletteMode::Commands),
            ));
            list = list.push(menu_item(
                "Quick Jump (Frecency)...",
                Some("Ctrl+P"),
                Message::OpenPalette(PaletteMode::FrecencyJump),
            ));
            list = list.push(menu_item(
                "Open in Terminal",
                Some("F4"),
                Message::OpenTerminal,
            ));
            list = list.push(menu_item(
                "Open in Admin Terminal",
                None,
                Message::OpenAdminTerminal,
            ));
            list = list.push(menu_item(
                "Disk Usage Analyzer...",
                None,
                Message::OpenDiskAnalyzer,
            ));
            list = list.push(menu_item(
                "Find Duplicate Files...",
                None,
                Message::OpenDuplicatesModal,
            ));
            list = list.push(menu_item("Go Home", None, Message::GoHome));
            list = list.push(menu_item("Recent Files", None, Message::OpenRecent));
            list = list.push(menu_item("Starred Files", None, Message::OpenStarred));
            list = list.push(menu_item(
                "Connect to Server...",
                Some("Ctrl+K"),
                Message::OpenConnectServerModal,
            ));
            list = list.push(menu_item(
                "Saved Workspaces...",
                None,
                Message::ToggleDropdown(ActiveDropdown::Workspaces),
            ));
            list = list.push(menu_item(
                "Preferences...",
                Some("Ctrl+,"),
                Message::OpenPreferencesModal,
            ));
            list = list.push(menu_item(
                "Keyboard Shortcuts...",
                Some("F1"),
                Message::OpenShortcutsModal,
            ));

            list = list.push(menu_divider());
            list = list.push(
                container(
                    row![
                        text("THEME").size(10).style(|t: &Theme| text::Style {
                            color: Some(UiPalette::from_theme(t).text_muted),
                        }),
                        space::horizontal(),
                        button(
                            row![
                                icon(
                                    if app.dark_mode {
                                        UiIcon::Sun
                                    } else {
                                        UiIcon::Moon
                                    },
                                    12.0,
                                    IconTone::Secondary,
                                ),
                                text(if app.dark_mode { "Light" } else { "Dark" }).size(11),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 6])
                        .style(|t, s| ui_theme::icon_btn(t, s, false))
                        .on_press(Message::ToggleTheme),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding([4, 8]),
            );
            let mut row1 = row![].spacing(4);
            let mut row2 = row![].spacing(4);
            for (idx, theme_pack) in app.themes.iter().take(6).enumerate() {
                let is_active = app.active_theme.id == theme_pack.id;
                let short_name = theme_pack
                    .name
                    .replace("Adwaita ", "")
                    .replace("Catppuccin ", "")
                    .replace(" Dark", "");
                let chip = button(text(short_name).size(11))
                    .width(Length::FillPortion(1))
                    .padding([5, 6])
                    .style(move |t, s| ui_theme::seg_btn(t, s, is_active))
                    .on_press(Message::SetThemePack(theme_pack.id.clone()));
                if idx < 3 {
                    row1 = row1.push(chip);
                } else {
                    row2 = row2.push(chip);
                }
            }
            list = list.push(container(column![row1, row2].spacing(4)).padding([2, 4]));

            let x = (app.window_size.width - 275.0 - 12.0).max(12.0);
            (275.0, x, 52.0)
        }
    };

    let popup = mouse_area(
        container(list)
            .width(Length::Fixed(popup_width))
            .padding(6)
            .style(ui_theme::card_popover),
    )
    .on_press(Message::Noop);

    let positioned = container(popup)
        .padding(Padding {
            top: top_offset,
            left: left_offset,
            right: 0.0,
            bottom: 0.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    mouse_area(positioned)
        .on_press(Message::DismissDropdown)
        .on_right_press(Message::DismissDropdown)
        .into()
}

pub fn clamped_point(pt: Point) -> Point {
    Point::new(pt.x.max(0.0), pt.y.max(0.0))
}

fn view_connect_server_modal<'a>(
    app: &'a QuickFm,
    state: &'a ConnectServerState,
) -> Element<'a, Message> {
    let proto_row = row![
        proto_chip(ServerProtocol::Sftp, state.protocol),
        proto_chip(ServerProtocol::Smb, state.protocol),
        proto_chip(ServerProtocol::Dav, state.protocol),
        proto_chip(ServerProtocol::Davs, state.protocol),
    ]
    .spacing(6);

    let preview = state
        .build_uri()
        .unwrap_or_else(|| format!("{}://<host>{}", state.protocol.scheme(), state.path));

    let mut form = column![
        row![
            icon(UiIcon::Server, 18.0, IconTone::Accent),
            text("Connect to Server").size(16),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        proto_row,
        row![
            text("Host / URI:").size(12).width(Length::Fixed(86.0)),
            text_input("example.com or full sftp:// / smb:// URI", &state.host)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::ConnectServerField("host", v))
                .on_submit(Message::ConnectServerSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::FillPortion(3)),
            text("Port:").size(12),
            text_input(state.protocol.default_port(), &state.port)
                .on_input(|v| Message::ConnectServerField("port", v))
                .on_submit(Message::ConnectServerSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 8])
                .size(12.5)
                .width(Length::Fixed(64.0)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Username:").size(12).width(Length::Fixed(86.0)),
            text_input(
                "optional (uses ~/.ssh/config or system user)",
                &state.username
            )
            .on_input(|v| Message::ConnectServerField("user", v))
            .on_submit(Message::ConnectServerSubmit)
            .style(ui_theme::pill_input)
            .padding([6, 10])
            .size(12.5)
            .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Remote Path:").size(12).width(Length::Fixed(86.0)),
            text_input("/ or /share/folder", &state.path)
                .on_input(|v| Message::ConnectServerField("path", v))
                .on_submit(Message::ConnectServerSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        container(text(preview).size(11.5).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).text_secondary),
        }))
        .padding([6, 10])
        .width(Length::Fill)
        .style(ui_theme::breadcrumb_bar),
    ]
    .spacing(10);

    if let Some(err) = &state.error {
        form = form.push(text(err).size(12).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }));
    }

    if !app.recent_servers.is_empty() {
        form = form
            .push(rule::horizontal(1).style(ui_theme::hairline_rule))
            .push(section_heading("RECENT SERVERS"));
        let mut recents = column![].spacing(3);
        for uri in app.recent_servers.iter().take(6) {
            recents = recents.push(menu_item(
                uri,
                None,
                Message::ConnectServerPickRecent(uri.clone()),
            ));
        }
        form = form.push(recents);
    }

    let connect_label = if state.connecting {
        "Connecting..."
    } else {
        "Connect"
    };
    form = form.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(12.5))
                .padding([6, 14])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text(connect_label).size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press_maybe((!state.connecting).then_some(Message::ConnectServerSubmit)),
        ]
        .spacing(8),
    );

    let scrim = container(modal_card(form.into(), 540.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}

fn proto_chip<'a>(proto: ServerProtocol, active: ServerProtocol) -> Element<'a, Message> {
    let is_active = proto == active;
    button(text(proto.label()).size(11.5))
        .padding([5, 10])
        .style(move |t, s| ui_theme::seg_btn(t, s, is_active))
        .on_press(Message::ConnectServerProtocol(proto))
        .into()
}

fn view_open_with_modal<'a>(
    app: &'a QuickFm,
    state: &'a OpenWithModalState,
) -> Element<'a, Message> {
    let file_name = state
        .target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| state.target.display().to_string());

    let recommended = apps_for_mime(&app.desktop_apps, &state.mime_type);
    let rec_ids: std::collections::HashSet<&str> =
        recommended.iter().map(|a| a.id.as_str()).collect();
    let q = state.query.trim().to_ascii_lowercase();

    let matches_query = |a: &DesktopApp| -> bool {
        if q.is_empty() {
            return true;
        }
        a.name.to_ascii_lowercase().contains(&q)
            || a.id.to_ascii_lowercase().contains(&q)
            || a.exec.to_ascii_lowercase().contains(&q)
    };

    let mut list = column![].spacing(4);
    let rec_filtered: Vec<&DesktopApp> = recommended
        .into_iter()
        .filter(|a| matches_query(a))
        .collect();
    if !rec_filtered.is_empty() {
        list = list.push(section_heading("RECOMMENDED"));
        for a in rec_filtered.into_iter().take(12) {
            list = list.push(menu_item(
                &a.name,
                Some(&a.id),
                Message::OpenWithLaunchApp(a.clone()),
            ));
        }
    }

    let other_filtered: Vec<&DesktopApp> = app
        .desktop_apps
        .iter()
        .filter(|a| !rec_ids.contains(a.id.as_str()) && matches_query(a))
        .take(50)
        .collect();
    if !other_filtered.is_empty() {
        list = list.push(section_heading("ALL APPLICATIONS"));
        for a in other_filtered {
            list = list.push(menu_item(
                &a.name,
                Some(&a.id),
                Message::OpenWithLaunchApp(a.clone()),
            ));
        }
    } else if q.is_empty() && app.desktop_apps.is_empty() {
        list = list.push(text("No desktop applications discovered.").size(12));
    } else if !q.is_empty() {
        list = list.push(text("No matching applications found.").size(12));
    }

    let content = column![
        text(format!("Open '{file_name}' With...")).size(16),
        text(format!("MIME type: {}", state.mime_type))
            .size(11.5)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_muted),
            }),
        text_input("Type to search installed applications...", &state.query)
            .id(Id::new(MODAL_INPUT_ID))
            .on_input(Message::OpenWithQueryChanged)
            .style(ui_theme::pill_input)
            .padding([6, 10])
            .size(12.5),
        checkbox(state.set_as_default)
            .label(format!("Always use selected app for {}", state.mime_type))
            .on_toggle(Message::OpenWithToggleDefault)
            .size(15),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        container(scrollable(list))
            .height(Length::Fixed(260.0))
            .width(Length::Fill),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            text_input("Or run custom command...", &state.custom_cmd)
                .on_input(Message::OpenWithCustomCmdChanged)
                .on_submit(Message::OpenWithLaunchCustom)
                .style(ui_theme::pill_input)
                .padding([5, 10])
                .size(12)
                .width(Length::Fill),
            button(text("Run").size(12))
                .padding([5, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press_maybe(
                    (!state.custom_cmd.trim().is_empty()).then_some(Message::OpenWithLaunchCustom)
                ),
            button(text("Cancel").size(12))
                .padding([5, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    let scrim = container(modal_card(content.into(), 520.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}

fn view_compress_modal(state: &CompressModalState) -> Element<'_, Message> {
    let formats = [
        ArchiveFormat::Zip,
        ArchiveFormat::TarGz,
        ArchiveFormat::TarZst,
        ArchiveFormat::SevenZ,
    ];
    let mut fmt_row = row![text("Format:").size(12).width(Length::Fixed(110.0))]
        .spacing(6)
        .align_y(Alignment::Center);
    for fmt in formats {
        let active = state.format == fmt;
        fmt_row = fmt_row.push(
            button(text(fmt.label()).size(12))
                .padding([5, 10])
                .style(move |t, s| ui_theme::seg_btn(t, s, active))
                .on_press(Message::CompressFormat(fmt)),
        );
    }

    let mut form = column![
        text(format!("Compress {} item(s)", state.sources.len())).size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            text("Archive Name:").size(12).width(Length::Fixed(110.0)),
            text_input("archive", &state.filename)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::CompressField("name", v))
                .on_submit(Message::CompressSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
            text(state.format.label())
                .size(12)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        fmt_row,
    ]
    .spacing(10);

    if state.format.supports_password() {
        form = form
            .push(
                row![
                    text("Password:").size(12).width(Length::Fixed(110.0)),
                    text_input("Optional password...", &state.password)
                        .secure(true)
                        .on_input(|v| Message::CompressField("password", v))
                        .on_submit(Message::CompressSubmit)
                        .style(ui_theme::pill_input)
                        .padding([6, 10])
                        .size(12.5)
                        .width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(
                row![
                    text("Confirm:").size(12).width(Length::Fixed(110.0)),
                    text_input("Re-enter password...", &state.confirm_password)
                        .secure(true)
                        .on_input(|v| Message::CompressField("confirm", v))
                        .on_submit(Message::CompressSubmit)
                        .style(ui_theme::pill_input)
                        .padding([6, 10])
                        .size(12.5)
                        .width(Length::Fill),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
    } else {
        form = form.push(
            text("Password encryption is available for .zip and .7z formats.")
                .size(11.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }),
        );
    }

    if let Some(err) = &state.error {
        form = form.push(text(err).size(12).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }));
    }

    form = form.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(12.5))
                .padding([6, 14])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text("Create Archive").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::CompressSubmit),
        ]
        .spacing(8),
    );

    let scrim = container(modal_card(form.into(), 500.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}

fn view_extract_to_modal(state: &ExtractToModalState) -> Element<'_, Message> {
    let name = state
        .archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| state.archive.display().to_string());

    let mut form = column![
        text(format!("Extract '{name}' To...")).size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            text("Destination:").size(12).width(Length::Fixed(100.0)),
            text_input("/path/to/destination", &state.dest_dir)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::ExtractToField("dest", v))
                .on_submit(Message::ExtractToSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Password:").size(12).width(Length::Fixed(100.0)),
            text_input("Optional (if encrypted)...", &state.password)
                .secure(true)
                .on_input(|v| Message::ExtractToField("password", v))
                .on_submit(Message::ExtractToSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let Some(err) = &state.error {
        form = form.push(text(err).size(12).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }));
    }

    form = form.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(12.5))
                .padding([6, 14])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text("Extract").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::ExtractToSubmit),
        ]
        .spacing(8),
    );

    let scrim = container(modal_card(form.into(), 500.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}

fn view_archive_password_modal(state: &ArchivePasswordModalState) -> Element<'_, Message> {
    let name = state
        .archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| state.archive.display().to_string());

    let mut form = column![
        text("Password Required").size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        text(format!("Enter password to extract '{name}':"))
            .size(12.5)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_secondary),
            }),
        text_input("Archive password...", &state.password)
            .id(Id::new(MODAL_INPUT_ID))
            .secure(true)
            .on_input(Message::ArchivePasswordChanged)
            .on_submit(Message::ArchivePasswordSubmit)
            .style(ui_theme::pill_input)
            .padding([8, 12])
            .size(13),
    ]
    .spacing(10);

    if let Some(err) = &state.error {
        form = form.push(text(err).size(12).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }));
    }

    form = form.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(12.5))
                .padding([6, 14])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text("Unlock & Extract").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::ArchivePasswordSubmit),
        ]
        .spacing(8),
    );

    let scrim = container(modal_card(form.into(), 440.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}

fn view_create_launcher_modal(state: &CreateLauncherState) -> Element<'_, Message> {
    let mut form = column![
        text("Create Desktop Launcher (.desktop)").size(16),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            text("Name:").size(12).width(Length::Fixed(100.0)),
            text_input("e.g. My App", &state.name)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::LauncherField("name", v))
                .on_submit(Message::CreateLauncherSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Command:").size(12).width(Length::Fixed(100.0)),
            text_input("e.g. /usr/bin/my-app %U", &state.exec)
                .on_input(|v| Message::LauncherField("exec", v))
                .on_submit(Message::CreateLauncherSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Comment:").size(12).width(Length::Fixed(100.0)),
            text_input("Optional description...", &state.comment)
                .on_input(|v| Message::LauncherField("comment", v))
                .on_submit(Message::CreateLauncherSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Icon:").size(12).width(Length::Fixed(100.0)),
            text_input("Theme icon name or image path...", &state.icon)
                .on_input(|v| Message::LauncherField("icon", v))
                .on_submit(Message::CreateLauncherSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            text("Categories:").size(12).width(Length::Fixed(100.0)),
            text_input("Utility;", &state.categories)
                .on_input(|v| Message::LauncherField("categories", v))
                .on_submit(Message::CreateLauncherSubmit)
                .style(ui_theme::pill_input)
                .padding([6, 10])
                .size(12.5)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        checkbox(state.terminal)
            .label("Run command in a terminal window")
            .on_toggle(Message::LauncherTerminalToggled)
            .size(15),
    ]
    .spacing(10);

    if let Some(err) = &state.error {
        form = form.push(text(err).size(12).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }));
    }

    form = form.push(
        row![
            space::horizontal(),
            button(text("Cancel").size(12.5))
                .padding([6, 14])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::DismissModal),
            button(text("Create Launcher").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::CreateLauncherSubmit),
        ]
        .spacing(8),
    );

    let scrim = container(modal_card(form.into(), 500.0))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_theme: &Theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
            ..Default::default()
        });

    opaque(mouse_area(scrim).on_press(Message::DismissModal))
}
