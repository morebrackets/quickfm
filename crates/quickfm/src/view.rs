use crate::app::{
    ActiveDropdown, CHOOSER_FILENAME_INPUT_ID, ChooserSession, FILTER_INPUT_ID,
    INLINE_RENAME_INPUT_ID, LOCATION_INPUT_ID, Message, Pane, QuickFm, Tab, TrackedJob,
    TrackedJobState,
};
use crate::icons::{
    render_entry_icon, render_entry_icon_dimmed, render_network_folder_icon, with_entry_charms,
};
use crate::modals::{view_context_menu, view_dropdown_overlay, view_modal_overlay};
use crate::palette::view_inspector_pane;
use crate::prefetch::DirPrefetcher;
use crate::ui_icons::{IconTone, UiIcon, icon};
use crate::ui_theme::{self, UiPalette, with_alpha};
use crate::widgets::dnd_widgets::{DraggableEntry, DropDestination, drop_zone};
use crate::widgets::virtual_view::{hover_prefetch, virtual_grid, virtual_list};
use humansize::{BINARY, format_size};
use iced::alignment::Vertical;
use iced::widget::{
    Id, button, column, container, image, mouse_area, progress_bar, row, rule, scrollable, space,
    stack, text, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme};
use quickfm_core::{
    AccessLevel, KeymapMode, Place, PlaceKind, SidebarMode, SortColumn, SortOrder,
    SplitOrientation, ViewMode,
};
use quickfm_linux::{ChooserMode, VolumeDevice};
use quickfm_vfs::Location;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

impl QuickFm {
    pub fn view(&self) -> Element<'_, Message> {
        let active_tab = self.active_tab();

        let toolbar = view_toolbar(self, active_tab);
        let sidebar = view_sidebar(self, active_tab);

        let panes_area: Element<'_, Message> = if self.dual_pane {
            let p0 = view_pane_container(self, 0);
            let p1 = view_pane_container(self, 1);
            match self.split_orientation {
                SplitOrientation::Horizontal => {
                    row![p0, rule::vertical(1).style(ui_theme::hairline_rule), p1]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into()
                }
                SplitOrientation::Vertical => {
                    column![p0, rule::horizontal(1).style(ui_theme::hairline_rule), p1]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into()
                }
            }
        } else {
            view_pane_container(self, 0)
        };

        let mut body_row = row![].height(Length::Fill).width(Length::Fill);
        if self.config.sidebar_visible {
            body_row = body_row
                .push(sidebar)
                .push(rule::vertical(1).style(ui_theme::hairline_rule));
        }
        body_row = body_row.push(panes_area);
        if self.config.preview_pane_visible {
            let ordered = active_tab.visible_paths();
            let sel = active_tab.selection.primary(&ordered);
            body_row = body_row
                .push(rule::vertical(1).style(ui_theme::hairline_rule))
                .push(
                    container(view_inspector_pane(
                        self.preview_data.as_ref(),
                        self.preview_loading,
                        sel,
                    ))
                    .style(ui_theme::inspector_card),
                );
        }
        let body = body_row;

        let mut layout = column![].width(Length::Fill).height(Length::Fill);

        if quickfm_core::is_running_as_root() {
            layout = layout
                .push(
                    container(
                        row![
                            text("Running as Administrator (root) — file operations can modify system files")
                                .size(12)
                                .style(|t: &Theme| text::Style {
                                    color: Some(UiPalette::from_theme(t).danger),
                                }),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .padding([5, 14])
                    .width(Length::Fill)
                    .style(|t: &Theme| {
                        let pal = UiPalette::from_theme(t);
                        container::Style {
                            background: Some(Background::Color(pal.danger_soft)),
                            ..Default::default()
                        }
                    }),
                )
                .push(rule::horizontal(1).style(ui_theme::hairline_rule));
        }

        layout = layout
            .push(toolbar)
            .push(rule::horizontal(1).style(ui_theme::hairline_rule))
            .push(body);

        if self.terminal_drawer_open
            && let Some(term) = &self.embedded_terminal
        {
            layout = layout
                .push(rule::horizontal(1).style(ui_theme::hairline_rule))
                .push(view_terminal_drawer(term));
        }

        if self.jobs_drawer_open && !self.jobs.is_empty() {
            layout = layout
                .push(rule::horizontal(1).style(ui_theme::hairline_rule))
                .push(view_jobs_drawer(self));
        }

        if let Some(chooser) = &self.chooser {
            layout = layout
                .push(rule::horizontal(1).style(ui_theme::hairline_rule))
                .push(view_chooser_bar(self, active_tab, chooser));
        } else {
            layout = layout
                .push(rule::horizontal(1).style(ui_theme::hairline_rule))
                .push(view_status_bar(self, active_tab));
        }

        let mut layers = stack![layout];

        if let Some(marquee) = &self.marquee
            && marquee.is_meaningful()
        {
            let rect = marquee.rect();
            let box_overlay = container(
                container(
                    space()
                        .width(Length::Fixed(rect.width))
                        .height(Length::Fixed(rect.height)),
                )
                .style(|theme: &Theme| {
                    let pal = UiPalette::from_theme(theme);
                    container::Style {
                        background: Some(Background::Color(pal.accent_soft)),
                        border: Border {
                            color: pal.accent_border,
                            width: 1.0,
                            radius: 4.0.into(),
                        },
                        ..Default::default()
                    }
                }),
            )
            .padding(Padding {
                top: rect.y,
                left: rect.x,
                right: 0.0,
                bottom: 0.0,
            })
            .width(Length::Fill)
            .height(Length::Fill);
            layers = layers.push(box_overlay);
        }

        if let Some(dd) = &self.dropdown {
            let back_items: Vec<(usize, PathBuf)> = active_tab
                .history
                .back_entries()
                .into_iter()
                .map(|(i, p)| (i, p.to_path_buf()))
                .collect();
            let fwd_items: Vec<(usize, PathBuf)> = active_tab
                .history
                .forward_entries()
                .into_iter()
                .map(|(i, p)| (i, p.to_path_buf()))
                .collect();
            layers = layers.push(view_dropdown_overlay(self, dd, &back_items, &fwd_items));
        }

        if let Some(menu) = &self.context_menu {
            let open_with = self.open_with_for_context();
            let custom_acts = self.custom_actions_for_context();
            let target_is_bookmarked = menu
                .target
                .as_ref()
                .is_some_and(|t| self.bookmarks.iter().any(|b| &b.path == t));
            let current_dir_is_bookmarked = self
                .bookmarks
                .iter()
                .any(|b| b.path == active_tab.current_dir());
            let target_is_starred = menu
                .target
                .as_deref()
                .is_some_and(|t| self.starred.is_starred(t));
            let in_recent = matches!(active_tab.location, Location::Recent);
            let in_starred = matches!(active_tab.location, Location::Starred);
            layers = layers.push(view_context_menu(
                menu,
                self.clipboard.is_some(),
                active_tab.search_tab.is_some() || in_recent || in_starred,
                in_recent,
                target_is_starred,
                target_is_bookmarked,
                current_dir_is_bookmarked,
                &self.templates,
                &open_with,
                &custom_acts,
                self.window_size,
            ));
        }

        if let Some(modal) = &self.modal {
            layers = layers.push(view_modal_overlay(self, modal, &self.templates));
        }

        layers.width(Length::Fill).height(Length::Fill).into()
    }
}

