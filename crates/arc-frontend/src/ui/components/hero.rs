use crate::ui::*;
use crate::services::home::{Card, HeroItem};
use cosmic::iced::gradient::Linear;
use cosmic::iced::{Gradient, Radians, Rectangle, Size};

pub fn hero_height(window_height: f32) -> f32 {
    (window_height * 0.62).max(350.0)
}

fn foreground(dark: bool, alpha: f32) -> Color {
    if dark {
        Color { a: alpha, ..Color::WHITE }
    } else {
        Color { a: alpha * 0.88, ..Color::BLACK }
    }
}

pub fn hero_app_row<'a>(images: &Images, card: &'a Card, busy: bool, dark: bool, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let app = AppRef { id: card.id.clone(), name: card.name.clone(), icon: card.icon_url.clone() };
    let mut info = widget::column::with_capacity(2).width(Length::Fill).push(
        widget::text::heading(&card.name)
            .class(theme::Text::Color(foreground(dark, 1.0)))
            .ellipsize(one_line()),
    );
    if !card.summary.is_empty() {
        info = info.push(
            widget::text::caption(&card.summary)
                .class(theme::Text::Color(foreground(dark, 0.85)))
                .ellipsize(one_line()),
        );
    }
    let row = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(app_icon(images, &card.icon_url, 32.0))
        .push(info)
        .push(item_buttons(&app, card.installed, busy, ButtonsMode::Install, false));
    widget::button::custom(row)
        .padding([spacing.space_xs, spacing.space_m])
        .width(Length::Fill)
        .height(Length::Fixed(GRID * 2.8))
        .class(custom_button(move |theme, state| {
            let base = if dark { Color::WHITE } else { Color::BLACK };
            let alpha = match (dark, state.lifted()) {
                (true, true) => 0.18,
                (true, false) => 0.08,
                (false, true) => 0.14,
                (false, false) => 0.06,
            };
            button::Style {
                background: Some(Background::Color(Color { a: alpha, ..base })),
                border_radius: theme.cosmic().corner_radii.radius_s.into(),
                text_color: Some(foreground(dark, 1.0)),
                icon_color: Some(foreground(dark, 1.0)),
                ..button::Style::new()
            }
        }))
        .on_press(on_press)
        .into()
}

pub const HERO_GAP: f32 = 8.0;
const DOT: f32 = 8.0;
const ACTIVE_DOT: f32 = 30.0;
const TEXT_SHARE: f32 = 0.52;
const PANEL_RADIUS: f32 = 12.0;

fn panel_height() -> f32 {
    3.0 * GRID * 2.8 + 4.0 * cosmic::theme::spacing().space_xxs as f32
}

fn backdrop<'a>(handle: &widget::image::Handle, slide: Size, panel: Rectangle) -> Element<'a, Message> {
    let widget::image::Handle::Rgba { width, height, .. } = handle else {
        return widget::Space::new().into();
    };
    let (width, height) = (*width as f32, *height as f32);
    let scale = (slide.width / width).max(slide.height / height);
    let crop = Rectangle {
        x: ((panel.x + (width * scale - slide.width) / 2.0) / scale) as u32,
        y: ((panel.y + (height * scale - slide.height) / 2.0) / scale) as u32,
        width: (panel.width / scale).ceil() as u32,
        height: (panel.height / scale).ceil() as u32,
    };
    widget::image(handle.clone())
        .crop(crop)
        .width(Length::Fixed(panel.width))
        .height(Length::Fixed(panel.height))
        .content_fit(cosmic::iced::ContentFit::Fill)
        .border_radius([PANEL_RADIUS, PANEL_RADIUS, 0.0, 0.0])
        .into()
}

