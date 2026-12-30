use crate::ui_theme::{UiPalette, with_alpha};
use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::operation::{Operation, Outcome, Scrollable};
use iced::advanced::widget::{Id, Tree, Widget, operate, tree};
use iced::advanced::{Clipboard, Shell};
use iced::widget::button;
use iced::{
    Background, Border, Element, Event, Length, Padding, Point, Rectangle, Size, Task, Theme,
    Vector, mouse, window,
};
use std::any::Any;
use std::path::PathBuf;

/// A drop target inside QuickFM that can accept dragged local files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropDestination {
    /// A specific directory (subfolder row/card, bookmark, place, tree node, or tab).
    Dir(PathBuf),
    /// The sidebar Trash item.
    Trash,
    /// A pane's main content viewport (drops into the pane's current directory).
    PaneDir { pane_idx: usize, dir: PathBuf },
}

#[derive(Debug, Clone)]
struct DropTargetMarker {
    dest: DropDestination,
    priority: u8,
}

/// Wraps a widget as a hit-testable drop target with an optional drag-hover highlight ring.
pub struct DropZone<'a, Message> {
    child: Element<'a, Message>,
    dest: DropDestination,
    priority: u8,
    highlighted: bool,
    radius: f32,
}

pub fn drop_zone<'a, Message: 'a>(
    child: impl Into<Element<'a, Message>>,
    dest: DropDestination,
    priority: u8,
    highlighted: bool,
    radius: f32,
) -> Element<'a, Message> {
    Element::new(DropZone {
        child: child.into(),
        dest,
        priority,
        highlighted,
        radius,
    })
}

impl<Message> Widget<Message, Theme, iced::Renderer> for DropZone<'_, Message> {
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
        let mut marker = DropTargetMarker {
            dest: self.dest.clone(),
            priority: self.priority,
        };
        operation.custom(None, layout.bounds(), &mut marker);
        operation.traverse(&mut |op| {
            self.child
                .as_widget_mut()
                .operate(&mut tree.children[0], layout, renderer, op);
        });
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

        if self.highlighted {
            let pal = UiPalette::from_theme(theme);
            renderer.fill_quad(
                Quad {
                    bounds: layout.bounds(),
                    border: Border {
                        color: pal.accent,
                        width: 2.0,
                        radius: self.radius.into(),
                    },
                    ..Quad::default()
                },
                Background::Color(with_alpha(pal.accent, 0.14)),
            );
        }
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

struct HitTestDropTarget {
    point: Point,
    pending_scroll: Option<(Rectangle, Vector)>,
    scroll_stack: Vec<(Rectangle, Vector)>,
    best: Option<(u8, DropDestination)>,
}

impl HitTestDropTarget {
    fn new(point: Point) -> Self {
        Self {
            point,
            pending_scroll: None,
            scroll_stack: Vec::new(),
            best: None,
        }
    }

    fn current_translation(&self) -> Vector {
        self.scroll_stack
            .iter()
            .fold(Vector::new(0.0, 0.0), |acc, (_, t)| acc + *t)
    }

    fn screen_visible_rect(&self, bounds: Rectangle) -> Option<Rectangle> {
        let tr = self.current_translation();
        let mut rect = Rectangle {
            x: bounds.x - tr.x,
            y: bounds.y - tr.y,
            width: bounds.width,
            height: bounds.height,
        };
        for (clip, _) in &self.scroll_stack {
            rect = rect.intersection(clip)?;
        }
        Some(rect)
    }
}

impl Operation<Option<DropDestination>> for HitTestDropTarget {
    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        let tr = self.current_translation();
        let screen_clip = Rectangle {
            x: bounds.x - tr.x,
            y: bounds.y - tr.y,
            width: bounds.width,
            height: bounds.height,
        };
        self.pending_scroll = Some((screen_clip, translation));
    }

    fn traverse(
        &mut self,
        operate_fn: &mut dyn FnMut(&mut dyn Operation<Option<DropDestination>>),
    ) {
        if let Some(entry) = self.pending_scroll.take() {
            self.scroll_stack.push(entry);
            operate_fn(self);
            self.scroll_stack.pop();
        } else {
            operate_fn(self);
        }
    }

    fn custom(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        let Some(marker) = state.downcast_ref::<DropTargetMarker>() else {
            return;
        };
        let Some(visible) = self.screen_visible_rect(bounds) else {
            return;
        };
        if visible.contains(self.point) {
            let replace = match &self.best {
                None => true,
                Some((best_prio, _)) => marker.priority >= *best_prio,
            };
            if replace {
                self.best = Some((marker.priority, marker.dest.clone()));
            }
        }
    }

    fn finish(&self) -> Outcome<Option<DropDestination>> {
        Outcome::Some(self.best.as_ref().map(|(_, d)| d.clone()))
    }
}

/// Hit-tests `point` (in logical window coordinates) against all `DropZone` widgets in
/// the live widget tree, accounting for nested `Scrollable` offsets and clip regions.
pub fn hit_test_drop_target(point: Point) -> Task<Option<DropDestination>> {
    operate(HitTestDropTarget::new(point))
}

#[derive(Debug, Clone, Copy, Default)]
struct EntryState {
    is_pressed: bool,
    is_hovered: bool,
}

type EntryStyleFn<'a> = Box<dyn Fn(&Theme, button::Status) -> button::Style + 'a>;

