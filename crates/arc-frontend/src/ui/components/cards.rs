use crate::ui::*;
use crate::services::home::{Card, HeroItem};
use cosmic::iced::gradient::Linear;
use cosmic::iced::{Gradient, Radians};

pub fn app_card<'a>(images: &Images, card: &'a Card, busy: Option<&Tx>, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let app = AppRef { id: card.id.clone(), name: card.name.clone(), icon: card.icon_url.clone() };
    let controls = match busy {
        Some(tx) => tx_progress(tx),
        None => item_buttons(&app, card.installed, false, ButtonsMode::Install, false),
    };
    let column = widget::column::with_capacity(4)
        .spacing(spacing.space_xxs)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .push(installed_icon(images, &card.icon_url, 64.0, card.installed))
        .push(
            widget::text::heading(&card.name)
                .align_x(Alignment::Center)
                .width(Length::Fill)
                .height(Length::Fixed(LINE_HEIGHT))
                .ellipsize(one_line()),
        )
        .push(
            widget::text::caption(&card.summary)
                .class(muted_text())
                .align_x(Alignment::Center)
                .width(Length::Fill)
                .height(Length::Fixed(CAPTION_HEIGHT))
                .ellipsize(one_line()),
        )
        .push(widget::container(controls).center_x(Length::Fill).center_y(Length::Fixed(spacing.space_l.into())));
    widget::button::custom(column)
        .padding(spacing.space_s)
        .width(Length::Fixed(APP_CARD_WIDTH))
        .class(custom_button(card_style))
        .on_press(on_press)
        .into()
}

pub fn app_card_height() -> f32 {
    let spacing = cosmic::theme::spacing();
    let (xxs, s, l) = (spacing.space_xxs as f32, spacing.space_s as f32, spacing.space_l as f32);
    2.0 * s + 64.0 + 2.0 * xxs + 3.0 * xxs + LINE_HEIGHT + CAPTION_HEIGHT + l
}

pub fn grid_card_height() -> f32 {
    let xxs = cosmic::theme::spacing().space_xxs as f32;
    2.0 * xxs + 64.0 + 2.0 * xxs
}

fn installed_icon<'a>(images: &Images, url: &str, size: f32, installed: bool) -> Element<'a, Message> {
    let icon = icon_tile(images, url, size);
    if !installed {
        return icon;
    }
    let size = size + 2.0 * cosmic::theme::spacing().space_xxs as f32;
    cosmic::iced::widget::stack![
        icon,
        widget::container(
            widget::icon::from_name("checkmark-symbolic")
                .size(16)
                .icon()
                .class(success_icon()),
        )
        .width(Length::Fixed(size + 4.0))
        .height(Length::Fixed(size + 4.0))
        .align_right(Length::Fixed(size + 4.0))
        .align_bottom(Length::Fixed(size + 4.0)),
    ]
    .into()
}

pub fn grid_card<'a>(
    images: &Images,
    card: &Card,
    busy: Option<&Tx>,
    selection: Option<(bool, Message)>,
    allow_remove: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let app = AppRef { id: card.id.clone(), name: card.name.clone(), icon: card.icon_url.clone() };
    let mut controls = widget::row::with_capacity(2)
        .spacing(spacing.space_xs)
        .height(Length::Fixed(spacing.space_l.into()))
        .align_y(Alignment::Center);
    if let Some(tx) = busy {
        controls = controls.push(widget::container(tx_progress(tx)).width(Length::Fill));
    }
    if selection.is_none() {
        controls = controls.push(item_buttons(&app, card.installed, busy.is_some(), ButtonsMode::Install, allow_remove));
    } else if card.installed {
        controls = controls.push(
            widget::text::caption(tr!("Installed")).class(theme::Text::Custom(|theme| {
                cosmic::iced::widget::text::Style {
                    color: Some(theme.cosmic().success_text_color().into()),
                    ..Default::default()
                }
            })),
        );
    }
    let info = widget::column::with_capacity(4)
        .width(Length::Fill)
        .push(widget::text::heading(card.name.clone()).height(Length::Fixed(LINE_HEIGHT)).ellipsize(one_line()))
        .push(
            widget::text::body(single_paragraph(&card.summary))
                .height(Length::Fixed(LINE_HEIGHT))
                .ellipsize(one_line()),
        )
        .push(widget::Space::new().height(Length::Fixed(spacing.space_xxs.into())))
        .push(controls);
    let mut row = widget::row::with_capacity(3)
        .spacing(spacing.space_xs)
        .align_y(Alignment::Center);
    if let Some((selected, toggle)) = selection {
        let mut checkbox = widget::checkbox(selected);
        if !card.installed {
            checkbox = checkbox.on_toggle(move |_| toggle.clone());
        }
        row = row.push(checkbox);
    }
    row = row.push(installed_icon(images, &card.icon_url, 64.0, card.installed)).push(info);
    widget::button::custom(row)
        .padding([spacing.space_xxs, spacing.space_s])
        .width(Length::Fill)
        .class(custom_button(card_style))
        .on_press(on_press)
        .into()
}

// fn tinted(color: Color) -> impl Fn(&Theme, ButtonState) -> button::Style + Clone {
//     move |theme, state| {
//         let alpha = if state.lifted() { 0.92 } else { 1.0 };
//         button::Style {
//             background: Some(Background::Color(Color { a: alpha, ..color })),
//             border_radius: theme.cosmic().corner_radii.radius_m.into(),
//             text_color: Some(Color::WHITE),
//             icon_color: Some(Color::WHITE),
//             ..button::Style::new()
//         }
//     }
// }

