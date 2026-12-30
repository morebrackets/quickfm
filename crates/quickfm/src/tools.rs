use crate::app::Message;
use crate::modals::MODAL_INPUT_ID;
use humansize::{BINARY, format_size};
use iced::widget::{
    Id, button, checkbox, column, container, mouse_area, opaque, row, rule, scrollable, space,
    text, text_input,
};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Shadow, Theme, Vector};
use quickfm_core::{
    BulkRenameSpec, CaseStyle, FileChecksums, RecursiveStats, RenameIssue, format_unix_mode,
    preview_bulk_rename,
};
use quickfm_linux::DesktopApp;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertiesTab {
    General,
    Permissions,
    OpenWith,
    Checksums,
}

#[derive(Debug, Clone)]
pub struct PropertiesModalState {
    pub targets: Vec<PathBuf>,
    pub active_tab: PropertiesTab,
    pub mime_type: String,
    pub symlink_target: Option<PathBuf>,
    pub created: Option<std::time::SystemTime>,
    pub is_dir: bool,
    pub stats: Option<RecursiveStats>,
    pub stats_loading: bool,
    pub stats_cancel: Arc<AtomicBool>,
    pub mode: u32,
    pub octal_input: String,
    pub recursive_chmod: bool,
    pub default_app_id: Option<String>,
    pub checksums: Option<FileChecksums>,
    pub checksums_loading: bool,
    pub verify_hash_input: String,
}

#[derive(Debug, Clone)]
pub struct BulkRenameModalState {
    pub targets: Vec<PathBuf>,
    pub spec: BulkRenameSpec,
}