fn view_toolbar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let can_back = tab.history.can_go_back();
    let can_fwd = tab.history.can_go_forward();
    let can_up = tab.location.parent().is_some();

    let back_btn = mouse_area(
        button(icon(
            UiIcon::ChevronLeft,
            15.0,
            if can_back {
                IconTone::Primary
            } else {
                IconTone::Muted
            },
        ))
        .padding([6, 8])
        .style(|t, s| ui_theme::seg_btn(t, s, false))
        .on_press_maybe(can_back.then_some(Message::GoBack)),
    )
    .on_right_press(Message::ToggleDropdown(ActiveDropdown::BackHistory));

    let forward_btn = mouse_area(
        button(icon(
            UiIcon::ChevronRight,
            15.0,
            if can_fwd {
                IconTone::Primary
            } else {
                IconTone::Muted
            },
        ))
        .padding([6, 8])
        .style(|t, s| ui_theme::seg_btn(t, s, false))
        .on_press_maybe(can_fwd.then_some(Message::GoForward)),
    )
    .on_right_press(Message::ToggleDropdown(ActiveDropdown::ForwardHistory));

    let up_raw = button(icon(
        UiIcon::ArrowUp,
        15.0,
        if can_up {
            IconTone::Primary
        } else {
            IconTone::Muted
        },
    ))
    .padding([6, 8])
    .style(|t, s| ui_theme::seg_btn(t, s, false))
    .on_press_maybe(can_up.then_some(Message::GoUp));

    let up_btn: Element<'a, Message> = match tab.location.parent() {
        Some(Location::Local(parent_path)) => {
            hover_prefetch(up_raw, parent_path, Arc::clone(&app.prefetcher))
        }
        _ => up_raw.into(),
    };

    let nav_group = container(
        row![back_btn, forward_btn, up_btn]
            .spacing(1)
            .align_y(Alignment::Center),
    )
    .padding(3)
    .style(ui_theme::segmented_track);

    let refresh_btn = button(icon(UiIcon::Refresh, 15.0, IconTone::Secondary))
        .padding([7, 8])
        .style(|t, s| ui_theme::icon_btn(t, s, false))
        .on_press(Message::Refresh);

    let location_widget: Element<'a, Message> = if tab.editing_location {
        text_input(
            "Path or URI (trash:///, sftp://...)...",
            &tab.location_input,
        )
        .id(Id::new(LOCATION_INPUT_ID))
        .on_input(Message::LocationInputChanged)
        .on_submit(Message::LocationSubmitted)
        .style(ui_theme::pill_input)
        .padding([7, 12])
        .size(13)
        .width(Length::FillPortion(4))
        .into()
    } else if let Location::Local(p) = &tab.location {
        view_breadcrumbs(p, &app.prefetcher)
    } else {
        mouse_area(
            container(text(tab.location.to_uri()).size(12.5))
                .padding([7, 12])
                .width(Length::FillPortion(4))
                .style(ui_theme::breadcrumb_bar),
        )
        .on_press(Message::StartEditingLocation)
        .into()
    };

    // Sleek search/filter pill with leading icon and conditional clear button
    let mut filter_row = row![
        icon(UiIcon::Search, 14.0, IconTone::Muted),
        text_input("Filter...", &tab.filter)
            .id(Id::new(FILTER_INPUT_ID))
            .on_input(Message::FilterChanged)
            .style(ui_theme::borderless_input)
            .padding([6, 4])
            .size(12.5)
            .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !tab.filter.is_empty() {
        filter_row = filter_row.push(
            button(icon(UiIcon::Close, 12.0, IconTone::Muted))
                .padding([3, 4])
                .style(|t, s| ui_theme::icon_btn(t, s, false))
                .on_press(Message::ClearFilter),
        );
    }

    let filter_box = container(filter_row)
        .padding([1, 8])
        .width(Length::Fixed(185.0))
        .style(ui_theme::search_bar_box);

    // Segmented 5-icon view mode switcher pill
    let view_modes = container(
        row![
            view_mode_btn(UiIcon::ViewList, ViewMode::DetailedList, app.view_mode),
            view_mode_btn(UiIcon::ViewIcon, ViewMode::Icon, app.view_mode),
            view_mode_btn(UiIcon::ViewThumb, ViewMode::Thumbnail, app.view_mode),
            view_mode_btn(UiIcon::ViewCompact, ViewMode::Compact, app.view_mode),
            view_mode_btn(UiIcon::ViewColumns, ViewMode::MillerColumns, app.view_mode),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding(3)
    .style(ui_theme::segmented_track);

    let split_btn = button(icon(
        UiIcon::SplitPane,
        15.0,
        if app.dual_pane {
            IconTone::Accent
        } else {
            IconTone::Secondary
        },
    ))
    .padding([7, 8])
    .style(move |t, s| ui_theme::icon_btn(t, s, app.dual_pane))
    .on_press(Message::ToggleDualPane);

    let info_btn = button(icon(
        UiIcon::Inspector,
        15.0,
        if app.config.preview_pane_visible {
            IconTone::Accent
        } else {
            IconTone::Secondary
        },
    ))
    .padding([7, 8])
    .style(move |t, s| ui_theme::icon_btn(t, s, app.config.preview_pane_visible))
    .on_press(Message::TogglePreviewPane);

    let menu_open = matches!(app.dropdown, Some(ActiveDropdown::MainMenu));
    let menu_btn = button(icon(
        UiIcon::MoreHorizontal,
        16.0,
        if menu_open {
            IconTone::Accent
        } else {
            IconTone::Primary
        },
    ))
    .padding([7, 8])
    .style(move |t, s| ui_theme::icon_btn(t, s, menu_open))
    .on_press(Message::ToggleDropdown(ActiveDropdown::MainMenu));

    container(
        row![
            nav_group,
            refresh_btn,
            location_widget,
            filter_box,
            view_modes,
            split_btn,
            info_btn,
            menu_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 12])
    .width(Length::Fill)
    .style(ui_theme::header_bar)
    .into()
}

fn view_mode_btn<'a>(kind: UiIcon, mode: ViewMode, active: ViewMode) -> Element<'a, Message> {
    let is_active = active == mode;
    button(icon(
        kind,
        15.0,
        if is_active {
            IconTone::Primary
        } else {
            IconTone::Secondary
        },
    ))
    .padding([5, 8])
    .style(move |t, s| ui_theme::seg_btn(t, s, is_active))
    .on_press(Message::SetViewMode(mode))
    .into()
}

fn view_breadcrumbs<'a>(path: &'a Path, prefetcher: &Arc<DirPrefetcher>) -> Element<'a, Message> {
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    let mut accumulated = PathBuf::new();

    for comp in path.components() {
        let label = match comp {
            Component::RootDir => {
                accumulated.push("/");
                "/".to_string()
            }
            Component::Prefix(p) => {
                accumulated.push(p.as_os_str());
                p.as_os_str().to_string_lossy().into_owned()
            }
            Component::Normal(part) => {
                accumulated.push(part);
                part.to_string_lossy().into_owned()
            }
            _ => continue,
        };
        parts.push((label, accumulated.clone()));
    }

    let total = parts.len();
    let mut crumbs = row![].spacing(2).align_y(Alignment::Center);

    for (idx, (label, target)) in parts.into_iter().enumerate() {
        if idx > 0 {
            crumbs = crumbs.push(icon(UiIcon::ChevronSmallRight, 12.0, IconTone::Muted));
        }

        let is_last = idx + 1 == total;
        let btn = mouse_area(
            button(text(label).size(12.5))
                .padding([4, 7])
                .style(move |t, s| ui_theme::crumb_btn(t, s, is_last))
                .on_press(Message::NavigateTo(target.clone())),
        )
        .on_middle_press(Message::OpenPathInNewTab(target.clone()));

        crumbs = crumbs.push(hover_prefetch(btn, target, Arc::clone(prefetcher)));
    }

    let edit_trigger = mouse_area(space().width(Length::Fill).height(Length::Fixed(24.0)))
        .on_press(Message::StartEditingLocation);

    crumbs = crumbs.push(edit_trigger);

    container(crumbs)
        .padding([3, 8])
        .width(Length::FillPortion(4))
        .style(ui_theme::breadcrumb_bar)
        .into()
}

fn view_pane_container<'a>(app: &'a QuickFm, pane_idx: usize) -> Element<'a, Message> {
    let pane = &app.panes[pane_idx];
    let tab = pane.active();
    let is_active_pane = app.active_pane == pane_idx;

    let mut file_pane = view_file_pane(app, pane_idx, tab);
    if let Location::Local(dir) = &tab.location {
        let pane_dest = DropDestination::PaneDir {
            pane_idx,
            dir: dir.clone(),
        };
        let highlighted =
            app.drag_hover_target.as_ref() == Some(&pane_dest) && !app.is_dragging_within_dir(dir);
        file_pane = drop_zone(file_pane, pane_dest, 1, highlighted, 4.0);
    }

    let inner = if app.chooser.is_some() {
        column![file_pane].width(Length::Fill).height(Length::Fill)
    } else {
        let tabs_bar = view_pane_tabs(app, pane_idx, pane, is_active_pane);
        column![
            tabs_bar,
            rule::horizontal(1).style(ui_theme::hairline_rule),
            file_pane
        ]
        .width(Length::Fill)
        .height(Length::Fill)
    };

    let wrapped = container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |theme: &Theme| {
            let pal = UiPalette::from_theme(theme);
            if app.dual_pane && is_active_pane {
                container::Style {
                    background: Some(Background::Color(pal.canvas)),
                    border: Border {
                        color: pal.accent_border,
                        width: 1.5,
                        radius: 2.0.into(),
                    },
                    ..Default::default()
                }
            } else {
                ui_theme::canvas_surface(theme)
            }
        });

    mouse_area(wrapped)
        .on_press(Message::FocusPane(pane_idx))
        .into()
}

