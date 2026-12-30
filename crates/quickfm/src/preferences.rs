use crate::app::{Message, QuickFm};
use crate::ui_theme::{self, UiPalette};
use iced::widget::{
    button, checkbox, column, container, mouse_area, opaque, row, rule, scrollable, space, text,
    text_input,
};
use iced::{Alignment, Background, Color, Element, Length, Theme};
use quickfm_core::{KeymapMode, ViewMode, zoom_percent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferencesTab {
    General,
    View,
    Sorting,
    Appearance,
}

#[derive(Debug, Clone)]
pub struct PreferencesModalState {
    pub active_tab: PreferencesTab,
    pub terminal_input: String,
    pub thumb_max_mb_input: String,
}

impl PreferencesModalState {
    pub fn from_app(app: &QuickFm) -> Self {
        Self {
            active_tab: PreferencesTab::General,
            terminal_input: app.config.terminal.clone().unwrap_or_default(),
            thumb_max_mb_input: app.config.thumbnail_max_size_mb.to_string(),
        }
    }
}

pub fn view_preferences_modal<'a>(
    app: &'a QuickFm,
    state: &'a PreferencesModalState,
) -> Element<'a, Message> {
    let tabs = row![
        pref_tab("General", PreferencesTab::General, state.active_tab),
        pref_tab("View & Thumbs", PreferencesTab::View, state.active_tab),
        pref_tab(
            "Sorting & Columns",
            PreferencesTab::Sorting,
            state.active_tab
        ),
        pref_tab(
            "Appearance & Input",
            PreferencesTab::Appearance,
            state.active_tab
        ),
    ]
    .spacing(6);

    let body: Element<'a, Message> = match state.active_tab {
        PreferencesTab::General => column![
            pref_heading("BEHAVIOR"),
            checkbox(app.config.single_click_activate)
                .label("Single-click to open files and folders")
                .on_toggle(|b| Message::PrefToggle("single_click", b))
                .size(16),
            checkbox(app.config.confirm_permanent_delete)
                .label("Confirm before permanent deletion (Shift+Delete)")
                .on_toggle(|b| Message::PrefToggle("confirm_delete", b))
                .size(16),
            checkbox(app.config.restore_session)
                .label("Restore open tabs and dual-pane layout on startup")
                .on_toggle(|b| Message::PrefToggle("restore_session", b))
                .size(16),
            checkbox(app.config.switch_to_new_tab)
                .label("Switch focus immediately to newly opened tabs")
                .on_toggle(|b| Message::PrefToggle("switch_to_new_tab", b))
                .size(16),
            checkbox(app.config.select_after_operation)
                .label("Automatically select newly created, pasted, or extracted files")
                .on_toggle(|b| Message::PrefToggle("select_after_op", b))
                .size(16),
            rule::horizontal(1).style(ui_theme::hairline_rule),
            pref_heading("PER-FOLDER VIEW SETTINGS"),
            row![
                text(format!(
                    "{} saved folder view override(s)",
                    app.folder_prefs.folders.len()
                ))
                .size(12.5),
                space::horizontal(),
                button(text("Reset Current Folder").size(11.5))
                    .padding([4, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::ResetCurrentFolderPref),
                button(text("Prune Stale Entries").size(11.5))
                    .padding([4, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::PruneStaleFolderPrefs),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .into(),

        PreferencesTab::View => {
            let mode_row = row![
                text("Default view mode:")
                    .size(12.5)
                    .width(Length::Fixed(150.0)),
                view_mode_btn(ViewMode::DetailedList, app.config.default_view_mode),
                view_mode_btn(ViewMode::Icon, app.config.default_view_mode),
                view_mode_btn(ViewMode::Thumbnail, app.config.default_view_mode),
                view_mode_btn(ViewMode::Compact, app.config.default_view_mode),
                view_mode_btn(ViewMode::MillerColumns, app.config.default_view_mode),
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            let zoom_row = row![
                text("View zoom level:")
                    .size(12.5)
                    .width(Length::Fixed(150.0)),
                button(text("−").size(13))
                    .padding([3, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::ZoomOut),
                text(format!("{}%", zoom_percent(app.config.zoom_level)))
                    .size(12.5)
                    .width(Length::Fixed(52.0)),
                button(text("+").size(13))
                    .padding([3, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::ZoomIn),
                button(text("Reset (100%)").size(11.5))
                    .padding([4, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::ZoomReset),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let thumb_size_row = row![
                text("Max thumbnail file size (MiB):")
                    .size(12.5)
                    .width(Length::Fixed(200.0)),
                text_input("32", &state.thumb_max_mb_input)
                    .on_input(Message::PrefThumbMaxMbChanged)
                    .padding([5, 8])
                    .size(12.5)
                    .width(Length::Fixed(80.0)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            column![
                pref_heading("VIEWPORT"),
                mode_row,
                zoom_row,
                checkbox(app.config.dim_hidden_files)
                    .label("Dim hidden dotfiles and folders when visible")
                    .on_toggle(|b| Message::PrefToggle("dim_hidden", b))
                    .size(16),
                checkbox(app.config.show_backup_files)
                    .label("Show backup files ending in '~'")
                    .on_toggle(|b| Message::PrefToggle("show_backup", b))
                    .size(16),
                checkbox(app.config.show_git_badges)
                    .label("Show async Git branch and file status badges")
                    .on_toggle(|b| Message::PrefToggle("git_badges", b))
                    .size(16),
                rule::horizontal(1).style(ui_theme::hairline_rule),
                pref_heading("THUMBNAILS"),
                checkbox(app.config.thumbnails_enabled)
                    .label("Generate and cache XDG image thumbnails")
                    .on_toggle(|b| Message::PrefToggle("thumbs_enabled", b))
                    .size(16),
                checkbox(app.config.thumbnails_local_only)
                    .label("Only generate thumbnails on local filesystems (skip NFS/SMB/SFTP)")
                    .on_toggle(|b| Message::PrefToggle("thumbs_local", b))
                    .size(16),
                thumb_size_row,
            ]
            .spacing(9)
            .into()
        }

        PreferencesTab::Sorting => column![
            pref_heading("SORTING"),
            checkbox(app.config.dirs_first)
                .label("Sort directories before files")
                .on_toggle(|b| Message::PrefToggle("dirs_first", b))
                .size(16),
            checkbox(app.config.natural_sort)
                .label("Natural alphanumeric sorting (file2 before file10)")
                .on_toggle(|b| Message::PrefToggle("natural_sort", b))
                .size(16),
            checkbox(app.config.hidden_last)
                .label("Place hidden files after visible files")
                .on_toggle(|b| Message::PrefToggle("hidden_last", b))
                .size(16),
            checkbox(app.config.group_by_kind)
                .label("Group items by file kind")
                .on_toggle(|b| Message::PrefToggle("group_by_kind", b))
                .size(16),
            rule::horizontal(1).style(ui_theme::hairline_rule),
            pref_heading("DETAILED LIST COLUMNS"),
            checkbox(app.config.show_type_column)
                .label("Show Type column")
                .on_toggle(|_| Message::ToggleColumn("type"))
                .size(16),
            checkbox(app.config.show_created_column)
                .label("Show Created (birth time) column")
                .on_toggle(|_| Message::ToggleColumn("created"))
                .size(16),
            checkbox(app.config.show_permissions_column)
                .label("Show Permissions column")
                .on_toggle(|_| Message::ToggleColumn("perms"))
                .size(16),
            checkbox(app.config.show_owner_column)
                .label("Show Owner column")
                .on_toggle(|_| Message::ToggleColumn("owner"))
                .size(16),
        ]
        .spacing(10)
        .into(),

        PreferencesTab::Appearance => {
            let mut theme_row1 = row![].spacing(6);
            let mut theme_row2 = row![].spacing(6);
            for (idx, pack) in app.themes.iter().take(6).enumerate() {
                let active = app.active_theme.id == pack.id;
                let btn = button(text(&pack.name).size(11.5))
                    .padding([5, 10])
                    .style(move |t, s| ui_theme::seg_btn(t, s, active))
                    .on_press(Message::SetThemePack(pack.id.clone()));
                if idx < 3 {
                    theme_row1 = theme_row1.push(btn);
                } else {
                    theme_row2 = theme_row2.push(btn);
                }
            }

            let term_row = row![
                text("External terminal binary:")
                    .size(12.5)
                    .width(Length::Fixed(165.0)),
                text_input(
                    "Auto-detect ($TERMINAL / ghostty / kitty / gnome-terminal...)",
                    &state.terminal_input
                )
                .on_input(Message::PrefTerminalChanged)
                .padding([5, 8])
                .size(12.5)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            column![
                pref_heading("THEME"),
                theme_row1,
                theme_row2,
                checkbox(app.config.follow_system_theme)
                    .label("Follow desktop portal light/dark preference on startup")
                    .on_toggle(|b| Message::PrefToggle("follow_system_theme", b))
                    .size(16),
                rule::horizontal(1).style(ui_theme::hairline_rule),
                pref_heading("INPUT & TERMINAL"),
                checkbox(app.config.keymap == KeymapMode::Vim)
                    .label("Enable Vim keybindings (j/k/h/l, gg/G, v, /, yy/dd/pp)")
                    .on_toggle(|_| Message::ToggleVimMode)
                    .size(16),
                term_row,
            ]
            .spacing(10)
            .into()
        }
    };

    let content = column![
        row![
            text("Preferences").size(17),
            space::horizontal(),
            text("Changes are saved automatically to config.toml")
                .size(11)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }),
        ]
        .align_y(Alignment::Center),
        tabs,
        rule::horizontal(1).style(ui_theme::hairline_rule),
        container(scrollable(body))
            .height(Length::Fixed(320.0))
            .width(Length::Fill),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            button(text("Reset Defaults").size(12))
                .padding([6, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::PrefResetDefaults),
            space::horizontal(),
            button(text("Done").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::DismissModal),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    modal_backdrop(modal_card(content.into(), 660.0))
}

pub fn view_shortcuts_modal() -> Element<'static, Message> {
    let sections: &[(&str, &[(&str, &str)])] = &[
        (
            "NAVIGATION & TABS",
            &[
                (
                    "Alt+Left / Alt+Right / Alt+Up",
                    "Back / Forward / Parent folder",
                ),
                ("Ctrl+L", "Edit location bar (Tab auto-completes)"),
                (
                    "Ctrl+T / Ctrl+W / Ctrl+Shift+T",
                    "New tab / Close tab / Reopen closed",
                ),
                ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / Previous tab"),
                ("Alt+1 .. Alt+9", "Switch directly to tab 1–9"),
                (
                    "Middle-click Tab / Breadcrumb",
                    "Close tab / Open folder in new tab",
                ),
                ("Ctrl+D", "Toggle bookmark for current folder"),
                ("Ctrl+K", "Connect to remote server (SFTP/SMB/WebDAV)"),
            ],
        ),
        (
            "VIEWS, ZOOM & PANES",
            &[
                (
                    "Ctrl+1 .. Ctrl+5",
                    "Icon / Compact / Thumbnail / List / Miller",
                ),
                (
                    "Ctrl++ / Ctrl+- / Ctrl+0",
                    "Zoom in / Zoom out / Reset zoom (or Ctrl+Wheel)",
                ),
                (
                    "F3 / Shift+F3 / Tab",
                    "Dual-pane split / H-V toggle / Switch pane",
                ),
                (
                    "F5 / F6",
                    "Cross-pane Copy / Move (F5 refreshes single-pane)",
                ),
                (
                    "F9 / Ctrl+I / Space",
                    "Sidebar / Inspector pane / Quick Look",
                ),
                ("Ctrl+H", "Toggle hidden files"),
            ],
        ),
        (
            "FILE OPERATIONS & SELECTION",
            &[
                (
                    "Ctrl+C / Ctrl+X / Ctrl+V",
                    "Copy / Cut / Paste (Freedesktop URI-list)",
                ),
                ("F2 / Ctrl+Shift+N", "Smart inline rename / New folder"),
                ("Delete / Shift+Delete", "Move to Trash / Permanent delete"),
                ("Ctrl+Z / Ctrl+Shift+Z", "Undo / Redo file operation"),
                (
                    "Ctrl+A / Ctrl+Shift+A / Ctrl+S",
                    "Select all / Deselect all / Select by pattern",
                ),
                (
                    "Alt+Enter",
                    "Properties, Permissions, Open With & Checksums",
                ),
            ],
        ),
        (
            "SEARCH, TOOLS & TERMINAL",
            &[
                (
                    "Ctrl+F / Ctrl+Shift+F",
                    "Live fuzzy filter / Recursive Find Files",
                ),
                (
                    "Ctrl+P / Ctrl+Shift+P",
                    "Frecency Quick Jump / Command Palette",
                ),
                ("F4 or Ctrl+.", "Open current folder in external terminal"),
                ("Ctrl+`", "Toggle embedded terminal drawer"),
                ("Ctrl+, / F1", "Preferences / Keyboard shortcuts"),
            ],
        ),
    ];

    let mut grid = column![].spacing(12);
    for (title, pairs) in sections {
        let mut sec = column![pref_heading(title)].spacing(4);
        for (keys, desc) in *pairs {
            sec = sec.push(
                row![
                    container(text(*keys).size(11.5))
                        .padding([2, 7])
                        .style(ui_theme::neutral_pill)
                        .width(Length::Fixed(225.0)),
                    text(*desc).size(12).width(Length::Fill),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        grid = grid.push(sec);
    }

    let content = column![
        row![
            text("Keyboard Shortcuts").size(17),
            space::horizontal(),
            text("Press Esc to close")
                .size(11.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        container(scrollable(grid))
            .height(Length::Fixed(420.0))
            .width(Length::Fill),
        rule::horizontal(1).style(ui_theme::hairline_rule),
        row![
            space::horizontal(),
            button(text("Close").size(12.5))
                .padding([6, 16])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::DismissModal),
        ],
    ]
    .spacing(10);

    modal_backdrop(modal_card(content.into(), 640.0))
}

fn pref_tab<'a>(label: &str, tab: PreferencesTab, active: PreferencesTab) -> Element<'a, Message> {
    let is_active = tab == active;
    button(text(label.to_string()).size(12))
        .padding([6, 12])
        .style(move |t, s| ui_theme::seg_btn(t, s, is_active))
        .on_press(Message::PrefSelectTab(tab))
        .into()
}

fn view_mode_btn<'a>(mode: ViewMode, active: ViewMode) -> Element<'a, Message> {
    let is_active = mode == active;
    button(text(mode.label()).size(11.5))
        .padding([4, 9])
        .style(move |t, s| ui_theme::seg_btn(t, s, is_active))
        .on_press(Message::PrefDefaultViewMode(mode))
        .into()
}

fn pref_heading<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_string())
        .size(10.5)
        .style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).text_muted),
        })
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

fn modal_backdrop<'a>(card: Element<'a, Message>) -> Element<'a, Message> {
    let scrim = container(card)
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
