use crate::prefetch::DirPrefetcher;
use crate::ui_theme;
use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::widget::{Id, column, row, scrollable, space};
use iced::{Alignment, Element, Event, Length, Point, Rectangle, Size, Theme, Vector, mouse};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

/// Below these counts, rendering all rows directly without scroll-message re-windowing
/// lets Iced's native Scrollable scroll at full frame rate with zero `update()` / `view()` calls.
pub const VIRTUALIZE_LIST_THRESHOLD: usize = 350;
pub const VIRTUALIZE_GRID_THRESHOLD: usize = 180;

/// Tracks the visible window and scroll offset of a virtualized file viewport.
#[derive(Debug, Clone, Copy)]
pub struct VirtualViewport {
    pub scroll_y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for VirtualViewport {
    fn default() -> Self {
        Self {
            scroll_y: 0.0,
            width: 900.0,
            height: 600.0,
        }
    }
}

impl VirtualViewport {
    pub fn from_scrollable(vp: scrollable::Viewport) -> Self {
        let bounds = vp.bounds();
        Self {
            scroll_y: vp.absolute_offset().y.max(0.0),
            width: bounds.width.max(120.0),
            height: bounds.height.max(120.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSlice {
    pub cols: usize,
    pub first_row: usize,
    pub last_row: usize,
    pub total_rows: usize,
}

impl GridSlice {
    pub fn item_range(&self, total_items: usize) -> Range<usize> {
        let start = (self.first_row * self.cols).min(total_items);
        let end = (self.last_row * self.cols).min(total_items);
        start..end
    }
}

/// Computes the exact half-open index range `[first..last]` to instantiate for a virtual list.
pub fn visible_list_range(
    total_items: usize,
    row_pitch: f32,
    scroll_y: f32,
    viewport_height: f32,
    overscan: usize,
) -> Range<usize> {
    if total_items == 0 || row_pitch <= 0.0 {
        return 0..0;
    }
    if total_items <= VIRTUALIZE_LIST_THRESHOLD {
        return 0..total_items;
    }
    let first = ((scroll_y.max(0.0) / row_pitch).floor() as usize).saturating_sub(overscan);
    let visible = (viewport_height.max(row_pitch) / row_pitch).ceil() as usize;
    let last = (first + visible + overscan * 2 + 2).min(total_items);
    let clamped_first = first.min(last);
    clamped_first..last
}

/// Computes visible row window and column count for a virtualized grid (Icon / Compact / Thumbnail).
#[allow(clippy::too_many_arguments)]
pub fn visible_grid_slice(
    total_items: usize,
    cell_width: f32,
    cell_height: f32,
    spacing: f32,
    scroll_y: f32,
    viewport_width: f32,
    viewport_height: f32,
    overscan_rows: usize,
) -> GridSlice {
    let usable_width = (viewport_width - 24.0).max(cell_width);
    let cols = ((usable_width + spacing) / (cell_width + spacing))
        .floor()
        .max(1.0) as usize;
    if total_items == 0 {
        return GridSlice {
            cols,
            first_row: 0,
            last_row: 0,
            total_rows: 0,
        };
    }

    let total_rows = total_items.div_ceil(cols);
    if total_items <= VIRTUALIZE_GRID_THRESHOLD {
        return GridSlice {
            cols,
            first_row: 0,
            last_row: total_rows,
            total_rows,
        };
    }

    let row_pitch = (cell_height + spacing).max(1.0);
    let first_row =
        ((scroll_y.max(0.0) / row_pitch).floor() as usize).saturating_sub(overscan_rows);
    let visible_rows = (viewport_height.max(row_pitch) / row_pitch).ceil() as usize;
    let last_row = (first_row + visible_rows + overscan_rows * 2 + 2).min(total_rows);
    let clamped_first = first_row.min(last_row);

    GridSlice {
        cols,
        first_row: clamped_first,
        last_row,
        total_rows,
    }
}

/// Wraps a `Scrollable` and suppresses `ViewportScrolled` messages while the scroll offset stays
/// within the already-rendered safe overscan band `[safe_min_y, safe_max_y]` and the viewport
/// dimensions have not materially changed. This prevents 60–120 Hz `update()` + `view()` rebuilds
/// during smooth scrolling while keeping 100k+ virtualized windows seamlessly up to date.
struct ScrollGate<'a, Message> {
    child: Element<'a, Message>,
    safe_min_y: f32,
    safe_max_y: f32,
    last_width: f32,
    last_height: f32,
    extract_scroll: fn(&Message) -> Option<scrollable::Viewport>,
}

impl<'a, Message> ScrollGate<'a, Message> {
    fn new(
        child: Element<'a, Message>,
        safe_min_y: f32,
        safe_max_y: f32,
        viewport: VirtualViewport,
        extract_scroll: fn(&Message) -> Option<scrollable::Viewport>,
    ) -> Self {
        Self {
            child,
            safe_min_y,
            safe_max_y,
            last_width: viewport.width,
            last_height: viewport.height,
            extract_scroll,
        }
    }

    fn should_publish(&self, vp: scrollable::Viewport) -> bool {
        let y = vp.absolute_offset().y.max(0.0);
        let b = vp.bounds();
        let out_of_band = y < self.safe_min_y || y > self.safe_max_y;
        let resized =
            (b.width - self.last_width).abs() > 16.0 || (b.height - self.last_height).abs() > 16.0;
        out_of_band || resized
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for ScrollGate<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.child.as_widget().size_hint()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.child
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let mut local = Vec::new();
        let mut sub = Shell::new(&mut local);

        self.child.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut sub,
            viewport,
        );

        let captured = sub.is_event_captured();
        let redraw = sub.redraw_request();
        let layout_invalid = sub.is_layout_invalid();
        let widgets_invalid = sub.are_widgets_invalid();
        let ime = sub.input_method().clone();
        drop(sub);

        if captured {
            shell.capture_event();
        }
        shell.request_redraw_at(redraw);
        if layout_invalid {
            shell.invalidate_layout();
        }
        if widgets_invalid {
            shell.invalidate_widgets();
        }
        shell.request_input_method(&ime);

        for msg in local {
            if let Some(vp) = (self.extract_scroll)(&msg) {
                if self.should_publish(vp) {
                    shell.publish(msg);
                }
            } else {
                shell.publish(msg);
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Renders a virtualized vertical list instantiating only visible rows + overscan buffer,
/// while suppressing redundant per-pixel scroll rebuilds via `ScrollGate`.
#[allow(clippy::too_many_arguments)]
pub fn virtual_list<'a, T, Message: 'a>(
    items: &[T],
    row_height: f32,
    spacing: f32,
    viewport: VirtualViewport,
    overscan: usize,
    scroll_id: Id,
    on_scroll: impl Fn(scrollable::Viewport) -> Message + 'a,
    extract_scroll: fn(&Message) -> Option<scrollable::Viewport>,
    mut render_row: impl FnMut(usize, &T) -> Element<'a, Message>,
    tail: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    if items.len() <= VIRTUALIZE_LIST_THRESHOLD {
        let mut col = column![]
            .spacing(spacing)
            .padding([4, 8])
            .width(Length::Fill);

        for (idx, item) in items.iter().enumerate() {
            col = col.push(render_row(idx, item));
        }

        if let Some(extra) = tail {
            col = col.push(extra);
        }

        return scrollable(col)
            .id(scroll_id)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(6)
                    .scroller_width(5)
                    .margin(2),
            ))
            .style(ui_theme::slim_scrollable)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let pitch = row_height + spacing;
    let range = visible_list_range(
        items.len(),
        pitch,
        viewport.scroll_y,
        viewport.height,
        overscan,
    );
    let top_spacer = range.start as f32 * pitch;
    let bottom_spacer = (items.len().saturating_sub(range.end)) as f32 * pitch;

    // Always keep both spacer slots present so child tree indices stay structurally stable.
    let mut col = column![]
        .spacing(spacing)
        .padding([4, 8])
        .width(Length::Fill)
        .push(
            space()
                .width(Length::Fill)
                .height(Length::Fixed(top_spacer)),
        );

    for (idx, item) in items[range.clone()].iter().enumerate() {
        col = col.push(render_row(range.start + idx, item));
    }

    col = col.push(
        space()
            .width(Length::Fill)
            .height(Length::Fixed(bottom_spacer)),
    );

    if let Some(extra) = tail {
        col = col.push(extra);
    }

    let margin = (overscan / 2).max(4);
    let safe_min_y = if range.start == 0 {
        0.0
    } else {
        (range.start + margin) as f32 * pitch
    };
    let safe_max_y = if range.end >= items.len() {
        f32::INFINITY
    } else {
        ((range.end.saturating_sub(margin)) as f32 * pitch - viewport.height).max(safe_min_y)
    };

    let scroller: Element<'a, Message> = scrollable(col)
        .id(scroll_id)
        .on_scroll(on_scroll)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(6)
                .scroller_width(5)
                .margin(2),
        ))
        .style(ui_theme::slim_scrollable)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    Element::new(ScrollGate::new(
        scroller,
        safe_min_y,
        safe_max_y,
        viewport,
        extract_scroll,
    ))
}

/// Renders a virtualized responsive grid instantiating only visible rows + overscan rows,
/// while suppressing redundant per-pixel scroll rebuilds via `ScrollGate`.
#[allow(clippy::too_many_arguments)]
pub fn virtual_grid<'a, T, Message: 'a>(
    items: &[T],
    cell_width: f32,
    cell_height: f32,
    spacing: f32,
    viewport: VirtualViewport,
    overscan_rows: usize,
    needs_scroll_thumbs: bool,
    scroll_id: Id,
    on_scroll: impl Fn(scrollable::Viewport) -> Message + 'a,
    extract_scroll: fn(&Message) -> Option<scrollable::Viewport>,
    mut render_cell: impl FnMut(usize, &T) -> Element<'a, Message>,
    tail: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let slice = visible_grid_slice(
        items.len(),
        cell_width,
        cell_height,
        spacing,
        viewport.scroll_y,
        viewport.width,
        viewport.height,
        overscan_rows,
    );
    let row_pitch = cell_height + spacing;
    let virtualized = items.len() > VIRTUALIZE_GRID_THRESHOLD;
    let top_spacer = slice.first_row as f32 * row_pitch;
    let bottom_spacer = slice.total_rows.saturating_sub(slice.last_row) as f32 * row_pitch;

    let mut col = column![]
        .spacing(spacing)
        .padding([8, 10])
        .width(Length::Fill);

    if virtualized {
        col = col.push(
            space()
                .width(Length::Fill)
                .height(Length::Fixed(top_spacer)),
        );
    }

    for r in slice.first_row..slice.last_row {
        let start = r * slice.cols;
        let end = (start + slice.cols).min(items.len());
        let mut line = row![].spacing(spacing).align_y(Alignment::Start);
        for (offset, item) in items[start..end].iter().enumerate() {
            line = line.push(render_cell(start + offset, item));
        }
        col = col.push(line);
    }

    if virtualized {
        col = col.push(
            space()
                .width(Length::Fill)
                .height(Length::Fixed(bottom_spacer)),
        );
    }

    if let Some(extra) = tail {
        col = col.push(extra);
    }

    let (safe_min_y, safe_max_y) = if virtualized || needs_scroll_thumbs {
        let margin = (overscan_rows / 2).max(1);
        let min_y = if slice.first_row == 0 {
            0.0
        } else {
            (slice.first_row + margin) as f32 * row_pitch
        };
        let max_y = if slice.last_row >= slice.total_rows && !needs_scroll_thumbs {
            f32::INFINITY
        } else {
            ((slice.last_row.saturating_sub(margin)) as f32 * row_pitch - viewport.height)
                .max(min_y + row_pitch)
        };
        (min_y, max_y)
    } else {
        // Non-virtualized grid: never fire on scroll, only on viewport width resize!
        (0.0, f32::INFINITY)
    };

    let scroller: Element<'a, Message> = scrollable(col)
        .id(scroll_id)
        .on_scroll(on_scroll)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(6)
                .scroller_width(5)
                .margin(2),
        ))
        .style(ui_theme::slim_scrollable)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    Element::new(ScrollGate::new(
        scroller,
        safe_min_y,
        safe_max_y,
        viewport,
        extract_scroll,
    ))
}

/// Zero-message pointer-hover wrapper that pre-warms `path` in `DirPrefetcher` the moment
/// the cursor enters the widget, without publishing any Iced `Message` or forcing a redraw.
pub fn hover_prefetch<'a, Message: 'a>(
    child: impl Into<Element<'a, Message>>,
    path: PathBuf,
    prefetcher: Arc<DirPrefetcher>,
) -> Element<'a, Message> {
    Element::new(HoverPrefetch {
        child: child.into(),
        path,
        prefetcher,
    })
}

struct HoverPrefetch<'a, Message> {
    child: Element<'a, Message>,
    path: PathBuf,
    prefetcher: Arc<DirPrefetcher>,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for HoverPrefetch<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<bool>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(false)
    }

    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.child.as_widget().size_hint()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.child
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.child.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let was_hovered = tree.state.downcast_mut::<bool>();
        let now_hovered = cursor.is_over(layout.bounds());
        if now_hovered && !*was_hovered {
            self.prefetcher.request(self.path.clone());
        }
        *was_hovered = now_hovered;
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// Tracks rubber-band marquee drag-selection in content coordinates.
#[derive(Debug, Clone, Copy)]
pub struct MarqueeSelection {
    pub origin: Point,
    pub current: Point,
}