fn view_pane_tabs<'a>(
    app: &'a QuickFm,
    pane_idx: usize,
    pane: &'a Pane,
    is_active_pane: bool,
) -> Element<'a, Message> {
    let mut tab_row = row![].spacing(4).align_y(Alignment::Center);

    for (idx, tab) in pane.tabs.iter().enumerate() {
        let is_active = idx == pane.active_tab;
        let label = if tab.pinned {
            format!("• {}", tab.title())
        } else {
            tab.title()
        };

        let mut tab_content = row![
            icon(
                UiIcon::Folder,
                13.0,
                if is_active && is_active_pane {
                    IconTone::Accent
                } else {
                    IconTone::Muted
                },
            ),
            text(label).size(12),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if pane.tabs.len() > 1 && !tab.pinned {
            tab_content = tab_content.push(
                button(icon(UiIcon::Close, 11.0, IconTone::Muted))
                    .padding([2, 3])
                    .style(|t, s| ui_theme::icon_btn(t, s, false))
                    .on_press(Message::CloseTab(pane_idx, idx)),
            );
        }

        let tab_dir = tab.current_dir().to_path_buf();
        let select_btn = drop_zone(
            mouse_area(
                button(tab_content)
                    .padding([5, 10])
                    .style(move |t, s| ui_theme::tab_btn(t, s, is_active, is_active_pane))
                    .on_press(Message::SelectTab(pane_idx, idx)),
            )
            .on_middle_press(Message::CloseTab(pane_idx, idx))
            .on_right_press(Message::TabRightClicked(pane_idx, idx))
            .on_release(Message::DragDropOnDir(tab_dir.clone())),
            DropDestination::Dir(tab_dir.clone()),
            2,
            app.is_drop_dir_highlighted(&tab_dir),
            7.0,
        );

        tab_row = tab_row.push(select_btn);
    }

    tab_row = tab_row.push(
        button(icon(UiIcon::Plus, 14.0, IconTone::Secondary))
            .padding([5, 7])
            .style(|t, s| ui_theme::icon_btn(t, s, false))
            .on_press(Message::NewTab(pane_idx)),
    );

    if is_active_pane {
        tab_row = tab_row.push(
            mouse_area(space().width(Length::Fill).height(Length::Fixed(24.0)))
                .on_double_click(Message::NewTab(pane_idx)),
        );
        if let Some(git) = &pane.active().git_status
            && !git.branch.is_empty()
        {
            tab_row = tab_row.push(
                container(
                    row![
                        icon(UiIcon::GitBranch, 12.0, IconTone::Accent),
                        text(&git.branch).size(11),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([3, 9])
                .style(ui_theme::badge_pill),
            );
        }
        if app.dual_pane {
            tab_row = tab_row
                .push(
                    button(text("Copy →").size(11))
                        .padding([4, 8])
                        .style(|t, s| ui_theme::icon_btn(t, s, false))
                        .on_press(Message::CrossPaneCopy),
                )
                .push(
                    button(text("Move →").size(11))
                        .padding([4, 8])
                        .style(|t, s| ui_theme::icon_btn(t, s, false))
                        .on_press(Message::CrossPaneMove),
                )
                .push(
                    button(
                        text(match app.split_orientation {
                            SplitOrientation::Horizontal => "H | V",
                            SplitOrientation::Vertical => "V — H",
                        })
                        .size(11),
                    )
                    .padding([4, 8])
                    .style(|t, s| ui_theme::icon_btn(t, s, false))
                    .on_press(Message::ToggleSplitOrientation),
                );
        }

        let can_undo = app.undo_journal.can_undo();
        tab_row = tab_row
            .push(
                button(icon(UiIcon::FolderPlus, 15.0, IconTone::Secondary))
                    .padding([5, 7])
                    .style(|t, s| ui_theme::icon_btn(t, s, false))
                    .on_press(Message::OpenCreateDirModal),
            )
            .push(
                button(icon(
                    UiIcon::Undo,
                    14.0,
                    if can_undo {
                        IconTone::Primary
                    } else {
                        IconTone::Muted
                    },
                ))
                .padding([5, 7])
                .style(|t, s| ui_theme::icon_btn(t, s, false))
                .on_press_maybe(can_undo.then_some(Message::Undo)),
            );
    }

    container(tab_row)
        .padding([5, 10])
        .width(Length::Fill)
        .style(ui_theme::tab_strip_surface)
        .into()
}

fn view_sidebar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let is_places = app.config.sidebar_mode == SidebarMode::Places;
    let is_tree = app.config.sidebar_mode == SidebarMode::Tree;

    let mode_switch = container(
        row![
            button(
                row![
                    icon(
                        UiIcon::Home,
                        13.0,
                        if is_places {
                            IconTone::Primary
                        } else {
                            IconTone::Muted
                        },
                    ),
                    text("Places").size(11.5),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .width(Length::FillPortion(1))
            .padding([5, 8])
            .style(move |t, s| ui_theme::seg_btn(t, s, is_places))
            .on_press(Message::SetSidebarMode(SidebarMode::Places)),
            button(
                row![
                    icon(
                        UiIcon::Tree,
                        13.0,
                        if is_tree {
                            IconTone::Primary
                        } else {
                            IconTone::Muted
                        },
                    ),
                    text("Tree").size(11.5),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .width(Length::FillPortion(1))
            .padding([5, 8])
            .style(move |t, s| ui_theme::seg_btn(t, s, is_tree))
            .on_press(Message::SetSidebarMode(SidebarMode::Tree)),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(ui_theme::segmented_track);

    let current = tab.current_dir();
    let content: Element<'a, Message> =
        match app.config.sidebar_mode {
            SidebarMode::Places => {
                let mut items = column![].spacing(2);

                let net_volumes: Vec<&VolumeDevice> =
                    app.volumes.iter().filter(|v| v.is_network).collect();
                if !net_volumes.is_empty() {
                    items = items.push(sidebar_heading("NETWORK"));
                    for volume in net_volumes {
                        let active = volume.mount_point.as_deref().is_some_and(
                            |mp| matches!(&tab.location, Location::Local(p) if p == mp),
                        );
                        items = items.push(view_volume_device(volume, active, &app.prefetcher));
                    }
                    items = items.push(space().height(10));
                }

                items = items.push(sidebar_heading("PLACES"));
                let recent_active = matches!(tab.location, Location::Recent);
                items = items.push(
                    button(
                        row![
                            icon(
                                UiIcon::Clock,
                                15.0,
                                if recent_active {
                                    IconTone::Accent
                                } else {
                                    IconTone::Secondary
                                },
                            ),
                            text("Recent").size(12.5),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(move |t, s| ui_theme::sidebar_row_btn(t, s, recent_active))
                    .on_press(Message::OpenRecent),
                );
                let starred_active = matches!(tab.location, Location::Starred);
                items = items.push(
                    button(
                        row![
                            icon(
                                UiIcon::Star,
                                15.0,
                                if starred_active {
                                    IconTone::Accent
                                } else {
                                    IconTone::Custom(Color::from_rgb8(230, 179, 64))
                                },
                            ),
                            text("Starred").size(12.5),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(move |t, s| ui_theme::sidebar_row_btn(t, s, starred_active))
                    .on_press(Message::OpenStarred),
                );
                for place in &app.places {
                    items = items.push(view_place_button(
                        place,
                        matches!(&tab.location, Location::Local(p) if p == &place.path),
                        app.is_drop_dir_highlighted(&place.path),
                        &app.prefetcher,
                    ));
                }

                let trash_active = matches!(tab.location, Location::Trash);
                let trash_highlighted =
                    app.drag_hover_target.as_ref() == Some(&DropDestination::Trash);
                items = items.push(drop_zone(
                    button(
                        row![
                            icon(
                                UiIcon::Trash,
                                15.0,
                                if trash_active {
                                    IconTone::Accent
                                } else {
                                    IconTone::Secondary
                                },
                            ),
                            text("Trash").size(12.5),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(move |t, s| ui_theme::sidebar_row_btn(t, s, trash_active))
                    .on_press(Message::OpenTrash),
                    DropDestination::Trash,
                    2,
                    trash_highlighted,
                    7.0,
                ));

                let cur_bookmarked = app.bookmarks.iter().any(|b| b.path == current);
                items = items.push(space().height(12)).push(
                    container(
                        row![
                            text("BOOKMARKS").size(10.5).style(|t: &Theme| text::Style {
                                color: Some(UiPalette::from_theme(t).text_muted),
                            }),
                            space::horizontal(),
                            button(icon(
                                if cur_bookmarked {
                                    UiIcon::Close
                                } else {
                                    UiIcon::Plus
                                },
                                12.0,
                                IconTone::Secondary,
                            ))
                            .padding([2, 4])
                            .style(|t, s| ui_theme::icon_btn(t, s, false))
                            .on_press(Message::ToggleBookmarkCurrent),
                        ]
                        .align_y(Alignment::Center),
                    )
                    .padding([2, 8]),
                );

                if app.bookmarks.is_empty() {
                    items = items.push(
                        container(text("Click + or Ctrl+D to add").size(11.5).style(
                            |t: &Theme| text::Style {
                                color: Some(UiPalette::from_theme(t).text_muted),
                            },
                        ))
                        .padding([4, 10]),
                    );
                } else {
                    for bm in &app.bookmarks {
                        let active = current == bm.path;
                        let nav_btn = drop_zone(
                            hover_prefetch(
                                mouse_area(
                                    button(
                                        row![
                                            icon(
                                                UiIcon::Star,
                                                14.0,
                                                if active {
                                                    IconTone::Accent
                                                } else {
                                                    IconTone::Custom(Color::from_rgb8(230, 179, 64))
                                                },
                                            ),
                                            text(&bm.name).size(12.5).width(Length::Fill),
                                        ]
                                        .spacing(9)
                                        .align_y(Alignment::Center),
                                    )
                                    .width(Length::Fill)
                                    .padding([6, 10])
                                    .style(move |t, s| ui_theme::sidebar_row_btn(t, s, active))
                                    .on_press(Message::NavigateTo(bm.path.clone())),
                                )
                                .on_middle_press(Message::OpenPathInNewTab(bm.path.clone()))
                                .on_right_press(Message::BookmarkRightClicked(bm.path.clone()))
                                .on_release(Message::DragDropOnDir(bm.path.clone())),
                                bm.path.clone(),
                                Arc::clone(&app.prefetcher),
                            ),
                            DropDestination::Dir(bm.path.clone()),
                            2,
                            app.is_drop_dir_highlighted(&bm.path),
                            7.0,
                        );

                        items = items.push(nav_btn);
                    }
                }

                let local_volumes: Vec<&VolumeDevice> =
                    app.volumes.iter().filter(|v| !v.is_network).collect();
                if !local_volumes.is_empty() {
                    items = items
                        .push(space().height(12))
                        .push(sidebar_heading("DEVICES"));

                    for volume in local_volumes {
                        let active = volume.mount_point.as_deref().is_some_and(
                            |mp| matches!(&tab.location, Location::Local(p) if p == mp),
                        );
                        items = items.push(view_volume_device(volume, active, &app.prefetcher));
                    }
                }

                items = items.push(space().height(10)).push(
                    button(
                        row![
                            icon(UiIcon::Server, 14.5, IconTone::Secondary),
                            text("Connect to Server...").size(12.5),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(|t, s| ui_theme::sidebar_row_btn(t, s, false))
                    .on_press(Message::OpenConnectServerModal),
                );

                scrollable(items.padding([4, 2]))
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(5)
                            .scroller_width(4)
                            .margin(1),
                    ))
                    .style(ui_theme::slim_scrollable)
                    .height(Length::Fill)
                    .into()
            }
            SidebarMode::Tree => {
                let mut rows = column![].spacing(2);
                for (path, depth, is_expanded) in app.tree.flattened_rows() {
                    let indent = (depth as f32) * 12.0;
                    let label = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| path.display().to_string());
                    let active = current == path;

                    let exp_btn = button(icon(
                        if is_expanded {
                            UiIcon::ChevronDown
                        } else {
                            UiIcon::ChevronSmallRight
                        },
                        12.0,
                        IconTone::Muted,
                    ))
                    .padding([4, 4])
                    .style(|t, s| ui_theme::icon_btn(t, s, false))
                    .on_press(Message::TreeToggleExpand(path.clone()));

                    let nav_btn = drop_zone(
                        hover_prefetch(
                            button(
                                row![
                                    icon(
                                        UiIcon::Folder,
                                        14.0,
                                        if active {
                                            IconTone::Accent
                                        } else {
                                            IconTone::Secondary
                                        },
                                    ),
                                    text(label).size(12.5),
                                ]
                                .spacing(7)
                                .align_y(Alignment::Center),
                            )
                            .width(Length::Fill)
                            .padding([5, 8])
                            .style(move |t, s| ui_theme::sidebar_row_btn(t, s, active))
                            .on_press(Message::NavigateTo(path.clone())),
                            path.clone(),
                            Arc::clone(&app.prefetcher),
                        ),
                        DropDestination::Dir(path.clone()),
                        2,
                        app.is_drop_dir_highlighted(&path),
                        7.0,
                    );

                    rows = rows.push(
                        container(row![exp_btn, nav_btn].spacing(2).align_y(Alignment::Center))
                            .padding(Padding {
                                left: indent,
                                top: 0.0,
                                right: 0.0,
                                bottom: 0.0,
                            }),
                    );
                }
                scrollable(rows.padding([4, 2]))
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(5)
                            .scroller_width(4)
                            .margin(1),
                    ))
                    .style(ui_theme::slim_scrollable)
                    .height(Length::Fill)
                    .into()
            }
        };

    container(column![mode_switch, content].spacing(10).padding([10, 8]))
        .width(Length::Fixed(app.config.sidebar_width.max(226.0)))
        .height(Length::Fill)
        .style(ui_theme::sidebar_surface)
        .into()
}

fn sidebar_heading<'a>(label: &'static str) -> Element<'a, Message> {
    container(text(label).size(10.5).style(|t: &Theme| text::Style {
        color: Some(UiPalette::from_theme(t).text_muted),
    }))
    .padding([3, 10])
    .into()
}

fn view_volume_device<'a>(
    vol: &'a VolumeDevice,
    active: bool,
    prefetcher: &Arc<DirPrefetcher>,
) -> Element<'a, Message> {
    let nav_action = match &vol.mount_point {
        Some(mp) => Message::NavigateTo(mp.clone()),
        None if !vol.object_path.is_empty() => Message::MountVolume(vol.object_path.clone()),
        None => match &vol.fstab_target {
            Some(mp) => Message::MountVolume(mp.display().to_string()),
            None => Message::Noop,
        },
    };

    let icon_widget: Element<'a, Message> = if vol.is_network {
        render_network_folder_icon(17.0)
    } else if vol.removable {
        icon(
            UiIcon::Usb,
            15.0,
            if active {
                IconTone::Accent
            } else {
                IconTone::Secondary
            },
        )
    } else {
        icon(
            UiIcon::HardDrive,
            15.0,
            if active {
                IconTone::Accent
            } else {
                IconTone::Secondary
            },
        )
    };

    let main_raw = button(
        row![icon_widget, text(&vol.label).size(12.5).width(Length::Fill)]
            .spacing(9)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 10])
    .style(move |t, s| ui_theme::sidebar_row_btn(t, s, active))
    .on_press(nav_action);

    let main_btn: Element<'a, Message> = match &vol.mount_point {
        Some(mp) if !vol.is_network => hover_prefetch(main_raw, mp.clone(), Arc::clone(prefetcher)),
        _ => main_raw.into(),
    };

    let mut top = row![main_btn].spacing(2).align_y(Alignment::Center);

    let unmount_target: Option<String> = if vol.mount_point.is_some() {
        if !vol.object_path.is_empty() {
            Some(vol.object_path.clone())
        } else {
            vol.mount_point.as_ref().map(|mp| mp.display().to_string())
        }
    } else {
        None
    };

    if (vol.ejectable || vol.removable)
        && let Some(drive_path) = &vol.drive_path
    {
        top = top.push(
            button(icon(UiIcon::Eject, 12.0, IconTone::Muted))
                .padding([5, 6])
                .style(|t, s| ui_theme::icon_btn(t, s, false))
                .on_press(Message::EjectDrive(
                    vol.object_path.clone(),
                    drive_path.clone(),
                )),
        );
    } else if let Some(target) = unmount_target {
        top = top.push(
            button(icon(UiIcon::Eject, 12.0, IconTone::Muted))
                .padding([5, 6])
                .style(|t, s| ui_theme::icon_btn(t, s, false))
                .on_press(Message::UnmountVolume(target)),
        );
    }

    let mut col = column![top].spacing(3);
    if vol.total_bytes > 0 && vol.mount_point.is_some() {
        col = col.push(
            container(
                column![
                    progress_bar(0.0..=1.0, vol.used_fraction())
                        .girth(4)
                        .style(ui_theme::drive_progress),
                    text(format!(
                        "{} free of {}",
                        format_size(vol.available_bytes, BINARY),
                        format_size(vol.total_bytes, BINARY)
                    ))
                    .size(10)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_muted),
                    }),
                ]
                .spacing(3),
            )
            .padding([0, 10]),
        );
    }
    container(col).padding([1, 0]).into()
}

