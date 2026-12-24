use crate::app::{Message, QuickFm, Tab};
use iced::alignment::Vertical;
use iced::widget::{button, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};
use quickfm_core::{FileEntry, Place, PlaceKind, SortColumn, SortOrder};

impl QuickFm {
    pub fn view(&self) -> Element<'_, Message> {
        let tab = self.active_tab();

        let toolbar = view_toolbar(self, tab);
        let tabs_bar = view_tabs(self);
        let sidebar = view_sidebar(self, tab);
        let main_pane = view_file_pane(self, tab);
        let status_bar = view_status_bar(self, tab);

        let body = row![sidebar, rule::vertical(1), main_pane]
            .height(Length::Fill)
            .width(Length::Fill);

        column![
            toolbar,
            rule::horizontal(1),
            tabs_bar,
            rule::horizontal(1),
            body,
            rule::horizontal(1),
            status_bar,
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

fn view_toolbar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let back_btn = button(text("<").size(14))
        .padding([6, 10])
        .style(button::secondary)
        .on_press_maybe(tab.history.can_go_back().then_some(Message::GoBack));

    let forward_btn = button(text(">").size(14))
        .padding([6, 10])
        .style(button::secondary)
        .on_press_maybe(tab.history.can_go_forward().then_some(Message::GoForward));

    let up_btn = button(text("^").size(14))
        .padding([6, 10])
        .style(button::secondary)
        .on_press_maybe(
            tab.current_dir()
                .parent()
                .is_some()
                .then_some(Message::GoUp),
        );

    let home_btn = button(text("Home").size(13))
        .padding([6, 10])
        .style(button::secondary)
        .on_press(Message::GoHome);

    let refresh_btn = button(text("Reload").size(13))
        .padding([6, 10])
        .style(button::secondary)
        .on_press(Message::Refresh);

    let location_bar = text_input("Path...", &tab.location_input)
        .on_input(Message::LocationInputChanged)
        .on_submit(Message::LocationSubmitted)
        .padding([6, 10])
        .size(13)
        .width(Length::FillPortion(3));

    let filter_box = text_input("Filter...", &tab.filter)
        .on_input(Message::FilterChanged)
        .padding([6, 10])
        .size(13)
        .width(Length::FillPortion(1));

    let hidden_label = if app.show_hidden {
        "Hidden: On"
    } else {
        "Hidden: Off"
    };
    let hidden_btn = button(text(hidden_label).size(12))
        .padding([6, 10])
        .style(if app.show_hidden {
            button::primary
        } else {
            button::secondary
        })
        .on_press(Message::ToggleHidden);

    let theme_btn = button(text(if app.dark_mode { "Light" } else { "Dark" }).size(12))
        .padding([6, 10])
        .style(button::secondary)
        .on_press(Message::ToggleTheme);

    container(
        row![
            back_btn,
            forward_btn,
            up_btn,
            home_btn,
            refresh_btn,
            location_bar,
            filter_box,
            hidden_btn,
            theme_btn,
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([8, 10])
    .width(Length::Fill)
    .into()
}

fn view_tabs(app: &QuickFm) -> Element<'_, Message> {
    let mut tab_row = row![].spacing(4).align_y(Alignment::Center);

    for (idx, tab) in app.tabs.iter().enumerate() {
        let is_active = idx == app.active_tab;

        let select_btn = button(text(tab.title()).size(12))
            .padding([4, 10])
            .style(if is_active {
                button::primary
            } else {
                button::subtle
            })
            .on_press(Message::SelectTab(idx));

        if app.tabs.len() > 1 {
            let close_btn = button(text("x").size(11))
                .padding([4, 6])
                .style(button::text)
                .on_press(Message::CloseTab(idx));

            tab_row = tab_row.push(
                row![select_btn, close_btn]
                    .spacing(2)
                    .align_y(Alignment::Center),
            );
        } else {
            tab_row = tab_row.push(select_btn);
        }
    }

    let add_tab_btn = button(text("+").size(13))
        .padding([4, 9])
        .style(button::secondary)
        .on_press(Message::NewTab);

    tab_row = tab_row.push(add_tab_btn);

    container(tab_row)
        .padding([5, 10])
        .width(Length::Fill)
        .into()
}

fn view_sidebar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let current = tab.current_dir();
    let mut items = column![text("PLACES").size(11)].spacing(4);

    for place in &app.places {
        items = items.push(view_place_button(place, current == place.path));
    }

    if !app.volumes.is_empty() {
        items = items
            .push(space().height(12))
            .push(text("DEVICES").size(11));

        for volume in &app.volumes {
            items = items.push(view_place_button(volume, current == volume.path));
        }
    }

    container(scrollable(items.padding([10, 8])))
        .width(Length::Fixed(210.0))
        .height(Length::Fill)
        .into()
}

fn view_place_button(place: &Place, active: bool) -> Element<'_, Message> {
    let badge = match place.kind {
        PlaceKind::Home => "~",
        PlaceKind::Root => "/",
        PlaceKind::Volume => "[]",
        _ => ">",
    };

