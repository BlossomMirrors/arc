use crate::ui::*;
use cosmic::iced::gradient::Linear;
use cosmic::iced::mouse::Cursor;
use cosmic::iced::widget::canvas::{self, Frame, Geometry, Path};
use cosmic::iced::{Gradient, Point, Radians, Rectangle, Size, Vector};
use std::sync::OnceLock;
use std::time::Instant;

const LOADER_WIDTH: f32 = 560.0;
const LOADER_HEIGHT: f32 = 170.0;
const LOADER_DELAY: f32 = 0.5;
const LOADER_CYCLE: f32 = 6.0;
const BLOCK_SIZE: f32 = 56.0;
const BLOCK_RADIUS: f32 = 20.0;
const EDGE_FADE: f32 = 120.0;
const SHIMMER_SWEEP: f32 = 1.2;
const SHIMMER_PAUSE: f32 = 0.4;

struct Conveyor {
    phase: f32,
}

fn lighter(color: Color, factor: f32) -> Color {
    Color {
        r: (color.r * factor).min(1.0),
        g: (color.g * factor).min(1.0),
        b: (color.b * factor).min(1.0),
        a: color.a,
    }
}

impl<M> canvas::Program<M, Theme> for Conveyor {
    type State = ();

    fn draw(&self, _: &(), renderer: &cosmic::Renderer, theme: &Theme, bounds: Rectangle, _: Cursor) -> Vec<Geometry> {
        let cosmic = theme.cosmic();
        let accent: Color = cosmic.accent_color().into();
        let background: Color = cosmic.bg_color().into();
        let mut frame = Frame::new(renderer, bounds.size());
        let blocks = [(0.0, 1.35, 0.3), (0.2, 1.25, 0.42), (0.4, 1.15, 0.54), (0.6, 1.05, 0.66), (0.8, 1.0, 0.78)];
        let half = BLOCK_SIZE / 2.0;
        let shape = Path::rounded_rectangle(Point::new(-half, -half), Size::new(BLOCK_SIZE, BLOCK_SIZE), BLOCK_RADIUS.into());
        for (offset, light, shadow) in blocks {
            let phase = (self.phase + offset) % 1.0;
            let bob = (phase * 12.0) % 1.0;
            let x = -110.0 + phase * (bounds.width + 112.0) + half;
            let y = 57.0 - 9.0 * (1.0 - 2.0 * (bob - 0.5).abs()) + half;
            frame.with_save(|frame| {
                frame.translate(Vector::new(x, y));
                frame.rotate(Radians(phase * 6.0 * std::f32::consts::PI));
                frame.fill(
                    &shape,
                    canvas::gradient::Linear::new(Point::new(0.0, -half), Point::new(0.0, half))
                        .add_stop(0.0, lighter(accent, light))
                        .add_stop(1.0, Color { a: shadow, ..background }),
                );
                frame.fill(
                    &shape,
                    canvas::gradient::Linear::new(Point::new(0.0, -half), Point::new(0.0, half))
                        .add_stop(0.0, Color { a: 0.2, ..Color::WHITE })
                        .add_stop(0.58, Color::TRANSPARENT),
                );
            });
        }
        let edge = |from: f32, to: f32| {
            canvas::gradient::Linear::new(Point::new(from, 0.0), Point::new(to, 0.0))
                .add_stop(0.0, background)
                .add_stop(1.0, Color { a: 0.0, ..background })
        };
        frame.fill_rectangle(Point::ORIGIN, Size::new(EDGE_FADE, bounds.height), edge(0.0, EDGE_FADE));
        frame.fill_rectangle(
            Point::new(bounds.width - EDGE_FADE, 0.0),
            Size::new(EDGE_FADE, bounds.height),
            edge(bounds.width, bounds.width - EDGE_FADE),
        );
        vec![frame.into_geometry()]
    }
}

pub fn conveyor_loader<'a>(elapsed: f32) -> Element<'a, Message> {
    let content: Element<'a, Message> = if elapsed < LOADER_DELAY {
        widget::Space::new().width(Length::Fixed(LOADER_WIDTH)).height(Length::Fixed(LOADER_HEIGHT)).into()
    } else {
        canvas::Canvas::new(Conveyor { phase: ((elapsed - LOADER_DELAY) / LOADER_CYCLE) % 1.0 })
            .width(Length::Fixed(LOADER_WIDTH))
            .height(Length::Fixed(LOADER_HEIGHT))
            .into()
    };
    widget::container(content).center(Length::Fill).into()
}