impl MarqueeSelection {
    pub fn rect(&self) -> Rectangle {
        let x = self.origin.x.min(self.current.x);
        let y = self.origin.y.min(self.current.y);
        let w = (self.origin.x - self.current.x).abs();
        let h = (self.origin.y - self.current.y).abs();
        Rectangle {
            x,
            y,
            width: w,
            height: h,
        }
    }

    pub fn is_meaningful(&self) -> bool {
        let r = self.rect();
        r.width > 6.0 || r.height > 6.0
    }
}

/// Computes item indices intersecting a marquee rectangle in list mode.
pub fn marquee_hit_list(
    total_items: usize,
    row_pitch: f32,
    scroll_y: f32,
    rect: Rectangle,
    pane_top_y: f32,
) -> Vec<usize> {
    if total_items == 0 || row_pitch <= 0.0 {
        return Vec::new();
    }
    let y0 = (rect.y - pane_top_y + scroll_y).max(0.0);
    let y1 = (rect.y + rect.height - pane_top_y + scroll_y).max(0.0);
    let first = (y0 / row_pitch).floor() as usize;
    let last = ((y1 / row_pitch).ceil() as usize).min(total_items);
    if first >= total_items {
        return Vec::new();
    }
    (first..last.max(first + 1).min(total_items)).collect()
}

