use crate::ui::*;

const ITEM_HEIGHT: f32 = 36.0;

fn nav_style(selected: bool) -> impl Fn(&Theme, ButtonState) -> button::Style + Clone {
    move |theme, state| {
        let cosmic = theme.cosmic();
        let component = &cosmic.primary(theme.transparent).component;
        let background = match state {
            ButtonState::Pressed => Some(component.pressed),
            ButtonState::Hovered => Some(component.hover),
            _ if selected => Some(component.selected),
            _ => None,
        };
        let text = if selected { component.selected_text } else { component.on };
        button::Style {
            background: background.map(|c| Background::Color(c.into())),
            border_radius: cosmic.corner_radii.radius_m.into(),
            text_color: Some(text.into()),
            icon_color: Some(text.into()),
            ..button::Style::new()
        }
    }
}

fn nav_button<'a>(
    leading: Element<'a, Message>,
    label: String,
    trailing: Option<Element<'a, Message>>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let mut row = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .push(leading)
        .push(widget::text::body(label).width(Length::Fill).ellipsize(one_line()));
    if let Some(trailing) = trailing {
        row = row.push(trailing);
    }
    widget::button::custom(row)
        .padding([0, spacing.space_s])
        .width(Length::Fill)
        .height(Length::Fixed(ITEM_HEIGHT))
        .class(custom_button(nav_style(selected)))
        .on_press(on_press)
        .into()
}

fn badge<'a>(count: usize, active: bool) -> Element<'a, Message> {
    let text = if count > 99 { "99+".to_string() } else { count.to_string() };
    widget::container(
        widget::text::caption(text).class(theme::Text::Color(Color::WHITE)).align_x(Alignment::Center),
    )
    .padding([0, 6])
    .height(Length::Fixed(18.0))
    .center_y(Length::Fixed(18.0))
    .class(theme::Container::custom(move |theme| {
        let cosmic = theme.cosmic();
        let color = if active { cosmic.accent.base } else { cosmic.destructive.base };
        widget::container::Style {
            background: Some(Background::Color(color.into())),
            border: Border { radius: 9.0.into(), ..Default::default() },
            ..Default::default()
        }
    }))
    .into()
}

pub fn nav_item<'a>(
    icon: &'static str,
    label: String,
    badge_count: Option<(usize, bool)>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    nav_button(
        widget::icon::from_name(icon).size(16).into(),
        label,
        badge_count.map(|(count, active)| badge(count, active)),
        selected,
        on_press,
    )
}

pub fn nav_list_item<'a>(
    icon: &str,
    color: &str,
    label: String,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let color = parse_color(color);
    let leading = widget::container(widget::icon::from_name(icon.to_string()).size(14).icon().class(colored_icon(Color::WHITE)))
        .center(Length::Fixed(22.0))
        .class(theme::Container::custom(move |theme| widget::container::Style {
            background: Some(Background::Color(color)),
            border: Border { radius: theme.cosmic().corner_radii.radius_s.into(), ..Default::default() },
            ..Default::default()
        }));
    nav_button(leading.into(), label, None, selected, on_press)
}

pub fn nav_divider<'a>() -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::container(widget::divider::horizontal::default())
        .padding([spacing.space_xxs, spacing.space_s])
        .into()
}

pub fn nav_bar<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::container(
        widget::scrollable(
            widget::column::with_children(items)
                .spacing(spacing.space_xxs)
                .padding(spacing.space_xxs),
        )
        .class(theme::iced::Scrollable::Minimal)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .class(theme::Container::custom(widget::nav_bar::nav_bar_style))
    .into()
}