pub fn view_bulk_rename_modal(state: &BulkRenameModalState) -> Element<'_, Message> {
    let preview_res = preview_bulk_rename(&state.targets, &state.spec);

    let case_buttons = row![
        case_btn(CaseStyle::None, state.spec.case_style),
        case_btn(CaseStyle::Lower, state.spec.case_style),
        case_btn(CaseStyle::Upper, state.spec.case_style),
        case_btn(CaseStyle::Title, state.spec.case_style),
        case_btn(CaseStyle::Snake, state.spec.case_style),
        case_btn(CaseStyle::Kebab, state.spec.case_style),
    ]
    .spacing(4);

    let controls = column![
        row![
            text("Find:").size(12).width(Length::Fixed(72.0)),
            text_input("Plain text or regex...", &state.spec.find)
                .id(Id::new(MODAL_INPUT_ID))
                .on_input(|v| Message::BulkRenameField("find", v))
                .padding([5, 8])
                .size(12),
            text("Replace:").size(12).width(Length::Fixed(64.0)),
            text_input("Replacement ($1, $2)...", &state.spec.replace)
                .on_input(|v| Message::BulkRenameField("replace", v))
                .padding([5, 8])
                .size(12),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            checkbox(state.spec.use_regex)
                .label("Regex")
                .on_toggle(|b| Message::BulkRenameToggle("regex", b))
                .size(15),
            checkbox(state.spec.case_sensitive)
                .label("Case-sensitive")
                .on_toggle(|b| Message::BulkRenameToggle("case", b))
                .size(15),
            checkbox(state.spec.use_template)
                .label("Template / Counter")
                .on_toggle(|b| Message::BulkRenameToggle("template", b))
                .size(15),
        ]
        .spacing(14),
        row![
            text("Prefix:").size(12).width(Length::Fixed(72.0)),
            text_input("Prefix...", &state.spec.prefix)
                .on_input(|v| Message::BulkRenameField("prefix", v))
                .padding([5, 8])
                .size(12),
            text("Suffix:").size(12).width(Length::Fixed(64.0)),
            text_input("Before extension...", &state.spec.suffix_before_ext)
                .on_input(|v| Message::BulkRenameField("suffix", v))
                .padding([5, 8])
                .size(12),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            text("Case:").size(12).width(Length::Fixed(72.0)),
            case_buttons,
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        row![
            text("Template:").size(12).width(Length::Fixed(72.0)),
            text_input("{name}_{n}_{date}{ext}", &state.spec.template)
                .on_input(|v| Message::BulkRenameField("template", v))
                .padding([5, 8])
                .size(12)
                .width(Length::FillPortion(3)),
            text("Start:").size(11),
            text_input("1", &state.spec.counter_start.to_string())
                .on_input(|v| Message::BulkRenameField("start", v))
                .padding([5, 6])
                .size(12)
                .width(Length::Fixed(52.0)),
            text("Pad:").size(11),
            text_input("3", &state.spec.counter_pad.to_string())
                .on_input(|v| Message::BulkRenameField("pad", v))
                .padding([5, 6])
                .size(12)
                .width(Length::Fixed(42.0)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    let (preview_elem, can_apply, summary_line): (Element<'_, Message>, bool, String) =
        match preview_res {
            Err(err) => (
                container(text(err).size(12).color(Color::from_rgb8(235, 95, 95)))
                    .padding(10)
                    .into(),
                false,
                "Fix regex error to apply".to_string(),
            ),
            Ok(items) => {
                let mut conflicts = 0usize;
                let mut changed = 0usize;
                let mut rows = column![].spacing(3);
                for item in &items {
                    if item.issue.is_some() {
                        conflicts += 1;
                    }
                    if item.changed {
                        changed += 1;
                    }
                    let issue_label = match &item.issue {
                        Some(RenameIssue::DuplicateTarget) => " [COLLISION]",
                        Some(RenameIssue::TargetExistsOnDisk) => " [EXISTS]",
                        Some(RenameIssue::InvalidName(_)) => " [INVALID]",
                        None => "",
                    };
                    let after_color = if item.issue.is_some() {
                        Color::from_rgb8(240, 90, 90)
                    } else if item.changed {
                        Color::from_rgb8(110, 215, 130)
                    } else {
                        Color::from_rgb8(150, 150, 155)
                    };
                    rows = rows.push(
                        row![
                            text(item.old_name.clone())
                                .font(Font::MONOSPACE)
                                .size(11)
                                .width(Length::FillPortion(1)),
                            text("->").size(11),
                            text(format!("{}{issue_label}", item.new_name))
                                .font(Font::MONOSPACE)
                                .size(11)
                                .color(after_color)
                                .width(Length::FillPortion(1)),
                        ]
                        .spacing(8),
                    );
                }
                let ok = conflicts == 0 && changed > 0;
                let summary = format!(
                    "{} item(s) • {changed} changed • {conflicts} conflict(s)",
                    items.len()
                );
                (
                    scrollable(rows).height(Length::Fixed(240.0)).into(),
                    ok,
                    summary,
                )
            }
        };

    let content = column![
        text(format!(
            "Bulk Rename Studio ({} items)",
            state.targets.len()
        ))
        .size(16),
        rule::horizontal(1),
        controls,
        rule::horizontal(1),
        row![
            text("Before").size(11).width(Length::FillPortion(1)),
            text("After").size(11).width(Length::FillPortion(1)),
        ]
        .spacing(22),
        preview_elem,
        rule::horizontal(1),
        row![
            text(summary_line).size(12),
            space::horizontal(),
            button(text("Cancel").size(13))
                .padding([6, 14])
                .style(button::secondary)
                .on_press(Message::DismissModal),
            button(text("Apply Rename").size(13))
                .padding([6, 14])
                .style(button::primary)
                .on_press_maybe(can_apply.then_some(Message::ExecuteBulkRename)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    modal_backdrop(modal_card(content.into(), 760.0))
}

fn case_btn<'a>(style: CaseStyle, active: CaseStyle) -> Element<'a, Message> {
    button(text(style.label()).size(11))
        .padding([4, 7])
        .style(if active == style {
            button::primary
        } else {
            button::secondary
        })
        .on_press(Message::BulkRenameCase(style))
        .into()
}

pub fn view_properties_modal<'a>(
    state: &'a PropertiesModalState,
    matching_apps: &[&'a DesktopApp],
) -> Element<'a, Message> {
    let tabs = row![
        prop_tab("General", PropertiesTab::General, state.active_tab),
        prop_tab("Permissions", PropertiesTab::Permissions, state.active_tab),
        prop_tab("Open With", PropertiesTab::OpenWith, state.active_tab),
        prop_tab("Checksums", PropertiesTab::Checksums, state.active_tab),
    ]
    .spacing(4);

    let body: Element<'a, Message> = match state.active_tab {
        PropertiesTab::General => {
            let primary = state.targets.first();
            let title_name = if state.targets.len() == 1 {
                primary
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Item".into())
            } else {
                format!("{} selected items", state.targets.len())
            };
            let location = primary
                .and_then(|p| p.parent())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "/".into());

            let stats_line = if state.stats_loading {
                "Calculating size recursively...".to_string()
            } else if let Some(st) = &state.stats {
                format!(
                    "{} ({} bytes) • {} file(s), {} folder(s)",
                    format_size(st.total_bytes, BINARY),
                    st.total_bytes,
                    st.file_count,
                    st.dir_count
                )
            } else {
                "--".to_string()
            };

            let mut col = column![
                kv_row("Name:", &title_name),
                kv_row("Location:", &location),
                kv_row("MIME Type:", &state.mime_type),
                kv_row("Total Size:", &stats_line),
                kv_row(
                    "Permissions:",
                    &format!(
                        "{} (0{:03o})",
                        format_unix_mode(state.mode, state.is_dir, state.symlink_target.is_some()),
                        state.mode & 0o7777
                    )
                ),
            ]
            .spacing(8);

            if let Some(target) = &state.symlink_target {
                col = col.push(kv_row("Symlink Target:", &target.display().to_string()));
            }
            if state.targets.len() == 1
                && let Some(created) = state.created
            {
                let dt: chrono::DateTime<chrono::Local> = created.into();
                col = col.push(kv_row(
                    "Created:",
                    &dt.format("%Y-%m-%d %H:%M:%S").to_string(),
                ));
            }
            col.into()
        }
        PropertiesTab::Permissions => {
            let m = state.mode;
            let grid = column![
                perm_row("Owner:", m, 0o400, 0o200, 0o100),
                perm_row("Group:", m, 0o040, 0o020, 0o010),
                perm_row("Other:", m, 0o004, 0o002, 0o001),
                rule::horizontal(1),
                row![
                    text("Octal Mode:").size(12).width(Length::Fixed(100.0)),
                    text_input("0755", &state.octal_input)
                        .on_input(Message::PropertiesOctalChanged)
                        .padding([5, 8])
                        .size(13)
                        .width(Length::Fixed(100.0)),
                    text(format_unix_mode(m, state.is_dir, false))
                        .font(Font::MONOSPACE)
                        .size(13),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                checkbox(state.recursive_chmod)
                    .label("Apply recursively to contents inside folders")
                    .on_toggle(Message::PropertiesRecursiveToggled)
                    .size(15),
                row![
                    space::horizontal(),
                    button(text("Apply Permissions").size(12))
                        .padding([6, 14])
                        .style(button::primary)
                        .on_press(Message::PropertiesApplyPermissions),
                ],
            ]
            .spacing(10);
            grid.into()
        }
        PropertiesTab::OpenWith => {
            let current_default = state
                .default_app_id
                .as_deref()
                .unwrap_or("(system default)");
            let mut list = column![
                kv_row("MIME Type:", &state.mime_type),
                kv_row("Default App:", current_default),
                row![
                    space::horizontal(),
                    button(text("Browse All Applications...").size(11.5))
                        .padding([4, 10])
                        .style(button::secondary)
                        .on_press_maybe(
                            state.targets.first().cloned().map(Message::OpenWithDialog)
                        ),
                ],
                rule::horizontal(1),
            ]
            .spacing(6);

            if matching_apps.is_empty() {
                list = list
                    .push(text("No registered desktop applications for this MIME type.").size(12));
            } else {
                let mut app_rows = column![].spacing(4);
                for app in matching_apps.iter().take(20) {
                    let is_def = state.default_app_id.as_deref() == Some(app.id.as_str());
                    app_rows = app_rows.push(
                        row![
                            text(if is_def {
                                format!("* {}", app.name)
                            } else {
                                app.name.clone()
                            })
                            .size(12)
                            .width(Length::Fill),
                            button(text("Set Default").size(11))
                                .padding([3, 8])
                                .style(if is_def {
                                    button::primary
                                } else {
                                    button::secondary
                                })
                                .on_press(Message::PropertiesSetDefaultApp(app.id.clone())),
                            button(text("Launch").size(11))
                                .padding([3, 8])
                                .style(button::subtle)
                                .on_press(Message::OpenWithDesktopApp((*app).clone())),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                list = list.push(scrollable(app_rows).height(Length::Fixed(210.0)));
            }
            list.into()
        }
        PropertiesTab::Checksums => {
            if state.is_dir || state.targets.len() != 1 {
                column![text("Checksums are available when a single file is selected.").size(12)]
                    .into()
            } else if state.checksums_loading {
                column![text("Computing BLAKE3, SHA-256, and MD5...").size(12)].into()
            } else if let Some(sums) = &state.checksums {
                let verify_status = if state.verify_hash_input.trim().is_empty() {
                    text("Paste a hash or click 'Verify Clipboard' to compare.").size(11)
                } else if let Some(algo) = sums.matches_hash(&state.verify_hash_input) {
                    text(format!("MATCH ({algo})"))
                        .size(12)
                        .color(Color::from_rgb8(90, 220, 120))
                } else {
                    text("MISMATCH — hash does not match BLAKE3, SHA-256, or MD5")
                        .size(12)
                        .color(Color::from_rgb8(240, 95, 95))
                };

                column![
                    hash_row("BLAKE3", &sums.blake3),
                    hash_row("SHA-256", &sums.sha256),
                    hash_row("MD5", &sums.md5),
                    rule::horizontal(1),
                    row![
                        text_input("Paste expected hash to verify...", &state.verify_hash_input)
                            .on_input(Message::PropertiesVerifyHashChanged)
                            .padding([5, 8])
                            .size(12)
                            .width(Length::Fill),
                        button(text("Verify Clipboard").size(11))
                            .padding([5, 10])
                            .style(button::secondary)
                            .on_press(Message::PropertiesVerifyClipboard),
                    ]
                    .spacing(6),
                    verify_status,
                ]
                .spacing(8)
                .into()
            } else {
                column![
                    text("Compute cryptographic digests on demand:").size(12),
                    button(text("Compute BLAKE3 / SHA-256 / MD5").size(12))
                        .padding([6, 12])
                        .style(button::primary)
                        .on_press(Message::PropertiesComputeChecksums),
                ]
                .spacing(10)
                .into()
            }
        }
    };

    let content = column![
        text("Properties").size(16),
        tabs,
        rule::horizontal(1),
        container(body).height(Length::Fixed(290.0)),
        rule::horizontal(1),
        row![
            space::horizontal(),
            button(text("Close").size(13))
                .padding([6, 14])
                .style(button::secondary)
                .on_press(Message::DismissModal),
        ],
    ]
    .spacing(10);

    modal_backdrop(modal_card(content.into(), 600.0))
}

fn prop_tab<'a>(label: &str, tab: PropertiesTab, active: PropertiesTab) -> Element<'a, Message> {
    button(text(label.to_string()).size(12))
        .padding([5, 12])
        .style(if tab == active {
            button::primary
        } else {
            button::secondary
        })
        .on_press(Message::PropertiesSelectTab(tab))
        .into()
}

fn kv_row<'a>(k: &str, v: &str) -> Element<'a, Message> {
    row![
        text(k.to_string()).size(12).width(Length::Fixed(120.0)),
        text(v.to_string()).size(12),
    ]
    .spacing(8)
    .into()
}

fn perm_row<'a>(
    label: &str,
    mode: u32,
    r_bit: u32,
    w_bit: u32,
    x_bit: u32,
) -> Element<'a, Message> {
    row![
        text(label.to_string()).size(12).width(Length::Fixed(100.0)),
        checkbox((mode & r_bit) != 0)
            .label("Read")
            .on_toggle(move |_| Message::PropertiesToggleBit(r_bit))
            .size(15),
        checkbox((mode & w_bit) != 0)
            .label("Write")
            .on_toggle(move |_| Message::PropertiesToggleBit(w_bit))
            .size(15),
        checkbox((mode & x_bit) != 0)
            .label("Execute")
            .on_toggle(move |_| Message::PropertiesToggleBit(x_bit))
            .size(15),
    ]
    .spacing(14)
    .align_y(Alignment::Center)
    .into()
}

fn hash_row<'a>(label: &str, hex: &str) -> Element<'a, Message> {
    row![
        text(label.to_string()).size(11).width(Length::Fixed(64.0)),
        text(hex.to_string())
            .font(Font::MONOSPACE)
            .size(10)
            .width(Length::Fill),
        button(text("Copy").size(10))
            .padding([3, 7])
            .style(button::secondary)
            .on_press(Message::CopyText(hex.to_string())),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

fn modal_backdrop<'a>(dialog: Element<'a, Message>) -> Element<'a, Message> {
    opaque(
        mouse_area(
            container(dialog)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.55))),
                    ..Default::default()
                }),
        )
        .on_press(Message::DismissModal),
    )
}

fn modal_card<'a>(inner: Element<'a, Message>, width: f32) -> Element<'a, Message> {
    mouse_area(
        container(inner)
            .width(Length::Fixed(width))
            .padding(16)
            .style(|theme: &Theme| {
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
            }),
    )
    .on_press(Message::Noop)
    .into()
}