fn shimmer_position() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed().as_secs_f32();
    let t = (elapsed % (SHIMMER_SWEEP + SHIMMER_PAUSE)) / SHIMMER_SWEEP;
    if t >= 1.0 {
        return 2.0;
    }
    let eased = if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0 };
    -0.25 + eased * 1.5
}

pub fn skeleton_block<'a>(width: Length, height: f32, radius: f32) -> Element<'a, Message> {
    widget::container(widget::Space::new().width(width).height(Length::Fixed(height)))
        .width(width)
        .height(Length::Fixed(height))
        .class(theme::Container::custom(move |theme| {
            let component = &theme.current_container().component;
            let base: Color = component.base.into();
            let highlight: Color = component.hover.into();
            let center = shimmer_position();
            let background = if (-0.25..=1.25).contains(&center) {
                let mix = |offset: f32| {
                    let t = (1.0 - (offset - center).abs() / 0.25).max(0.0);
                    Color {
                        r: base.r + (highlight.r - base.r) * t,
                        g: base.g + (highlight.g - base.g) * t,
                        b: base.b + (highlight.b - base.b) * t,
                        a: base.a + (highlight.a - base.a) * t,
                    }
                };
                let mut gradient = Linear::new(Radians(std::f32::consts::FRAC_PI_2));
                for offset in [0.0, center - 0.25, center, center + 0.25, 1.0] {
                    if (0.0..=1.0).contains(&offset) {
                        gradient = gradient.add_stop(offset, mix(offset));
                    }
                }
                Background::Gradient(Gradient::Linear(gradient))
            } else {
                Background::Color(base)
            };
            widget::container::Style {
                background: Some(background),
                border: Border { radius: radius.into(), ..Default::default() },
                ..Default::default()
            }
        }))
        .into()
}

pub fn skeleton<'a>(width: Length, height: f32) -> Element<'a, Message> {
    let radius = cosmic::theme::active().cosmic().corner_radii.radius_m[0];
    skeleton_block(width, height, radius)
}

fn partial_line<'a>(portion: u16, height: f32) -> Element<'a, Message> {
    widget::row::with_capacity(2)
        .push(skeleton(Length::FillPortion(portion), height))
        .push(widget::Space::new().width(Length::FillPortion(10 - portion)))
        .into()
}

pub fn text_skeleton<'a>() -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::column::with_capacity(4)
        .spacing(spacing.space_xs)
        .push(skeleton(Length::Fill, 14.0))
        .push(skeleton(Length::Fill, 14.0))
        .push(partial_line(7, 14.0))
        .push(widget::container(skeleton(Length::Fill, GRID * 12.0)).padding([spacing.space_xs, 0, 0, 0]))
        .into()
}

pub fn detail_skeleton<'a>() -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let header = widget::row::with_capacity(2)
        .spacing(spacing.space_m)
        .align_y(Alignment::Center)
        .push(skeleton_block(Length::Fixed(128.0), 128.0, 24.0))
        .push(
            widget::column::with_capacity(4)
                .spacing(spacing.space_xs)
                .width(Length::Fill)
                .push(skeleton(Length::Fixed(220.0), 28.0))
                .push(skeleton(Length::Fixed(280.0), 16.0))
                .push(
                    widget::row::with_capacity(2)
                        .spacing(spacing.space_xs)
                        .push(skeleton_block(Length::Fixed(60.0), 22.0, 11.0))
                        .push(skeleton_block(Length::Fixed(80.0), 22.0, 11.0)),
                )
                .push(skeleton(Length::Fixed(110.0), 32.0)),
        );
    widget::column::with_capacity(6)
        .spacing(spacing.space_m)
        .push(header)
        .push(widget::divider::horizontal::default())
        .push(skeleton(Length::Fill, 16.0))
        .push(skeleton(Length::Fill, 16.0))
        .push(partial_line(6, 16.0))
        .push(skeleton(Length::Fill, GRID * 14.0))
        .into()
}
