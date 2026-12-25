use crate::app::Message;
use humansize::{BINARY, format_size};
use iced::widget::canvas::{self, Canvas, Geometry, Path as CanvasPath, Text as CanvasText};
use iced::widget::{
    button, column, container, mouse_area, opaque, progress_bar, row, rule, scrollable, space, text,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Point, Rectangle, Renderer, Shadow,
    Size, Theme, Vector,
};
use quickfm_search::{DiskNode, DuplicateGroup, KeepStrategy, layout_treemap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub struct DiskAnalyzerState {
    pub root_path: PathBuf,
    pub current_path: PathBuf,
    pub tree: Option<DiskNode>,
    pub loading: bool,
    pub error: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug, Clone)]
pub struct DuplicatesModalState {
    pub root_path: PathBuf,
    pub groups: Vec<DuplicateGroup>,
    pub loading: bool,
    pub error: Option<String>,
    pub strategy: KeepStrategy,
    pub cancel: Arc<AtomicBool>,
}

struct TreemapCanvas<'a> {
    node: &'a DiskNode,
}

impl<'a> canvas::Program<Message> for TreemapCanvas<'a> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let tiles = layout_treemap(self.node, bounds.width, bounds.height, 24);

        const PALETTE: &[(u8, u8, u8)] = &[
            (53, 132, 228),
            (38, 162, 105),
            (229, 165, 10),
            (192, 97, 203),
            (230, 97, 0),
            (46, 194, 126),
            (98, 160, 234),
            (224, 27, 36),
        ];

        for (idx, tile) in tiles.iter().enumerate() {
            let (r, g, b) = PALETTE[idx % PALETTE.len()];
            let rect = CanvasPath::rectangle(
                Point::new(tile.x + 1.0, tile.y + 1.0),
                Size::new((tile.w - 2.0).max(1.0), (tile.h - 2.0).max(1.0)),
            );
            frame.fill(&rect, Color::from_rgb8(r, g, b));

            if tile.w > 64.0 && tile.h > 26.0 {
                let label = format!("{} ({})", tile.name, format_size(tile.bytes, BINARY));
                frame.fill_text(CanvasText {
                    content: label,
                    position: Point::new(tile.x + 6.0, tile.y + 6.0),
                    color: Color::WHITE,
                    size: iced::Pixels(11.0),
                    ..CanvasText::default()
                });
            }
        }

        vec![frame.into_geometry()]
    }
}