// pub fn category_card<'a>(label: String, icon: &'a str, color: &str, on_press: Message) -> Element<'a, Message> {
//     let spacing = cosmic::theme::spacing();
//     let color = parse_color(color);
//     let content = widget::row::with_capacity(2)
//         .spacing(spacing.space_s)
//         .align_y(Alignment::Center)
//         .push(widget::icon::from_name(icon).size(32))
//         .push(widget::text::heading(label).ellipsize(one_line()));
//     widget::button::custom(content)
//         .padding(spacing.space_m)
//         .width(Length::Fill)
//         .height(Length::Fixed(GRID * 5.0))
//         .class(custom_button(tinted(color)))
//         .on_press(on_press)
//         .into()
// }

pub fn category_header<'a>(label: String, icon: &'a str, color: &str) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let color = parse_color(color);
    widget::container(
        widget::column::with_capacity(2)
            .spacing(spacing.space_xxs)
            .align_x(Alignment::Center)
            .push(widget::icon::from_name(icon).size(64).icon().class(colored_icon(Color::WHITE)))
            .push(widget::text::title1(label).class(theme::Text::Color(Color::WHITE))),
    )
    .center_x(Length::Fill)
    .center_y(Length::Fixed(GRID * 7.0))
    .class(theme::Container::custom(move |theme| widget::container::Style {
        background: Some(Background::Gradient(Gradient::Linear(
            Linear::new(Radians(std::f32::consts::PI))
                .add_stop(0.0, color)
                .add_stop(1.0, theme.cosmic().bg_color().into()),
        ))),
        ..Default::default()
    }))
    .into()
}

pub fn list_badge<'a>(icon: &'a str, color: &str) -> Element<'a, Message> {
    let color = parse_color(color);
    widget::container(widget::icon::from_name(icon).size(32).icon().class(colored_icon(Color::WHITE)))
        .padding(12)
        .class(theme::Container::custom(move |theme| widget::container::Style {
            background: Some(Background::Color(color)),
            border: Border { radius: theme.cosmic().corner_radii.radius_m.into(), ..Default::default() },
            ..Default::default()
        }))
        .into()
}

pub fn editorial_card<'a>(images: &Images, item: &'a HeroItem, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let dark = images.luma(&item.banner_url).is_none_or(|l| l < DARK_BANNER_LUMA);
    let fg = if dark { Color::WHITE } else { Color::BLACK };
    let mut text = widget::column::with_capacity(2)
        .spacing(2)
        .push(widget::text::heading(&item.title).class(theme::Text::Color(fg)).ellipsize(lines(2)));
    if !item.body.is_empty() {
        text = text.push(
            widget::text::caption(&item.body)
                .class(theme::Text::Color(Color { a: 0.85, ..fg }))
                .ellipsize(lines(2)),
        );
    }
    let overlay = widget::container(text)
        .padding(spacing.space_s)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_bottom(Length::Fill)
        .class(theme::Container::custom(move |_| widget::container::Style {
            background: Some(Background::Gradient(Gradient::Linear(
                Linear::new(Radians(std::f32::consts::PI))
                    .add_stop(0.3, Color { a: 0.0, ..invert(fg) })
                    .add_stop(1.0, Color { a: 0.55, ..invert(fg) }),
            ))),
            ..Default::default()
        }));
    let banner = cover_image(images, &item.banner_url, Length::Fixed(220.0), 150.0, 12.0);
    widget::button::custom(cosmic::iced::widget::stack![banner, overlay])
        .padding(0)
        .width(Length::Fixed(220.0))
        .height(Length::Fixed(150.0))
        .class(theme::Button::Image)
        .on_press(on_press)
        .into()
}

pub fn invert(color: Color) -> Color {
    if color == Color::WHITE {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

pub fn card_carousel<'a>(id: widget::Id, items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    drag(
        widget::scrollable(widget::row::with_children(items).spacing(cosmic::theme::spacing().space_s))
            .direction(cosmic::iced::widget::scrollable::Direction::Horizontal(
                cosmic::iced::widget::scrollable::Scrollbar::hidden(),
            ))
            .width(Length::Fill),
    )
    .id(id)
    .into()
}

pub fn carousel_arrows<'a>(on_step: impl Fn(bool) -> Message) -> Element<'a, Message> {
    widget::row::with_capacity(2)
        .spacing(cosmic::theme::spacing().space_xxs)
        .push(
            widget::button::icon(widget::icon::from_name("go-previous-symbolic"))
                .extra_small()
                .on_press(on_step(false)),
        )
        .push(
            widget::button::icon(widget::icon::from_name("go-next-symbolic"))
                .extra_small()
                .on_press(on_step(true)),
        )
        .into()
}

pub fn link_row<'a>(text: &'a str, external: bool, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let mut row = widget::row::with_capacity(2)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(widget::text::body(text).width(Length::Fill).wrapping(wrap_words()));
    if external {
        row = row.push(widget::icon::from_name("link-symbolic").size(16));
    }
    widget::button::custom(row)
        .padding([spacing.space_xs, spacing.space_s])
        .width(Length::Fill)
        .class(theme::Button::ListItem([0.0; 4]))
        .on_press(on_press)
        .into()
}