/// Interactive file-item container that fires `on_left_press` immediately on mouse-down
/// (unlike `iced::widget::Button`, which fires on release), enabling real press-and-drag
/// gestures while preserving exact `button::Style` hover/pressed visuals.
pub struct DraggableEntry<'a, Message> {
    content: Element<'a, Message>,
    width: Length,
    height: Length,
    padding: Padding,
    style: EntryStyleFn<'a>,
    on_left_press: Option<Message>,
    on_left_release: Option<Message>,
    on_middle_press: Option<Message>,
    on_right_press: Option<Message>,
}

impl<'a, Message: Clone + 'a> DraggableEntry<'a, Message> {
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
    ) -> Self {
        Self {
            content: content.into(),
            width: Length::Shrink,
            height: Length::Shrink,
            padding: Padding::ZERO,
            style: Box::new(style),
            on_left_press: None,
            on_left_release: None,
            on_middle_press: None,
            on_right_press: None,
        }
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn on_left_press(mut self, msg: Message) -> Self {
        self.on_left_press = Some(msg);
        self
    }

    pub fn on_left_release(mut self, msg: Message) -> Self {
        self.on_left_release = Some(msg);
        self
    }

    pub fn on_middle_press(mut self, msg: Message) -> Self {
        self.on_middle_press = Some(msg);
        self
    }

    pub fn on_right_press(mut self, msg: Message) -> Self {
        self.on_right_press = Some(msg);
        self
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for DraggableEntry<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<EntryState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(EntryState::default())
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::padded(limits, self.width, self.height, self.padding, |limits| {
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, limits)
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |op| {
            if let Some(child_layout) = layout.children().next() {
                self.content.as_widget_mut().operate(
                    &mut tree.children[0],
                    child_layout,
                    renderer,
                    op,
                );
            }
        });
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
        if let Some(child_layout) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }

        if shell.is_event_captured() {
            return;
        }

        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<EntryState>();
        let over = cursor.is_over(bounds);

        if state.is_hovered != over {
            state.is_hovered = over;
            shell.request_redraw();
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if over {
                    state.is_pressed = true;
                    shell.request_redraw();
                    if let Some(msg) = &self.on_left_press {
                        shell.publish(msg.clone());
                        shell.capture_event();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.is_pressed {
                    state.is_pressed = false;
                    shell.request_redraw();
                }
                if over && let Some(msg) = &self.on_left_release {
                    shell.publish(msg.clone());
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if over && let Some(msg) = &self.on_middle_press {
                    shell.publish(msg.clone());
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if over && let Some(msg) = &self.on_right_press {
                    shell.publish(msg.clone());
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) | Event::Window(window::Event::Unfocused)
                if state.is_pressed || state.is_hovered =>
            {
                state.is_pressed = false;
                state.is_hovered = false;
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<EntryState>();
        let status = if state.is_pressed {
            button::Status::Pressed
        } else if cursor.is_over(bounds) {
            button::Status::Hovered
        } else {
            button::Status::Active
        };

        let style = (self.style)(theme, status);
        if style.background.is_some() || style.border.width > 0.0 || style.shadow.color.a > 0.0 {
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: style.border,
                    shadow: style.shadow,
                    snap: style.snap,
                },
                style
                    .background
                    .unwrap_or(Background::Color(iced::Color::TRANSPARENT)),
            );
        }

        if let Some(child_layout) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                &renderer::Style {
                    text_color: style.text_color,
                },
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let child_layout = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child_layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<DraggableEntry<'a, Message>> for Element<'a, Message> {
    fn from(entry: DraggableEntry<'a, Message>) -> Self {
        Element::new(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_respects_scroll_translation_and_priority() {
        let mut op = HitTestDropTarget::new(Point::new(150.0, 120.0));

        // Pane background (priority 1)
        let mut pane_marker = DropTargetMarker {
            dest: DropDestination::PaneDir {
                pane_idx: 0,
                dir: PathBuf::from("/tmp"),
            },
            priority: 1,
        };
        op.custom(
            None,
            Rectangle {
                x: 100.0,
                y: 80.0,
                width: 400.0,
                height: 400.0,
            },
            &mut pane_marker,
        );

        // Simulated scrollable shifted down by 200px (viewport at y=80..480)
        op.scroll_stack.push((
            Rectangle {
                x: 100.0,
                y: 80.0,
                width: 400.0,
                height: 400.0,
            },
            Vector::new(0.0, 200.0),
        ));

        // Folder row at content y=300..334 -> screen y=100..134 (contains y=120!)
        let mut folder_marker = DropTargetMarker {
            dest: DropDestination::Dir(PathBuf::from("/tmp/photos")),
            priority: 3,
        };
        op.custom(
            None,
            Rectangle {
                x: 100.0,
                y: 300.0,
                width: 400.0,
                height: 34.0,
            },
            &mut folder_marker,
        );

        // Folder row scrolled out above viewport at content y=100..134 -> screen y=-100..-66 (clipped!)
        let mut clipped_marker = DropTargetMarker {
            dest: DropDestination::Dir(PathBuf::from("/tmp/offscreen")),
            priority: 3,
        };
        op.custom(
            None,
            Rectangle {
                x: 100.0,
                y: 100.0,
                width: 400.0,
                height: 34.0,
            },
            &mut clipped_marker,
        );

        op.scroll_stack.pop();

        match op.finish() {
            Outcome::Some(Some(DropDestination::Dir(p))) => {
                assert_eq!(p, PathBuf::from("/tmp/photos"));
            }
            other => panic!("expected /tmp/photos hit, got {other:?}"),
        }
    }
}