pub fn view_disk_analyzer_modal(state: &DiskAnalyzerState) -> Element<'_, Message> {
    let header = row![
        text(format!(
            "Disk Usage Analyzer — {}",
            state.current_path.display()
        ))
        .size(15),
        space::horizontal(),
        button(text("Up").size(11))
            .padding([4, 10])
            .style(button::secondary)
            .on_press_maybe(
                (state.current_path != state.root_path)
                    .then(|| state
                        .current_path
                        .parent()
                        .map(|p| Message::DiskAnalyzerSelect(p.to_path_buf())))
                    .flatten()
            ),
        button(text("Close").size(11))
            .padding([4, 10])
            .style(button::secondary)
            .on_press(Message::DismissModal),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let body: Element<'_, Message> = if state.loading {
        container(text("Scanning directory tree asynchronously...").size(13))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(err) = &state.error {
        container(text(err).size(13)).padding(16).into()
    } else if let Some(tree) = &state.tree {
        let active = tree.find(&state.current_path).unwrap_or(tree);
        let total = active.bytes.max(1);

        let treemap = container(
            Canvas::new(TreemapCanvas { node: active })
                .width(Length::Fill)
                .height(Length::Fixed(160.0)),
        )
        .style(container::bordered_box);

        let mut rows = column![].spacing(4);
        for child in active.children.iter().take(120) {
            let frac = (child.bytes as f64 / total as f64).clamp(0.0, 1.0) as f32;
            let pct = frac * 100.0;
            let tag = if child.is_dir { "[D]" } else { "   " };

            let item_row = row![
                text(format!("{tag} {}", child.name))
                    .size(12)
                    .width(Length::FillPortion(4)),
                container(progress_bar(0.0..=1.0, frac).girth(8)).width(Length::FillPortion(3)),
                text(format!("{pct:>5.1}%"))
                    .size(11)
                    .width(Length::Fixed(52.0)),
                text(format_size(child.bytes, BINARY))
                    .size(12)
                    .width(Length::Fixed(86.0)),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if child.is_dir {
                rows = rows.push(
                    button(item_row)
                        .width(Length::Fill)
                        .padding([4, 8])
                        .style(button::subtle)
                        .on_press(Message::DiskAnalyzerSelect(child.path.clone())),
                );
            } else {
                rows = rows.push(container(item_row).padding([4, 8]).width(Length::Fill));
            }
        }

        column![
            text(format!(
                "Total: {} across {} file(s)",
                format_size(active.bytes, BINARY),
                active.file_count
            ))
            .size(12),
            treemap,
            rule::horizontal(1),
            scrollable(rows).height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill)
        .into()
    } else {
        container(text("No data").size(13)).into()
    };

    let card = modal_card(
        column![header, rule::horizontal(1), body]
            .spacing(10)
            .height(Length::Fixed(560.0))
            .into(),
        820.0,
    );
    modal_backdrop(card)
}

pub fn view_duplicates_modal(state: &DuplicatesModalState) -> Element<'_, Message> {
    let total_wasted: u64 = state.groups.iter().map(DuplicateGroup::wasted_bytes).sum();

    let strategy_row = row![
        text("Keep Policy:").size(12),
        strat_btn(KeepStrategy::KeepNewest, state.strategy),
        strat_btn(KeepStrategy::KeepOldest, state.strategy),
        strat_btn(KeepStrategy::KeepShortestPath, state.strategy),
        space::horizontal(),
        button(text("Trash Duplicates").size(12))
            .padding([5, 12])
            .style(button::danger)
            .on_press_maybe(
                (!state.groups.is_empty() && !state.loading)
                    .then_some(Message::DuplicatesTrashSelected)
            ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let body: Element<'_, Message> = if state.loading {
        container(text("Running 3-stage BLAKE3 duplicate scan...").size(13))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if let Some(err) = &state.error {
        container(text(err).size(13)).padding(16).into()
    } else if state.groups.is_empty() {
        container(text("No duplicate files found.").size(13))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else {
        let mut list = column![].spacing(8);
        for (idx, group) in state.groups.iter().take(80).enumerate() {
            let mut g_col = column![
                text(format!(
                    "Group #{} • {} copies x {} (wasting {}) • blake3:{}…",
                    idx + 1,
                    group.paths.len(),
                    format_size(group.file_size, BINARY),
                    format_size(group.wasted_bytes(), BINARY),
                    &group.blake3[..12.min(group.blake3.len())]
                ))
                .size(12)
            ]
            .spacing(2);
            for p in &group.paths {
                g_col = g_col.push(
                    button(text(format!("  {}", p.display())).size(11))
                        .padding([2, 6])
                        .style(button::text)
                        .on_press(Message::OpenContainingFolder(p.clone())),
                );
            }
            list = list.push(
                container(g_col)
                    .padding(8)
                    .width(Length::Fill)
                    .style(container::bordered_box),
            );
        }
        scrollable(list).height(Length::Fill).into()
    };

    let content = column![
        row![
            text(format!(
                "Duplicate Finder — {} ({} group(s), {} reclaimable)",
                state.root_path.display(),
                state.groups.len(),
                format_size(total_wasted, BINARY)
            ))
            .size(14),
            space::horizontal(),
            button(text("Close").size(11))
                .padding([4, 10])
                .style(button::secondary)
                .on_press(Message::DismissModal),
        ]
        .align_y(Alignment::Center),
        rule::horizontal(1),
        strategy_row,
        rule::horizontal(1),
        body,
    ]
    .spacing(10)
    .height(Length::Fixed(540.0));

    modal_backdrop(modal_card(content.into(), 820.0))
}

fn strat_btn<'a>(strat: KeepStrategy, active: KeepStrategy) -> Element<'a, Message> {
    button(text(strat.label()).size(11))
        .padding([4, 8])
        .style(if strat == active {
            button::primary
        } else {
            button::secondary
        })
        .on_press(Message::DuplicatesSetStrategy(strat))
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