pub fn hero_slide<'a>(
    images: &Images,
    item: &'a HeroItem,
    dark: bool,
    apps: Vec<Element<'a, Message>>,
    size: Size,
    on_press: Message,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let radius = cosmic::theme::active().cosmic().corner_radii.radius_m[0];
    let column_width = (size.width * TEXT_SHARE).min(GRID * 34.0);
    let has_apps = !apps.is_empty();
    let mut text = widget::column::with_capacity(3).spacing(6).width(Length::Fixed(column_width)).push(
        widget::text::title1(&item.title)
            .class(theme::Text::Color(foreground(dark, 1.0)))
            .wrapping(wrap_words())
            .ellipsize(lines(2)),
    );
    if !item.body.is_empty() {
        text = text.push(
            widget::text::body(&item.body)
                .class(theme::Text::Color(foreground(dark, 0.85)))
                .wrapping(wrap_words())
                .ellipsize(lines(2)),
        );
    }
    let mut column = widget::column::with_capacity(2).spacing(10).push(text);
    if has_apps {
        let line = if dark { Color { a: 0.35, ..Color::WHITE } } else { Color { a: 0.25, ..Color::BLACK } };
        column = column.push(
            widget::container(widget::Space::new().width(Length::Fixed(column_width * 0.75)).height(Length::Fixed(1.0)))
                .class(theme::Container::custom(move |_| widget::container::Style {
                    background: Some(Background::Color(line)),
                    ..Default::default()
                })),
        );
        let height = panel_height();
        let rect = Rectangle { x: PAGE_PADDING, y: size.height - height, width: column_width, height };
        let blur = match images.blurred(&item.banner_url) {
            Some(handle) => backdrop(handle, size, rect),
            None => widget::Space::new().into(),
        };
        let rows = widget::container(widget::scrollable(widget::column::with_children(apps).spacing(spacing.space_xxs)))
            .padding(spacing.space_xxs)
            .width(Length::Fill)
            .height(Length::Fill)
            .class(theme::Container::custom(|_| widget::container::Style {
                background: Some(Background::Color(Color { a: 0.18, ..Color::WHITE })),
                border: Border { radius: [PANEL_RADIUS, PANEL_RADIUS, 0.0, 0.0].into(), ..Default::default() },
                ..Default::default()
            }));
        column = column.push(
            cosmic::iced::widget::stack![blur, rows]
                .width(Length::Fixed(column_width))
                .height(Length::Fixed(height)),
        );
    }
    let shade = if dark { Color::BLACK } else { Color::WHITE };
    let overlay = widget::container(column)
        .padding([0, 0, if has_apps { 0 } else { 36 }, PAGE_PADDING as u16])
        .width(Length::Fill)
        .height(Length::Fill)
        .align_bottom(Length::Fill)
        .class(theme::Container::custom(move |_| widget::container::Style {
            background: Some(Background::Gradient(Gradient::Linear(
                Linear::new(Radians(std::f32::consts::PI))
                    .add_stop(0.35, Color { a: 0.0, ..shade })
                    .add_stop(1.0, Color { a: 0.45, ..shade }),
            ))),
            border: Border { radius: radius.into(), ..Default::default() },
            ..Default::default()
        }));
    let banner: Element<'a, Message> = if item.is_story {
        cover_image(images, &item.banner_url, Length::Fixed(size.width), size.height, radius)
    } else {
        widget::container(
            widget::container(app_icon(images, &item.icon_url, 128.0))
                .padding([0, (GRID * 4.0) as u16])
                .align_right(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .class(theme::Container::custom(move |theme| {
            let accent: Color = theme.cosmic().accent_color().into();
            widget::container::Style {
                background: Some(Background::Gradient(Gradient::Linear(
                    Linear::new(Radians(std::f32::consts::FRAC_PI_4))
                        .add_stop(0.0, accent)
                        .add_stop(1.0, Color { r: accent.r * 0.45, g: accent.g * 0.45, b: accent.b * 0.45, a: 1.0 }),
                ))),
                border: Border { radius: radius.into(), ..Default::default() },
                ..Default::default()
            }
        }))
        .into()
    };
    widget::button::custom(cosmic::iced::widget::stack![banner, overlay])
        .padding(0)
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .class(custom_button(|_, _| button::Style::new()))
        .on_press(on_press)
        .into()
}

pub fn hero_indicator<'a>(
    count: usize,
    active: usize,
    previous: usize,
    transition: f32,
    progress: f32,
    on_select: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let t = if transition < 0.5 { 2.0 * transition * transition } else { 1.0 - (2.0 - 2.0 * transition).powi(2) / 2.0 };
    let dots = (0..count).map(|i| {
        let width = match i {
            _ if i == active => DOT + (ACTIVE_DOT - DOT) * t,
            _ if i == previous => ACTIVE_DOT - (ACTIVE_DOT - DOT) * t,
            _ => DOT,
        };
        let fill = if i == active { DOT + (width - DOT) * progress } else { 0.0 };
        let bar = widget::container(widget::Space::new().width(Length::Fixed(fill)).height(Length::Fixed(DOT)))
            .class(theme::Container::custom(|theme| widget::container::Style {
                background: Some(Background::Color(theme.cosmic().accent_color().into())),
                border: Border { radius: (DOT / 2.0).into(), ..Default::default() },
                ..Default::default()
            }));
        let dot = widget::container(bar)
            .width(Length::Fixed(width))
            .height(Length::Fixed(DOT))
            .class(theme::Container::custom(|theme| {
                let cosmic = theme.cosmic();
                widget::container::Style {
                    background: Some(Background::Color(cosmic.secondary(theme.transparent).base.into())),
                    border: Border {
                        radius: (DOT / 2.0).into(),
                        width: 1.0,
                        color: Color { a: 0.08, ..cosmic.on_bg_color().into() },
                    },
                    ..Default::default()
                }
            }));
        if i == active {
            dot.into()
        } else {
            widget::button::custom(dot)
                .padding(0)
                .class(custom_button(|_, _| button::Style::new()))
                .on_press(on_select(i))
                .into()
        }
    });
    widget::container(widget::row::with_children(dots.collect::<Vec<_>>()).spacing(4))
        .padding(4)
        .class(theme::Container::custom(|theme| widget::container::Style {
            background: Some(Background::Color(Color { a: 0.75, ..theme.cosmic().primary(theme.transparent).base.into() })),
            border: Border { radius: (DOT / 2.0 + 4.0).into(), ..Default::default() },
            ..Default::default()
        }))
        .into()
}

pub fn story_banner<'a>(images: &Images, url: &str) -> Element<'a, Message> {
    let fade = widget::container(widget::Space::new().width(Length::Fill).height(Length::Fixed(100.0)))
        .width(Length::Fill)
        .class(theme::Container::custom(|theme| {
            let bg: Color = theme.cosmic().bg_color().into();
            widget::container::Style {
                background: Some(Background::Gradient(Gradient::Linear(
                    Linear::new(Radians(std::f32::consts::PI))
                        .add_stop(0.0, Color { a: 0.0, ..bg })
                        .add_stop(1.0, bg),
                ))),
                ..Default::default()
            }
        }));
    cosmic::iced::widget::stack![
        cover_image(images, url, Length::Fill, 280.0, 0.0),
        widget::container(fade).height(Length::Fixed(280.0)).align_bottom(Length::Fixed(280.0)),
    ]
    .into()
}