fn view_place_button<'a>(
    place: &'a Place,
    active: bool,
    drop_highlighted: bool,
    prefetcher: &Arc<DirPrefetcher>,
) -> Element<'a, Message> {
    let kind_icon = match place.kind {
        PlaceKind::Home => UiIcon::Home,
        PlaceKind::Desktop => UiIcon::Desktop,
        PlaceKind::Documents => UiIcon::Documents,
        PlaceKind::Downloads => UiIcon::Downloads,
        PlaceKind::Music => UiIcon::Music,
        PlaceKind::Pictures => UiIcon::Pictures,
        PlaceKind::Videos => UiIcon::Videos,
        PlaceKind::Root | PlaceKind::Volume => UiIcon::HardDrive,
    };

    let area = mouse_area(
        button(
            row![
                icon(
                    kind_icon,
                    15.0,
                    if active {
                        IconTone::Accent
                    } else {
                        IconTone::Secondary
                    },
                ),
                text(&place.name).size(12.5),
            ]
            .spacing(9)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(move |t, s| ui_theme::sidebar_row_btn(t, s, active))
        .on_press(Message::NavigateTo(place.path.clone())),
    )
    .on_release(Message::DragDropOnDir(place.path.clone()));

    let prefetched = hover_prefetch(area, place.path.clone(), Arc::clone(prefetcher));
    drop_zone(
        prefetched,
        DropDestination::Dir(place.path.clone()),
        2,
        drop_highlighted,
        7.0,
    )
}

