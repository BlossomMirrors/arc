use crate::ui::*;
use cosmic::iced::advanced::layout::{Layout, Limits, Node};
use cosmic::iced::advanced::widget::operation::Scrollable;
use cosmic::iced::advanced::widget::{tree, Operation, Tree};
use cosmic::iced::advanced::{overlay, renderer, Clipboard, Renderer as _, Shell, Widget};
use cosmic::iced::{mouse, window, Event, Point, Rectangle, Size, Vector};
use cosmic::Renderer;
use std::any::Any;
use std::time::{Duration, Instant};

const THRESHOLD: f32 = 6.0;
const DECELERATION: f32 = 4000.0;
const MAX_VELOCITY: f32 = 2500.0;
const SNAP_VELOCITY: f32 = 400.0;
const SNAP_DISTANCE: f32 = 0.2;
const STEP_DURATION: Duration = Duration::from_millis(300);
const PAGE_DURATION: Duration = Duration::from_millis(400);

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(2)
}

struct Tween {
    from: f32,
    to: f32,
    start: Option<Instant>,
    duration: Duration,
    ease: fn(f32) -> f32,
}

impl Tween {
    fn new(from: f32, to: f32, duration: Duration, ease: fn(f32) -> f32) -> Self {
        Self { from, to, start: None, duration, ease }
    }

    fn sample(&mut self, now: Instant) -> (f32, bool) {
        let start = *self.start.get_or_insert(now);
        let t = (now.saturating_duration_since(start).as_secs_f32() / self.duration.as_secs_f32()).min(1.0);
        (self.from + (self.to - self.from) * (self.ease)(t), t >= 1.0)
    }
}

#[derive(Default)]
struct State {
    origin: Option<Point>,
    start: f32,
    active: bool,
    last: Option<(Instant, f32)>,
    velocity: f32,
    tween: Option<Tween>,
    step: Option<f32>,
    page: Option<usize>,
    hovered: Option<bool>,
}

struct Probe {
    target: Option<f32>,
    found: Option<(f32, f32)>,
}

impl Operation for Probe {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        let max = (content_bounds.width - bounds.width).max(0.0);
        self.found = Some((translation.x, max));
        if let Some(x) = self.target {
            state.scroll_to(AbsoluteOffset { x: Some(x.clamp(0.0, max)), y: None });
        }
    }
}

struct Step {
    id: widget::Id,
    direction: f32,
}

impl<T> Operation<T> for Step {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn custom(&mut self, id: Option<&widget::Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if id == Some(&self.id) {
            if let Some(state) = state.downcast_mut::<State>() {
                state.step = Some(self.direction);
            }
        }
    }
}

pub fn step(id: widget::Id, forward: bool) -> Task {
    cosmic::iced::advanced::widget::operate(Step { id, direction: if forward { 1.0 } else { -1.0 } })
}

struct Paging<'a> {
    index: usize,
    stride: f32,
    on_select: Box<dyn Fn(usize) -> Message + 'a>,
}

pub struct Drag<'a> {
    content: Element<'a, Message>,
    id: Option<widget::Id>,
    paging: Option<Paging<'a>>,
    on_hover: Option<Box<dyn Fn(bool) -> Message + 'a>>,
    radius: f32,
}

pub fn drag<'a>(scrollable: impl Into<Element<'a, Message>>) -> Drag<'a> {
    Drag { content: scrollable.into(), id: None, paging: None, on_hover: None, radius: 0.0 }
}