/// Computes item indices intersecting a marquee rectangle in grid mode.
#[allow(clippy::too_many_arguments)]
pub fn marquee_hit_grid(
    total_items: usize,
    cell_width: f32,
    cell_height: f32,
    spacing: f32,
    viewport_width: f32,
    scroll_y: f32,
    rect: Rectangle,
    pane_origin: Point,
) -> Vec<usize> {
    if total_items == 0 {
        return Vec::new();
    }
    let usable_width = (viewport_width - 24.0).max(cell_width);
    let cols = ((usable_width + spacing) / (cell_width + spacing))
        .floor()
        .max(1.0) as usize;
    let col_pitch = cell_width + spacing;
    let row_pitch = cell_height + spacing;

    let rel_x0 = (rect.x - pane_origin.x - 10.0).max(0.0);
    let rel_x1 = (rect.x + rect.width - pane_origin.x - 10.0).max(0.0);
    let rel_y0 = (rect.y - pane_origin.y + scroll_y - 8.0).max(0.0);
    let rel_y1 = (rect.y + rect.height - pane_origin.y + scroll_y - 8.0).max(0.0);

    let first_col = ((rel_x0 / col_pitch).floor() as usize).min(cols.saturating_sub(1));
    let last_col = ((rel_x1 / col_pitch).floor() as usize).min(cols.saturating_sub(1));
    let first_row = (rel_y0 / row_pitch).floor() as usize;
    let last_row = (rel_y1 / row_pitch).floor() as usize;

    let mut out = Vec::new();
    for r in first_row..=last_row {
        for c in first_col..=last_col {
            let idx = r * cols + c;
            if idx < total_items {
                out.push(idx);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_list_caps_widgets_for_100k_items() {
        let range = visible_list_range(100_000, 30.0, 150_000.0, 600.0, 24);
        assert!(
            range.len() <= 80,
            "expected <= 80 widgets, got {}",
            range.len()
        );
        assert!(range.start >= 4970 && range.end <= 5060);
    }

    #[test]
    fn virtual_grid_caps_rows_for_100k_items() {
        let slice = visible_grid_slice(100_000, 120.0, 110.0, 8.0, 11_800.0, 1000.0, 700.0, 4);
        assert!(slice.cols >= 6);
        let rendered_rows = slice.last_row - slice.first_row;
        assert!(
            rendered_rows <= 20,
            "expected <= 20 rows, got {rendered_rows}"
        );
    }

    #[test]
    fn marquee_hit_selects_expected_rows() {
        let hits = marquee_hit_list(
            50,
            30.0,
            60.0,
            Rectangle {
                x: 10.0,
                y: 130.0,
                width: 200.0,
                height: 60.0,
            },
            100.0,
        );
        assert_eq!(hits, vec![3, 4]);
    }
}