fn view_file_pane<'a>(app: &'a QuickFm, pane_idx: usize, tab: &'a Tab) -> Element<'a, Message> {
    if app.view_mode == ViewMode::MillerColumns {
        return view_miller_columns(app, pane_idx, tab);
    }

    let content: Element<'a, Message> = if tab.loading && tab.visible_indices.is_empty() {
        container(
            text(if tab.search_tab.is_some() {
                "Searching..."
            } else {
                "Loading folder..."
            })
            .size(13.5)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_muted),
            }),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    } else if let Some(err) = &tab.error {
        container(text(err).size(13.5).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).danger),
        }))
        .padding(24)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else if tab.visible_indices.is_empty() {
        let empty_msg = if tab.filter.trim().is_empty() {
            "This folder is empty"
        } else {
            "No items match your filter"
        };
        let empty_sub = if tab.filter.trim().is_empty() {
            "Right-click anywhere to create a folder or file"
        } else {
            "Press Escape to clear the active filter"
        };
        mouse_area(
            container(
                column![
                    icon(UiIcon::Folder, 36.0, IconTone::Muted),
                    text(empty_msg).size(14.5),
                    text(empty_sub).size(12).style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).text_muted),
                    }),
                ]
                .spacing(6)
                .align_x(Alignment::Center),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        )
        .on_right_press(Message::EmptyAreaRightClicked(pane_idx))
        .into()
    } else {
        let empty_tail: Element<'a, Message> =
            mouse_area(space().width(Length::Fill).height(Length::Fixed(100.0)))
                .on_press(Message::StartMarquee)
                .on_right_press(Message::EmptyAreaRightClicked(pane_idx))
                .into();

        let visible = &tab.visible_indices;
        let needs_thumbs =
            tab.has_pending_thumbnails(&app.assets, app.view_mode, app.config.thumbnails_enabled);
        let zoom = app.config.zoom_scale();

        match app.view_mode {
            ViewMode::DetailedList | ViewMode::MillerColumns => virtual_list(
                visible,
                (34.0 * zoom).clamp(26.0, 56.0),
                1.0,
                tab.viewport,
                24,
                tab.scroll_id.clone(),
                move |vp| Message::ViewportScrolled(pane_idx, vp),
                extract_scroll_viewport,
                |vis_idx, &entry_idx| view_entry_row(app, pane_idx, tab, vis_idx, entry_idx),
                Some(empty_tail),
            ),
            ViewMode::Icon => virtual_grid(
                visible,
                (116.0 * zoom).round(),
                (108.0 * zoom).round(),
                8.0,
                tab.viewport,
                4,
                needs_thumbs,
                tab.scroll_id.clone(),
                move |vp| Message::ViewportScrolled(pane_idx, vp),
                extract_scroll_viewport,
                |_vis_idx, &entry_idx| view_icon_card(app, pane_idx, tab, entry_idx, false),
                Some(empty_tail),
            ),
            ViewMode::Compact => virtual_grid(
                visible,
                (216.0 * zoom).clamp(165.0, 340.0).round(),
                (34.0 * zoom).clamp(26.0, 54.0).round(),
                6.0,
                tab.viewport,
                6,
                needs_thumbs,
                tab.scroll_id.clone(),
                move |vp| Message::ViewportScrolled(pane_idx, vp),
                extract_scroll_viewport,
                |_vis_idx, &entry_idx| view_compact_tile(app, pane_idx, tab, entry_idx),
                Some(empty_tail),
            ),
            ViewMode::Thumbnail => virtual_grid(
                visible,
                (162.0 * zoom).round(),
                (172.0 * zoom).round(),
                10.0,
                tab.viewport,
                3,
                needs_thumbs,
                tab.scroll_id.clone(),
                move |vp| Message::ViewportScrolled(pane_idx, vp),
                extract_scroll_viewport,
                |_vis_idx, &entry_idx| view_icon_card(app, pane_idx, tab, entry_idx, true),
                Some(empty_tail),
            ),
        }
    };

    let mut pane_col = column![].width(Length::Fill).height(Length::Fill);

    if let Some(st) = &tab.search_tab {
        let count = tab.entries.len();
        let status_label = if tab.loading {
            format!(
                "Searching '{}' in {} — {count} match(es) so far...",
                st.label,
                st.root.display()
            )
        } else if st.cancelled {
            format!(
                "Stopped search '{}' in {} — {count} match(es)",
                st.label,
                st.root.display()
            )
        } else {
            format!(
                "Search '{}' in {} — {count} match(es)",
                st.label,
                st.root.display()
            )
        };

        let mut banner_row = row![
            icon(UiIcon::Search, 14.5, IconTone::Accent),
            text(status_label).size(12.5),
            space::horizontal(),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if tab.loading {
            banner_row = banner_row.push(
                button(text("Stop").size(12))
                    .padding([4, 12])
                    .style(ui_theme::danger_cta_btn)
                    .on_press(Message::StopSearch(pane_idx, tab.id)),
            );
        }
        banner_row = banner_row.push(
            button(text("New Search...").size(12))
                .padding([4, 10])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::OpenFindFilesModal),
        );

        pane_col = pane_col
            .push(
                container(banner_row)
                    .padding([7, 14])
                    .width(Length::Fill)
                    .style(ui_theme::tab_strip_surface),
            )
            .push(rule::horizontal(1).style(ui_theme::hairline_rule));
    } else if matches!(tab.location, Location::Recent) {
        pane_col = pane_col
            .push(
                container(
                    row![
                        icon(UiIcon::Clock, 15.0, IconTone::Accent),
                        text("Recent Files").size(13),
                        space::horizontal(),
                        button(text("Clear Recent").size(12))
                            .padding([5, 12])
                            .style(ui_theme::secondary_cta_btn)
                            .on_press(Message::ClearRecentFiles),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .width(Length::Fill)
                .style(ui_theme::tab_strip_surface),
            )
            .push(rule::horizontal(1).style(ui_theme::hairline_rule));
    } else if matches!(tab.location, Location::Starred) {
        pane_col = pane_col
            .push(
                container(
                    row![
                        icon(
                            UiIcon::Star,
                            15.0,
                            IconTone::Custom(Color::from_rgb8(230, 179, 64))
                        ),
                        text("Starred Files").size(13),
                        space::horizontal(),
                        text("Right-click any file or folder to star or unstar")
                            .size(11.5)
                            .style(|t: &Theme| text::Style {
                                color: Some(UiPalette::from_theme(t).text_muted),
                            }),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .width(Length::Fill)
                .style(ui_theme::tab_strip_surface),
            )
            .push(rule::horizontal(1).style(ui_theme::hairline_rule));
    } else if matches!(tab.location, Location::Trash) {
        pane_col = pane_col
            .push(
                container(
                    row![
                        icon(UiIcon::Trash, 15.0, IconTone::Secondary),
                        text("Trash").size(13),
                        space::horizontal(),
                        button(text("Restore Selected").size(12))
                            .padding([5, 12])
                            .style(ui_theme::primary_cta_btn)
                            .on_press(Message::RestoreSelectedTrash),
                        button(text("Delete Permanently").size(12))
                            .padding([5, 12])
                            .style(ui_theme::secondary_cta_btn)
                            .on_press(Message::PurgeSelectedTrash),
                        button(text("Empty Trash").size(12))
                            .padding([5, 12])
                            .style(ui_theme::danger_cta_btn)
                            .on_press(Message::EmptyTrash),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding([8, 14])
                .width(Length::Fill)
                .style(ui_theme::tab_strip_surface),
            )
            .push(rule::horizontal(1).style(ui_theme::hairline_rule));
    }

    if matches!(app.view_mode, ViewMode::DetailedList) {
        let header = view_column_headers(app);
        pane_col
            .push(header)
            .push(rule::horizontal(1).style(ui_theme::hairline_rule))
            .push(content)
            .into()
    } else {
        pane_col.push(content).into()
    }
}

fn view_miller_columns<'a>(
    app: &'a QuickFm,
    pane_idx: usize,
    tab: &'a Tab,
) -> Element<'a, Message> {
    if tab.miller_columns.is_empty() {
        return container(
            text("Loading columns...")
                .size(13)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    let mut cols_row = row![].height(Length::Fill).width(Length::Fill);
    for (col_idx, col) in tab.miller_columns.iter().enumerate() {
        if col_idx > 0 {
            cols_row = cols_row.push(rule::vertical(1).style(ui_theme::hairline_rule));
        }

        let col_title = col
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| col.dir.display().to_string());

        let mut list = column![].spacing(1).padding([4, 6]);
        for entry in col.entries.iter().take(500) {
            let is_active = col.active_child.as_ref() == Some(&entry.path)
                || tab.selection.is_selected(&entry.path);
            let icon_el = render_entry_icon(&app.assets, entry, None, 17.0);

            let mut item_row = row![
                icon_el,
                text(truncate_label(&entry.name, 24))
                    .size(12.5)
                    .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if entry.is_directory() {
                item_row = item_row.push(icon(UiIcon::ChevronSmallRight, 12.0, IconTone::Muted));
            }

            let mut item_widget = DraggableEntry::new(item_row, move |t, s| {
                ui_theme::sidebar_row_btn(t, s, is_active)
            })
            .width(Length::Fill)
            .padding([5, 8])
            .on_left_press(Message::MillerEntryClicked(
                pane_idx,
                entry.path.clone(),
                entry.is_directory(),
            ))
            .on_right_press(Message::EntryRightClicked(pane_idx, entry.path.clone()));

            if entry.is_directory() {
                item_widget =
                    item_widget.on_left_release(Message::DragDropOnDir(entry.path.clone()));
            }

            let mut item_el: Element<'a, Message> = item_widget.into();
            if entry.is_directory() {
                if entry.access != AccessLevel::NoAccess {
                    item_el =
                        hover_prefetch(item_el, entry.path.clone(), Arc::clone(&app.prefetcher));
                }
                item_el = drop_zone(
                    item_el,
                    DropDestination::Dir(entry.path.clone()),
                    3,
                    app.is_drop_dir_highlighted(&entry.path),
                    7.0,
                );
            }
            list = list.push(item_el);
        }

        cols_row = cols_row.push(
            column![
                container(text(col_title).size(11).style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                }))
                .padding([6, 12]),
                rule::horizontal(1).style(ui_theme::hairline_rule),
                scrollable(list)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(5)
                            .scroller_width(4)
                            .margin(1),
                    ))
                    .style(ui_theme::slim_scrollable)
                    .height(Length::Fill)
                    .width(Length::Fill),
            ]
            .width(Length::FillPortion(1))
            .height(Length::Fill),
        );
    }

    cols_row.into()
}

fn view_column_headers(app: &QuickFm) -> Element<'_, Message> {
    let sort_btn = |label: &str, col: SortColumn, portion: u16| -> Element<'_, Message> {
        let active = app.sort.column == col;
        let text_str = if active {
            let arrow = match app.sort.order {
                SortOrder::Ascending => "↑",
                SortOrder::Descending => "↓",
            };
            format!("{label} {arrow}")
        } else {
            label.to_string()
        };
        button(text(text_str).size(11.5))
            .padding([5, 8])
            .width(Length::FillPortion(portion))
            .style(move |t, s| ui_theme::col_header_btn(t, s, active))
            .on_press(Message::SortBy(col))
            .into()
    };

    let mut hdr = row![
        sort_btn("Name", SortColumn::Name, 6),
        sort_btn("Size", SortColumn::Size, 2),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if app.config.show_type_column {
        hdr = hdr.push(sort_btn("Type", SortColumn::Type, 3));
    }

    hdr = hdr.push(sort_btn("Modified", SortColumn::Modified, 3));

    if app.config.show_created_column {
        hdr = hdr.push(sort_btn("Created", SortColumn::Created, 3));
    }

    if app.config.show_permissions_column {
        hdr = hdr.push(sort_btn("Permissions", SortColumn::Permissions, 2));
    }

    if app.config.show_owner_column {
        hdr = hdr.push(sort_btn("Owner", SortColumn::Owner, 1));
    }

    let cols_open = matches!(app.dropdown, Some(ActiveDropdown::Columns));
    hdr = hdr.push(
        button(icon(
            UiIcon::Sliders,
            13.0,
            if cols_open {
                IconTone::Accent
            } else {
                IconTone::Muted
            },
        ))
        .padding([4, 6])
        .style(move |t, s| ui_theme::icon_btn(t, s, cols_open))
        .on_press(Message::ToggleDropdown(ActiveDropdown::Columns)),
    );

    container(hdr).padding([3, 12]).width(Length::Fill).into()
}