impl<'a> Drag<'a> {
    pub fn id(mut self, id: widget::Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn paging(mut self, index: usize, stride: f32, on_select: impl Fn(usize) -> Message + 'a) -> Self {
        self.paging = Some(Paging { index, stride, on_select: Box::new(on_select) });
        self
    }

    pub fn on_hover(mut self, on_hover: impl Fn(bool) -> Message + 'a) -> Self {
        self.on_hover = Some(Box::new(on_hover));
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    fn scroll(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, target: Option<f32>) -> (f32, f32) {
        let mut probe = Probe { target, found: None };
        self.content.as_widget_mut().operate(tree, layout, renderer, &mut probe);
        probe.found.unwrap_or_default()
    }

    fn animate(&mut self, state: &mut State, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, now: Instant) -> bool {
        if let Some(direction) = state.step.take() {
            let (offset, max) = self.scroll(tree, layout, renderer, None);
            let target = (offset + direction * layout.bounds().width * 0.8).clamp(0.0, max);
            state.tween = Some(Tween::new(offset, target, STEP_DURATION, ease_in_out));
        }
        let paging = self.paging.as_ref().map(|p| (p.index, p.stride)).filter(|_| !state.active);
        if let Some((index, stride)) = paging {
            let target = index as f32 * stride;
            if state.page.is_none() {
                self.scroll(tree, layout, renderer, Some(target));
                state.page = Some(index);
            } else if state.page != Some(index) {
                let (offset, _) = self.scroll(tree, layout, renderer, None);
                state.tween = Some(Tween::new(offset, target, PAGE_DURATION, ease_in_out));
                state.page = Some(index);
            } else if state.tween.is_none() {
                let (offset, _) = self.scroll(tree, layout, renderer, None);
                if (offset - target).abs() > 0.5 {
                    self.scroll(tree, layout, renderer, Some(target));
                }
            }
        }
        let Some(tween) = &mut state.tween else {
            return false;
        };
        let (x, done) = tween.sample(now);
        if done {
            state.tween = None;
        }
        self.scroll(tree, layout, renderer, Some(x));
        true
    }

    fn release(&mut self, state: &mut State, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, shell: &mut Shell<'_, Message>) {
        let velocity = if state.last.is_some_and(|(at, _)| at.elapsed() < Duration::from_millis(100)) {
            state.velocity
        } else {
            0.0
        };
        let (offset, max) = self.scroll(tree, layout, renderer, None);
        match &self.paging {
            Some(paging) => {
                let start = (state.start / paging.stride).round();
                let moved = offset / paging.stride - start;
                let target = if velocity < -SNAP_VELOCITY || moved > SNAP_DISTANCE {
                    start + 1.0
                } else if velocity > SNAP_VELOCITY || moved < -SNAP_DISTANCE {
                    start - 1.0
                } else {
                    start
                };
                let index = target.clamp(0.0, (max / paging.stride).round()) as usize;
                state.tween = Some(Tween::new(offset, index as f32 * paging.stride, PAGE_DURATION, ease_in_out));
                state.page = Some(index);
                if index != paging.index {
                    shell.publish((paging.on_select)(index));
                }
            }
            None if velocity != 0.0 => {
                let duration = velocity.abs() / DECELERATION;
                let target = offset - velocity * duration / 2.0;
                state.tween = Some(Tween::new(offset, target, Duration::from_secs_f32(duration), ease_out));
            }
            None => {}
        }
    }
}

impl Widget<Message, Theme, Renderer> for Drag<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        operation.custom(self.id.as_ref(), layout.bounds(), tree.state.downcast_mut::<State>());
        self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Tree { state, children, .. } = tree;
        let state = state.downcast_mut::<State>();
        let child = &mut children[0];
        if let Some(on_hover) = &self.on_hover {
            let hovered = cursor.land().is_over(layout.bounds());
            if state.hovered != Some(hovered) {
                state.hovered = Some(hovered);
                shell.publish(on_hover(hovered));
            }
        }
        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                if self.animate(state, child, layout, renderer, *now) {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(position) = cursor.position_over(layout.bounds()) {
                    state.origin = Some(position);
                    if self.paging.is_none() {
                        state.tween = None;
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(origin), Some(position)) = (state.origin, cursor.land().position()) {
                    if !state.active {
                        let (dx, dy) = (position.x - origin.x, position.y - origin.y);
                        if dx.abs() < THRESHOLD || dx.abs() < dy.abs() {
                            return self.content.as_widget_mut().update(
                                child, event, layout, cursor, renderer, clipboard, shell, viewport,
                            );
                        }
                        let (offset, max) = self.scroll(child, layout, renderer, None);
                        if max <= 0.0 {
                            state.origin = None;
                        } else {
                            state.active = true;
                            state.origin = Some(position);
                            state.start = offset;
                            state.tween = None;
                            state.last = None;
                            self.content.as_widget_mut().update(
                                child,
                                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                                layout,
                                mouse::Cursor::Unavailable,
                                renderer,
                                clipboard,
                                shell,
                                viewport,
                            );
                        }
                    }
                    if let (true, Some(origin)) = (state.active, state.origin) {
                        let now = Instant::now();
                        if let Some((at, x)) = state.last {
                            let dt = now.duration_since(at).as_secs_f32();
                            if dt > 0.0 {
                                state.velocity = ((position.x - x) / dt).clamp(-MAX_VELOCITY, MAX_VELOCITY);
                            }
                        }
                        state.last = Some((now, position.x));
                        self.scroll(child, layout, renderer, Some(state.start - (position.x - origin.x)));
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.origin = None;
                if std::mem::take(&mut state.active) {
                    self.release(state, child, layout, renderer, shell);
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { .. }) if self.paging.is_some() => return,
            _ => {}
        }
        self.content.as_widget_mut().update(child, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().active {
            return mouse::Interaction::Grabbing;
        }
        self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(&tree.children[0], renderer, theme, style, layout, cursor, viewport);
        if self.radius <= 0.0 {
            return;
        }
        // iced only clips to rectangles, so the viewport corners outside the radius get painted over with the window background.
        let bounds = layout.bounds();
        renderer.with_layer(bounds, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: bounds.expand(self.radius),
                    border: Border {
                        color: theme.cosmic().bg_color().into(),
                        width: self.radius,
                        radius: (2.0 * self.radius).into(),
                    },
                    ..Default::default()
                },
                Color::TRANSPARENT,
            );
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

impl<'a> From<Drag<'a>> for Element<'a, Message> {
    fn from(drag: Drag<'a>) -> Self {
        Element::new(drag)
    }
}