    button(
        row![
            text(badge).size(12).width(Length::Fixed(18.0)),
            text(&place.name).size(13),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(if active {
        button::primary
    } else {
        button::subtle
    })
    .on_press(Message::NavigateTo(place.path.clone()))
    .into()
}

fn view_file_pane<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let header = view_column_headers(app);

    let content: Element<'a, Message> = if tab.loading {
        container(text("Loading directory...").size(14))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(err) = &tab.error {
        container(text(err).size(14))
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        let visible = tab.visible_entries();
        if visible.is_empty() {
            let empty_msg = if tab.filter.trim().is_empty() {
                "This folder is empty."
            } else {
                "No items match the current filter."
            };
            container(text(empty_msg).size(14))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into()
        } else {
            let mut list = column![].spacing(1).padding([4, 8]);
            for entry in visible {
                let is_selected = tab.selected.as_ref().is_some_and(|sel| sel == &entry.path);
                list = list.push(view_entry_row(entry, is_selected));
            }
            scrollable(list)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    };

    column![header, rule::horizontal(1), content]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_column_headers(app: &QuickFm) -> Element<'_, Message> {
    let sort_label = |label: &str, col: SortColumn| -> String {
        if app.sort.column == col {
            let arrow = match app.sort.order {
                SortOrder::Ascending => "^",
                SortOrder::Descending => "v",
            };
            format!("{label} {arrow}")
        } else {
            label.to_string()
        }
    };

    let name_hdr = button(text(sort_label("Name", SortColumn::Name)).size(12))
        .padding([6, 8])
        .width(Length::FillPortion(6))
        .style(button::text)
        .on_press(Message::SortBy(SortColumn::Name));

    let size_hdr = button(text(sort_label("Size", SortColumn::Size)).size(12))
        .padding([6, 8])
        .width(Length::FillPortion(2))
        .style(button::text)
        .on_press(Message::SortBy(SortColumn::Size));

    let mod_hdr = button(text(sort_label("Modified", SortColumn::Modified)).size(12))
        .padding([6, 8])
        .width(Length::FillPortion(3))
        .style(button::text)
        .on_press(Message::SortBy(SortColumn::Modified));

    container(
        row![name_hdr, size_hdr, mod_hdr]
            .spacing(6)
            .align_y(Alignment::Center),
    )
    .padding([2, 8])
    .width(Length::Fill)
    .into()
}

fn view_entry_row(entry: &FileEntry, is_selected: bool) -> Element<'_, Message> {
    let kind_tag = if entry.is_directory() {
        if entry.is_symlink { "[dir@]" } else { "[dir]" }
    } else if entry.is_symlink {
        "[lnk]"
    } else {
        "     "
    };

    let row_content = row![
        row![
            text(kind_tag).size(12).width(Length::Fixed(46.0)),
            text(&entry.name).size(13),
        ]
        .spacing(6)
        .width(Length::FillPortion(6))
        .align_y(Vertical::Center),
        text(entry.formatted_size())
            .size(12)
            .width(Length::FillPortion(2)),
        text(entry.formatted_modified())
            .size(12)
            .width(Length::FillPortion(3)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    button(row_content)
        .width(Length::Fill)
        .padding([5, 8])
        .style(if is_selected {
            button::primary
        } else {
            button::subtle
        })
        .on_press(Message::EntryClicked(entry.path.clone()))
        .into()
}

fn view_status_bar<'a>(app: &'a QuickFm, tab: &'a Tab) -> Element<'a, Message> {
    let visible_count = tab.visible_entries().len();
    let count_text = if tab.hidden_count > 0 && !app.show_hidden {
        format!("{visible_count} items ({} hidden)", tab.hidden_count)
    } else {
        format!("{visible_count} items")
    };

    let right_text = if let Some(notice) = &app.status_notice {
        notice.clone()
    } else if let Some(sel_path) = &tab.selected {
        if let Some(entry) = tab.entries.iter().find(|e| &e.path == sel_path) {
            format!("Selected: {} ({})", entry.name, entry.formatted_size())
        } else {
            String::new()
        }
    } else {
        "Double-click or press Enter to open".to_string()
    };

    container(
        row![
            text(count_text).size(12),
            space::horizontal(),
            text(right_text).size(12),
        ]
        .align_y(Alignment::Center),
    )
    .padding([6, 12])
    .width(Length::Fill)
    .into()
}