fn extract_scroll_viewport(msg: &Message) -> Option<scrollable::Viewport> {
    match msg {
        Message::ViewportScrolled(_, vp) => Some(*vp),
        _ => None,
    }
}

fn view_entry_row<'a>(
    app: &'a QuickFm,
    pane_idx: usize,
    tab: &'a Tab,
    vis_idx: usize,
    entry_idx: usize,
) -> Element<'a, Message> {
    let entry = &tab.entries[entry_idx];
    let meta = tab.display_meta(entry_idx);
    let is_selected = tab.selection.is_selected(&entry.path);
    let is_cursor = tab.selection.is_cursor(&entry.path);
    let is_cut = app.is_cut_path(&entry.path);
    let alt_row = vis_idx % 2 == 1;
    let rename_val = app
        .inline_rename
        .as_ref()
        .filter(|r| r.path == entry.path)
        .map(|r| r.value.as_str());

    let is_dimmed = entry.is_hidden && app.config.dim_hidden_files;
    let zoom = app.config.zoom_scale();
    let row_h = (34.0 * zoom).clamp(26.0, 56.0);
    let icon_px = (20.0 * zoom).clamp(16.0, 34.0);
    let thumb_px = (22.0 * zoom).clamp(18.0, 38.0);
    let font_px = (13.5 * zoom.sqrt()).clamp(11.5, 17.5);
    let broken_sym = entry.is_symlink
        && entry.symlink_target.is_some()
        && !entry.is_dir_target
        && entry.kind == quickfm_core::EntryKind::Symlink
        && entry.size == 0
        && entry.mode.is_none();

    let icon_el: Element<'a, Message> = if let Some(handle) = app.assets.thumbnail_for(&entry.path)
    {
        with_entry_charms(
            image::Image::new(handle.clone())
                .width(Length::Fixed(thumb_px))
                .height(Length::Fixed(thumb_px))
                .opacity(if is_dimmed { 0.56_f32 } else { 1.0_f32 })
                .into(),
            entry.access,
            entry.is_symlink,
            broken_sym,
            thumb_px,
        )
    } else {
        render_entry_icon_dimmed(
            &app.assets,
            entry,
            meta.map(|m| m.mime.as_str()),
            icon_px,
            is_dimmed,
        )
    };

    let name_widget: Element<'a, Message> = if let Some(val) = rename_val {
        text_input("New name...", val)
            .id(Id::new(INLINE_RENAME_INPUT_ID))
            .on_input(Message::InlineRenameChanged)
            .on_submit(Message::CommitInlineRename)
            .style(ui_theme::pill_input)
            .padding([3, 8])
            .size(13)
            .width(Length::Fill)
            .into()
    } else {
        let git_badge = tab
            .git_status
            .as_ref()
            .and_then(|g| g.files.get(&entry.path))
            .map(|s| s.badge());
        let is_starred = app.starred.is_starred(&entry.path);

        if !is_cut && !is_dimmed && !is_starred && tab.search_tab.is_none() && git_badge.is_none() {
            text(&entry.name).size(font_px).into()
        } else {
            let star_prefix = if is_starred { "★ " } else { "" };
            let badge_suffix = git_badge.map(|b| format!("  {b}")).unwrap_or_default();
            let display = if is_cut {
                format!("{star_prefix}{}  [cut]", entry.name)
            } else if let Some(st) = &tab.search_tab {
                let rel = entry
                    .path
                    .strip_prefix(&st.root)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| entry.path.display().to_string());
                if let Some((line_no, snippet)) = st.matched_lines.get(&entry.path) {
                    format!("{star_prefix}{rel}  (L{line_no}: {snippet})")
                } else {
                    format!("{star_prefix}{rel}")
                }
            } else {
                format!("{star_prefix}{}{badge_suffix}", entry.name)
            };
            text(display)
                .size(font_px)
                .style(move |t: &Theme| {
                    let pal = UiPalette::from_theme(t);
                    text::Style {
                        color: Some(if is_cut {
                            pal.text_muted
                        } else if is_dimmed {
                            with_alpha(pal.text_primary, 0.58)
                        } else {
                            pal.text_primary
                        }),
                    }
                })
                .into()
        }
    };

    let meta_text_style = |t: &Theme| text::Style {
        color: Some(UiPalette::from_theme(t).text_secondary),
    };

    let size_text: Element<'a, Message> = match meta {
        Some(m) => text(&m.size)
            .size(12)
            .style(meta_text_style)
            .width(Length::FillPortion(2))
            .into(),
        None => text(entry.formatted_size())
            .size(12)
            .style(meta_text_style)
            .width(Length::FillPortion(2))
            .into(),
    };

    let mut row_content = row![
        row![icon_el, name_widget]
            .spacing(10)
            .width(Length::FillPortion(6))
            .align_y(Vertical::Center),
        size_text,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if app.config.show_type_column {
        let type_text: Element<'a, Message> = match meta {
            Some(m) => text(&m.type_label)
                .size(12)
                .style(meta_text_style)
                .width(Length::FillPortion(3))
                .into(),
            None => {
                let label = if entry.is_directory() {
                    "Folder".to_string()
                } else {
                    app.assets.guess_mime(entry)
                };
                text(label)
                    .size(12)
                    .style(meta_text_style)
                    .width(Length::FillPortion(3))
                    .into()
            }
        };
        row_content = row_content.push(type_text);
    }

    let mod_text: Element<'a, Message> = match meta {
        Some(m) => text(&m.modified)
            .size(12)
            .style(meta_text_style)
            .width(Length::FillPortion(3))
            .into(),
        None => text(entry.formatted_modified())
            .size(12)
            .style(meta_text_style)
            .width(Length::FillPortion(3))
            .into(),
    };
    row_content = row_content.push(mod_text);

    if app.config.show_created_column {
        row_content = row_content.push(
            text(entry.formatted_created())
                .size(12)
                .style(meta_text_style)
                .width(Length::FillPortion(3)),
        );
    }

    if app.config.show_permissions_column {
        let perms_text: Element<'a, Message> = match meta {
            Some(m) => text(&m.permissions)
                .size(11.5)
                .style(meta_text_style)
                .width(Length::FillPortion(2))
                .into(),
            None => text(entry.formatted_permissions())
                .size(11.5)
                .style(meta_text_style)
                .width(Length::FillPortion(2))
                .into(),
        };
        row_content = row_content.push(perms_text);
    }

    if app.config.show_owner_column {
        row_content = row_content.push(
            text(entry.formatted_owner())
                .size(11.5)
                .style(meta_text_style)
                .width(Length::FillPortion(1)),
        );
    }

    // Reserve space matching the column-picker icon so columns line up cleanly
    row_content = row_content.push(space().width(Length::Fixed(24.0)));

    if rename_val.is_some() {
        return container(row_content)
            .width(Length::Fill)
            .height(Length::Fixed(row_h))
            .padding([3, 12])
            .style(ui_theme::breadcrumb_bar)
            .into();
    }

    let mut item = DraggableEntry::new(row_content, move |t, s| {
        ui_theme::file_row_btn(t, s, is_selected, is_cursor, alt_row)
    })
    .width(Length::Fill)
    .height(Length::Fixed(row_h))
    .padding([4, 12])
    .on_left_press(Message::EntryClicked(pane_idx, entry.path.clone()))
    .on_middle_press(Message::EntryMiddleClicked(pane_idx, entry.path.clone()))
    .on_right_press(Message::EntryRightClicked(pane_idx, entry.path.clone()));

    if entry.is_directory() {
        item = item.on_left_release(Message::DragDropOnDir(entry.path.clone()));
    }

    let mut el: Element<'a, Message> = item.into();
    if entry.is_directory() {
        if matches!(tab.location, Location::Local(_)) && entry.access != AccessLevel::NoAccess {
            el = hover_prefetch(el, entry.path.clone(), Arc::clone(&app.prefetcher));
        }
        el = drop_zone(
            el,
            DropDestination::Dir(entry.path.clone()),
            3,
            app.is_drop_dir_highlighted(&entry.path),
            7.0,
        );
    }

    el
}

fn view_compact_tile<'a>(
    app: &'a QuickFm,
    pane_idx: usize,
    tab: &'a Tab,
    entry_idx: usize,
) -> Element<'a, Message> {
    let entry = &tab.entries[entry_idx];
    let meta = tab.display_meta(entry_idx);
    let is_selected = tab.selection.is_selected(&entry.path);
    let is_dimmed = entry.is_hidden && app.config.dim_hidden_files;
    let zoom = app.config.zoom_scale();
    let tile_w = (216.0 * zoom).clamp(165.0, 340.0).round();
    let tile_h = (34.0 * zoom).clamp(26.0, 54.0).round();
    let icon_px = (19.0 * zoom).clamp(15.0, 32.0);
    let broken_sym = entry.is_symlink
        && entry.symlink_target.is_some()
        && !entry.is_dir_target
        && entry.kind == quickfm_core::EntryKind::Symlink
        && entry.size == 0
        && entry.mode.is_none();
    let icon_el: Element<'a, Message> = if let Some(handle) = app.assets.thumbnail_for(&entry.path)
    {
        with_entry_charms(
            image::Image::new(handle.clone())
                .width(Length::Fixed(icon_px))
                .height(Length::Fixed(icon_px))
                .opacity(if is_dimmed { 0.56_f32 } else { 1.0_f32 })
                .into(),
            entry.access,
            entry.is_symlink,
            broken_sym,
            icon_px,
        )
    } else {
        render_entry_icon_dimmed(
            &app.assets,
            entry,
            meta.map(|m| m.mime.as_str()),
            icon_px,
            is_dimmed,
        )
    };
    let label = truncate_label(&entry.name, (22.0 * zoom.sqrt()).round() as usize);
    let label_el = text(label)
        .size((12.5 * zoom.sqrt()).clamp(10.5, 16.0))
        .style(move |t: &Theme| {
            let pal = UiPalette::from_theme(t);
            text::Style {
                color: Some(if is_dimmed {
                    with_alpha(pal.text_primary, 0.58)
                } else {
                    pal.text_primary
                }),
            }
        });

    let mut item = DraggableEntry::new(
        row![icon_el, label_el]
            .spacing(8)
            .align_y(Alignment::Center),
        move |t, s| ui_theme::file_card_btn(t, s, is_selected),
    )
    .width(Length::Fixed(tile_w))
    .height(Length::Fixed(tile_h))
    .padding([5, 10])
    .on_left_press(Message::EntryClicked(pane_idx, entry.path.clone()))
    .on_middle_press(Message::EntryMiddleClicked(pane_idx, entry.path.clone()))
    .on_right_press(Message::EntryRightClicked(pane_idx, entry.path.clone()));

    if entry.is_directory() {
        item = item.on_left_release(Message::DragDropOnDir(entry.path.clone()));
    }

    let mut el: Element<'a, Message> = item.into();
    if entry.is_directory() {
        if matches!(tab.location, Location::Local(_)) && entry.access != AccessLevel::NoAccess {
            el = hover_prefetch(el, entry.path.clone(), Arc::clone(&app.prefetcher));
        }
        el = drop_zone(
            el,
            DropDestination::Dir(entry.path.clone()),
            3,
            app.is_drop_dir_highlighted(&entry.path),
            10.0,
        );
    }
    el
}

fn view_icon_card<'a>(
    app: &'a QuickFm,
    pane_idx: usize,
    tab: &'a Tab,
    entry_idx: usize,
    large_thumb: bool,
) -> Element<'a, Message> {
    let entry = &tab.entries[entry_idx];
    let meta = tab.display_meta(entry_idx);
    let is_selected = tab.selection.is_selected(&entry.path);
    let is_dimmed = entry.is_hidden && app.config.dim_hidden_files;
    let zoom = app.config.zoom_scale();
    let (w, h, preview_px, max_chars) = if large_thumb {
        (
            (162.0 * zoom).round(),
            (172.0 * zoom).round(),
            (116.0 * zoom).round(),
            (19.0 * zoom.sqrt()).round() as usize,
        )
    } else {
        (
            (116.0 * zoom).round(),
            (108.0 * zoom).round(),
            (48.0 * zoom).round(),
            (14.0 * zoom.sqrt()).round() as usize,
        )
    };
    let broken_sym = entry.is_symlink
        && entry.symlink_target.is_some()
        && !entry.is_dir_target
        && entry.kind == quickfm_core::EntryKind::Symlink
        && entry.size == 0
        && entry.mode.is_none();

    let graphic: Element<'a, Message> = if let Some(handle) = app.assets.thumbnail_for(&entry.path)
    {
        with_entry_charms(
            image::Image::new(handle.clone())
                .width(Length::Fixed(preview_px))
                .height(Length::Fixed(preview_px))
                .opacity(if is_dimmed { 0.56_f32 } else { 1.0_f32 })
                .into(),
            entry.access,
            entry.is_symlink,
            broken_sym,
            preview_px,
        )
    } else {
        render_entry_icon_dimmed(
            &app.assets,
            entry,
            meta.map(|m| m.mime.as_str()),
            if large_thumb {
                (64.0 * zoom).round()
            } else {
                (44.0 * zoom).round()
            },
            is_dimmed,
        )
    };

    let mut card = column![
        container(graphic)
            .center_x(Length::Fill)
            .center_y(Length::Fixed(preview_px)),
        text(truncate_label(&entry.name, max_chars))
            .size((12.0 * zoom.sqrt()).clamp(10.0, 15.5))
            .style(move |t: &Theme| {
                let pal = UiPalette::from_theme(t);
                text::Style {
                    color: Some(if is_dimmed {
                        with_alpha(pal.text_primary, 0.58)
                    } else {
                        pal.text_primary
                    }),
                }
            }),
    ]
    .spacing(5)
    .align_x(Alignment::Center);

    if large_thumb {
        let size_el: Element<'a, Message> = match meta {
            Some(m) => text(&m.size)
                .size(10.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                })
                .into(),
            None => text(entry.formatted_size())
                .size(10.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_muted),
                })
                .into(),
        };
        card = card.push(size_el);
    }

    let mut item =
        DraggableEntry::new(card, move |t, s| ui_theme::file_card_btn(t, s, is_selected))
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .padding([8, 8])
            .on_left_press(Message::EntryClicked(pane_idx, entry.path.clone()))
            .on_middle_press(Message::EntryMiddleClicked(pane_idx, entry.path.clone()))
            .on_right_press(Message::EntryRightClicked(pane_idx, entry.path.clone()));

    if entry.is_directory() {
        item = item.on_left_release(Message::DragDropOnDir(entry.path.clone()));
    }

    let mut el: Element<'a, Message> = item.into();
    if entry.is_directory() {
        if matches!(tab.location, Location::Local(_)) && entry.access != AccessLevel::NoAccess {
            el = hover_prefetch(el, entry.path.clone(), Arc::clone(&app.prefetcher));
        }
        el = drop_zone(
            el,
            DropDestination::Dir(entry.path.clone()),
            3,
            app.is_drop_dir_highlighted(&entry.path),
            10.0,
        );
    }
    el
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn view_terminal_drawer(term: &crate::terminal::EmbeddedTerminal) -> Element<'_, Message> {
    let header = row![
        icon(UiIcon::Terminal, 14.0, IconTone::Accent),
        text("Embedded Terminal").size(12),
        space::horizontal(),
        button(icon(UiIcon::Close, 13.0, IconTone::Muted))
            .padding([3, 6])
            .style(|t, s| ui_theme::icon_btn(t, s, false))
            .on_press(Message::ToggleTerminalDrawer),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let out_view = scrollable(
        text(&term.output_buf)
            .size(11.5)
            .font(iced::Font::MONOSPACE),
    )
    .direction(scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(5)
            .scroller_width(4)
            .margin(1),
    ))
    .style(ui_theme::slim_scrollable)
    .height(Length::Fixed(130.0))
    .width(Length::Fill);

    let input_row = row![
        text("$").size(12).font(iced::Font::MONOSPACE),
        text_input("Type command and press Enter...", &term.input_line)
            .on_input(Message::TerminalInputChanged)
            .on_submit(Message::TerminalSubmit)
            .style(ui_theme::pill_input)
            .padding([5, 10])
            .size(12)
            .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    container(
        column![
            header,
            rule::horizontal(1).style(ui_theme::hairline_rule),
            out_view,
            input_row
        ]
        .spacing(6),
    )
    .padding([8, 12])
    .width(Length::Fill)
    .style(ui_theme::header_bar)
    .into()
}

fn view_jobs_drawer(app: &QuickFm) -> Element<'_, Message> {
    let mut list = column![
        row![
            text("Background Transfers").size(12.5),
            space::horizontal(),
            button(icon(UiIcon::Close, 13.0, IconTone::Muted))
                .padding([3, 6])
                .style(|t, s| ui_theme::icon_btn(t, s, false))
                .on_press(Message::ToggleJobsDrawer),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    for job in app.jobs.iter().rev().take(4) {
        list = list.push(view_job_row(job));
    }

    container(list)
        .padding([10, 14])
        .width(Length::Fill)
        .style(ui_theme::header_bar)
        .into()
}

fn view_job_row(job: &TrackedJob) -> Element<'_, Message> {
    let pct = (job.progress.fraction() * 100.0).round() as u32;
    let status_detail = match &job.state {
        TrackedJobState::Running => {
            let speed = if job.progress.speed_bytes_per_sec > 0 {
                format!(
                    " • {}/s",
                    format_size(job.progress.speed_bytes_per_sec, BINARY)
                )
            } else {
                String::new()
            };
            let eta = job
                .progress
                .eta_seconds
                .map(|s| format!(" • ETA {s}s"))
                .unwrap_or_default();
            format!(
                "{pct}% ({}/{}) {}{speed}{eta}",
                job.progress.items_done,
                job.progress.items_total.max(1),
                job.progress.current_item
            )
        }
        TrackedJobState::Paused => format!("Paused ({pct}%)"),
        TrackedJobState::WaitingConflict => "Waiting for conflict resolution...".to_string(),
        TrackedJobState::Completed(s) => format!("Done: {s}"),
        TrackedJobState::Failed(e) => format!("Failed: {e}"),
        TrackedJobState::Cancelled => "Cancelled".to_string(),
    };

    let mut actions = row![].spacing(6).align_y(Alignment::Center);
    match &job.state {
        TrackedJobState::Running | TrackedJobState::Paused => {
            let pause_label = if matches!(job.state, TrackedJobState::Paused) {
                "Resume"
            } else {
                "Pause"
            };
            actions = actions
                .push(
                    button(text(pause_label).size(11))
                        .padding([4, 10])
                        .style(ui_theme::secondary_cta_btn)
                        .on_press(Message::TogglePauseJob(job.id)),
                )
                .push(
                    button(text("Cancel").size(11))
                        .padding([4, 10])
                        .style(ui_theme::danger_cta_btn)
                        .on_press(Message::CancelJob(job.id)),
                );
        }
        TrackedJobState::WaitingConflict => {
            actions = actions.push(
                button(text("Cancel").size(11))
                    .padding([4, 10])
                    .style(ui_theme::danger_cta_btn)
                    .on_press(Message::CancelJob(job.id)),
            );
        }
        TrackedJobState::Completed(_) | TrackedJobState::Failed(_) | TrackedJobState::Cancelled => {
            actions = actions.push(
                button(text("Dismiss").size(11))
                    .padding([4, 10])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::DismissJob(job.id)),
            );
        }
    }

    column![
        row![
            text(&job.title).size(12.5),
            space::horizontal(),
            text(status_detail)
                .size(11.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_secondary),
                }),
            actions,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        progress_bar(0.0..=1.0, job.progress.fraction())
            .girth(5)
            .style(ui_theme::drive_progress),
    ]
    .spacing(4)
    .into()
}

fn view_status_bar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let visible_count = tab.visible_indices.len();
    let sel_count = tab.selection.len();
    let count_text = if sel_count > 0 {
        let sel_bytes: u64 = tab
            .entries
            .iter()
            .filter(|e| tab.selection.is_selected(&e.path) && !e.is_directory())
            .map(|e| e.size)
            .sum();
        format!(
            "{visible_count} items  •  {sel_count} selected ({})",
            format_size(sel_bytes, BINARY)
        )
    } else if tab.hidden_count > 0 && !app.show_hidden {
        format!("{visible_count} items  ({} hidden)", tab.hidden_count)
    } else {
        format!("{visible_count} items")
    };

    let mut bar = row![text(count_text).size(11.5).style(|t: &Theme| text::Style {
        color: Some(UiPalette::from_theme(t).text_secondary),
    })]
    .spacing(10)
    .align_y(Alignment::Center);

    if sel_count == 1
        && let Some(sel_entry) = tab
            .entries
            .iter()
            .find(|e| tab.selection.is_selected(&e.path))
        && let Some(sym_target) = &sel_entry.symlink_target
    {
        bar = bar.push(
            text(format!("→ {}", sym_target.display()))
                .size(11.5)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).accent),
                }),
        );
    }

    bar = bar.push(space::horizontal());

    if app.config.zoom_level != 0 {
        bar = bar.push(
            button(
                text(format!(
                    "{}%",
                    quickfm_core::zoom_percent(app.config.zoom_level)
                ))
                .size(10.5),
            )
            .padding([1, 7])
            .style(|t, s| ui_theme::icon_btn(t, s, true))
            .on_press(Message::ZoomReset),
        );
    }

    if let Some(notice) = &app.status_notice {
        bar = bar.push(text(notice).size(11.5).style(|t: &Theme| text::Style {
            color: Some(UiPalette::from_theme(t).text_primary),
        }));
    } else {
        bar = bar.push(
            text(format!(
                "{}  •  Ctrl+Shift+P Palette  •  Space Quick Look",
                app.view_mode.label()
            ))
            .size(11.5)
            .style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_muted),
            }),
        );
    }

    if app.config.keymap == KeymapMode::Vim {
        let vim_label = if app.vim.visual_mode {
            "VIM VISUAL".to_string()
        } else if let Some(p) = app.vim.pending() {
            format!("VIM {p}")
        } else {
            "VIM".to_string()
        };
        bar = bar.push(
            container(text(vim_label).size(10))
                .padding([2, 8])
                .style(ui_theme::badge_pill),
        );
    }

    if app.show_hidden {
        bar = bar.push(
            container(text("Hidden").size(10))
                .padding([2, 8])
                .style(ui_theme::neutral_pill),
        );
    }

    if !app.jobs.is_empty() {
        let active = app.active_job_count();
        let label = if active > 0 {
            format!("Jobs ({active})")
        } else {
            format!("Jobs ({})", app.jobs.len())
        };
        bar = bar.push(
            button(text(label).size(11))
                .padding([3, 10])
                .style(if active > 0 {
                    ui_theme::primary_cta_btn
                } else {
                    ui_theme::secondary_cta_btn
                })
                .on_press(Message::ToggleJobsDrawer),
        );
    }

    container(bar)
        .padding([6, 14])
        .width(Length::Fill)
        .style(ui_theme::status_bar_surface)
        .into()
}

fn view_chooser_bar<'a>(
    app: &'a QuickFm,
    tab: &'a Tab,
    chooser: &'a ChooserSession,
) -> Element<'a, Message> {
    let mut bar_col = column![].spacing(8);

    if let Some(existing) = &chooser.confirm_overwrite {
        let name = existing
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| existing.display().to_string());
        let warn = container(
            row![
                text(format!("'{name}' already exists. Replace it?"))
                    .size(12.5)
                    .style(|t: &Theme| text::Style {
                        color: Some(UiPalette::from_theme(t).danger),
                    }),
                space::horizontal(),
                button(text("Keep Editing").size(12))
                    .padding([5, 12])
                    .style(ui_theme::secondary_cta_btn)
                    .on_press(Message::ChooserDismissOverwrite),
                button(text("Replace").size(12))
                    .padding([5, 14])
                    .style(ui_theme::danger_cta_btn)
                    .on_press(Message::ChooserConfirmOverwrite),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([8, 12])
        .width(Length::Fill)
        .style(ui_theme::breadcrumb_bar);
        bar_col = bar_col.push(warn);
    }

    let mut action_row = row![].spacing(10).align_y(Alignment::Center);

    if chooser.request.mode == ChooserMode::SaveFile {
        action_row = action_row
            .push(text("Name:").size(12.5).style(|t: &Theme| text::Style {
                color: Some(UiPalette::from_theme(t).text_secondary),
            }))
            .push(
                text_input("Filename...", &chooser.filename_input)
                    .id(Id::new(CHOOSER_FILENAME_INPUT_ID))
                    .on_input(Message::ChooserFilenameChanged)
                    .on_submit(Message::ChooserAccept)
                    .style(ui_theme::pill_input)
                    .padding([7, 12])
                    .size(13)
                    .width(Length::Fill),
            );
    } else {
        let summary = if let Some(notice) = &app.status_notice {
            notice.clone()
        } else if chooser.request.directory {
            format!("Folder: {}", tab.current_dir().display())
        } else {
            let sel = tab.selection.len();
            if sel > 0 {
                format!("{sel} item(s) selected")
            } else {
                format!("{} items", tab.visible_indices.len())
            }
        };
        action_row = action_row.push(
            text(summary)
                .size(12)
                .style(|t: &Theme| text::Style {
                    color: Some(UiPalette::from_theme(t).text_secondary),
                })
                .width(Length::Fill),
        );
    }

    if !chooser.request.filters.is_empty() {
        let filter_label = match chooser
            .active_filter
            .and_then(|i| chooser.request.filters.get(i))
        {
            Some(f) => format!("Filter: {}", f.name),
            None => "Filter: All Files".to_string(),
        };
        action_row = action_row.push(
            button(text(filter_label).size(12))
                .padding([7, 12])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::ChooserCycleFilter),
        );
    }

    action_row = action_row
        .push(
            button(text("Cancel").size(12.5))
                .padding([7, 16])
                .style(ui_theme::secondary_cta_btn)
                .on_press(Message::ChooserCancel),
        )
        .push(
            button(text(chooser.request.default_accept_label()).size(12.5))
                .padding([7, 18])
                .style(ui_theme::primary_cta_btn)
                .on_press(Message::ChooserAccept),
        );

    bar_col = bar_col.push(action_row);

    container(bar_col)
        .padding([10, 14])
        .width(Length::Fill)
        .style(ui_theme::header_bar)
        .into()
}
