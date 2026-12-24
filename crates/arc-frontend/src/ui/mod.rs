mod components;
mod widgets;

pub use components::*;
pub use widgets::drag::{drag, step as drag_step};

use crate::app::images::{Images, Loaded};
use crate::app::{AppRef, Message, Task};
use crate::app::transactions::Tx;
use crate::tr;
use cosmic::iced::widget::scrollable::AbsoluteOffset;
use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::widget::{self, button};
use cosmic::{theme, Element, Theme};

pub const GRID: f32 = 18.0;
pub const CONTENT_WIDTH: f32 = GRID * 70.0;
pub const DETAIL_WIDTH: f32 = GRID * 48.0;
pub const STORY_WIDTH: f32 = GRID * 40.0;
pub const SETTINGS_WIDTH: f32 = GRID * 44.0;
pub const DIALOG_PAGE_WIDTH: f32 = GRID * 30.0;
// pub const CATEGORIES_WIDTH: f32 = GRID * 41.0;
pub const APP_CARD_WIDTH: f32 = GRID * 10.0;
pub const APP_CARD_MIN_WIDTH: f32 = GRID * 12.0;
pub const GRID_CARD_MIN_WIDTH: f32 = GRID * 16.0;
pub const NAV_WIDTH: f32 = 280.0;
pub const PAGE_PADDING: f32 = 24.0;
pub const DARK_BANNER_LUMA: f32 = 140.0;
pub const ACTION_WIDTH: f32 = 112.0;
pub const PANEL_ACTION_WIDTH: f32 = 176.0;
pub const LINE_HEIGHT: f32 = 21.0;
pub const CAPTION_HEIGHT: f32 = 17.0;

pub fn page_scroll_id() -> widget::Id {
    widget::Id::new("page")
}

pub fn one_line() -> Ellipsize {
    Ellipsize::End(EllipsizeHeightLimit::Lines(1))
}

pub fn lines(count: usize) -> Ellipsize {
    Ellipsize::End(EllipsizeHeightLimit::Lines(count))
}

pub fn single_paragraph(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn wrap_words() -> cosmic::iced::widget::text::Wrapping {
    cosmic::iced::widget::text::Wrapping::WordOrGlyph
}

pub fn muted_text() -> theme::Text {
    theme::Text::Custom(|theme| cosmic::iced::widget::text::Style {
        color: Some(Color { a: 0.7, ..theme.cosmic().on_bg_color().into() }),
        ..Default::default()
    })
}

pub fn danger_text() -> theme::Text {
    theme::Text::Custom(|theme| cosmic::iced::widget::text::Style {
        color: Some(theme.cosmic().destructive_text_color().into()),
        ..Default::default()
    })
}

pub fn success_icon() -> theme::Svg {
    theme::Svg::Custom(std::rc::Rc::new(|theme| cosmic::iced::widget::svg::Style {
        color: Some(theme.cosmic().success_text_color().into()),
        ..Default::default()
    }))
}

pub fn colored_icon(color: Color) -> theme::Svg {
    theme::Svg::Custom(std::rc::Rc::new(move |_| cosmic::iced::widget::svg::Style {
        color: Some(color),
        ..Default::default()
    }))
}

pub fn parse_color(hex: &str) -> Color {
    hex.parse::<Color>().unwrap_or(Color::from_rgb(0.4, 0.4, 0.45))
}

pub fn custom_button(
    style: impl Fn(&Theme, ButtonState) -> button::Style + Clone + 'static,
) -> theme::Button {
    let active = style.clone();
    let disabled = style.clone();
    let hovered = style.clone();
    let pressed = style;
    theme::Button::Custom {
        active: Box::new(move |_, theme| active(theme, ButtonState::Active)),
        disabled: Box::new(move |theme| disabled(theme, ButtonState::Disabled)),
        hovered: Box::new(move |_, theme| hovered(theme, ButtonState::Hovered)),
        pressed: Box::new(move |_, theme| pressed(theme, ButtonState::Pressed)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Active,
    Disabled,
    Hovered,
    Pressed,
}

impl ButtonState {
    pub fn lifted(self) -> bool {
        matches!(self, ButtonState::Hovered | ButtonState::Pressed)
    }
}

pub fn card_style(theme: &Theme, state: ButtonState) -> button::Style {
    let cosmic = theme.cosmic();
    let component = &cosmic.background(theme.transparent).component;
    let background = match state {
        ButtonState::Hovered => Some(cosmic.primary(theme.transparent).base),
        ButtonState::Pressed => Some(component.base),
        _ => None,
    };
    button::Style {
        background: background.map(|color| Background::Color(color.into())),
        border_radius: cosmic.corner_radii.radius_m.into(),
        text_color: Some(component.on.into()),
        icon_color: Some(component.on.into()),
        ..button::Style::new()
    }
}

pub fn neutral_style(theme: &Theme, state: ButtonState) -> button::Style {
    let cosmic = theme.cosmic();
    let component = &cosmic.background(theme.transparent).component;
    let background = if state.lifted() { cosmic.secondary(theme.transparent).base } else { component.base };
    button::Style {
        background: Some(Background::Color(background.into())),
        border_radius: cosmic.corner_radii.radius_xl.into(),
        text_color: Some(component.on.into()),
        icon_color: Some(component.on.into()),
        ..button::Style::new()
    }
}

pub fn card_button<'a>(content: Element<'a, Message>, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::button::custom(content)
        .padding(spacing.space_s)
        .width(Length::Fill)
        .class(custom_button(card_style))
        .on_press(on_press)
        .into()
}

pub fn page<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    widget::scrollable(widget::container(content).center_x(Length::Fill))
        .id(page_scroll_id())
        .on_scroll(|viewport| Message::PageScrolled(viewport.absolute_offset().y))
        .height(Length::Fill)
        .into()
}

pub fn padded<'a>(content: Element<'a, Message>, bleed: bool) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let inset = if bleed { spacing.space_s } else { 0 };
    widget::container(
        widget::container(content)
            .width(Length::Fill)
            .max_width(CONTENT_WIDTH + 2.0 * f32::from(inset)),
    )
    .padding([0, spacing.space_l - inset])
    .center_x(Length::Fill)
    .into()
}

pub fn scroll_page_to(offset: f32) -> Task {
    cosmic::iced::widget::scrollable::scroll_to(page_scroll_id(), AbsoluteOffset { x: None, y: Some(offset) })
}

pub fn grid_columns<'a>(items: Vec<Element<'a, Message>>, columns: usize, spacing: u16) -> Element<'a, Message> {
    let columns = columns.max(1);
    let mut rows = widget::column::with_capacity(items.len().div_ceil(columns)).spacing(spacing);
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut row = widget::row::with_capacity(columns).spacing(spacing);
        for _ in 0..columns {
            row = match items.next() {
                Some(item) => row.push(widget::container(item).width(Length::FillPortion(1))),
                None => row.push(widget::Space::new().width(Length::FillPortion(1))),
            };
        }
        rows = rows.push(row);
    }
    rows.width(Length::Fill).into()
}

pub fn app_icon<'a>(images: &Images, url: &str, size: f32) -> Element<'a, Message> {
    let fallback = || {
        widget::icon::from_name("application-x-executable")
            .size(size as u16)
            .icon()
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into()
    };
    match images.get(url) {
        Some(Loaded::Raster { handle, .. }) => widget::image(handle.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(cosmic::iced::ContentFit::Contain)
            .into(),
        Some(Loaded::Vector(handle)) => widget::svg(handle.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into(),
        Some(Loaded::Failed) => fallback(),
        None if url.is_empty() => fallback(),
        None => widget::Space::new().width(Length::Fixed(size)).height(Length::Fixed(size)).into(),
    }
}

pub fn icon_tile<'a>(images: &Images, url: &str, size: f32) -> Element<'a, Message> {
    widget::container(app_icon(images, url, size))
        .padding(cosmic::theme::spacing().space_xxs)
        .class(theme::Container::custom(|theme| {
            let cosmic = theme.cosmic();
            widget::container::Style {
                background: Some(Background::Color(cosmic.secondary(theme.transparent).base.into())),
                border: Border { radius: cosmic.corner_radii.radius_s.into(), ..Default::default() },
                ..Default::default()
            }
        }))
        .into()
}

pub fn cover_image<'a>(images: &Images, url: &str, width: Length, height: f32, radius: f32) -> Element<'a, Message> {
    match images.get(url) {
        Some(Loaded::Raster { handle, .. }) => widget::image(handle.clone())
            .width(width)
            .height(Length::Fixed(height))
            .content_fit(cosmic::iced::ContentFit::Cover)
            .border_radius([radius; 4])
            .into(),
        _ => skeleton_block(width, height, radius),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonsMode {
    Install,
    Update,
}

pub fn item_buttons<'a>(
    app: &AppRef,
    installed: bool,
    busy: bool,
    mode: ButtonsMode,
    allow_remove: bool,
) -> Element<'a, Message> {
    use crate::app::transactions::Msg;
    let spacing = cosmic::theme::spacing();
    let mut row = widget::row::with_capacity(2)
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center);
    let action = |label: String, class: theme::Button, message: Msg| {
        wide_button(label, class, Length::Fixed(ACTION_WIDTH), Message::Tx(message))
    };
    if busy {
        return row
            .push(action(tr!("Cancel"), custom_button(neutral_style), Msg::CancelFor(app.id.clone())))
            .into();
    }
    match mode {
        ButtonsMode::Update => {
            row = row.push(action(tr!("Update"), theme::Button::Suggested, Msg::Update(app.clone())));
        }
        ButtonsMode::Install if installed => {
            if allow_remove {
                row = row.push(icon_tooltip_button(
                    "delete",
                    tr!("Remove"),
                    Some(Message::Tx(Msg::Remove(app.clone()))),
                ));
            }
            row = row.push(if crate::services::applets::contains(&app.id) {
                wide_button(
                    tr!("Add to panel"),
                    custom_button(neutral_style),
                    Length::Fixed(PANEL_ACTION_WIDTH),
                    Message::Tx(Msg::AddToPanel(app.id.clone())),
                )
            } else {
                action(tr!("Start"), custom_button(neutral_style), Msg::Launch(app.id.clone()))
            });
        }
        ButtonsMode::Install => {
            row = row.push(action(tr!("Install"), theme::Button::Suggested, Msg::RequestInstall(app.clone())));
        }
    }
    row.into()
}

pub fn wide_button<'a>(label: String, class: theme::Button, width: Length, on_press: Message) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::button::custom(
        widget::container(widget::text::body(label).ellipsize(one_line()))
            .center_x(Length::Fill)
            .center_y(Length::Fixed(spacing.space_l.into()))
            .padding([0, spacing.space_xs]),
    )
    .width(width)
    .padding(0)
    .class(class)
    .on_press(on_press)
    .into()
}

pub fn icon_tooltip_button<'a>(icon: &'static str, tooltip: String, on_press: Option<Message>) -> Element<'a, Message> {
    let mut button = widget::button::icon(widget::icon::from_name(icon));
    if let Some(message) = on_press {
        button = button.on_press(message);
    }
    widget::tooltip(button, widget::text(tooltip), widget::tooltip::Position::Bottom).into()
}

pub fn tx_progress<'a>(tx: &Tx) -> Element<'a, Message> {
    if tx.info.progress > 0.0 {
        widget::progress_bar::determinate_linear(tx.info.progress).into()
    } else {
        widget::progress_bar::indeterminate_linear().into()
    }
}

pub fn placeholder<'a>(
    icon: &'static str,
    text: String,
    action: Option<(String, String, Message)>,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let mut column = widget::column::with_capacity(4)
        .spacing(spacing.space_s)
        .align_x(Alignment::Center)
        .max_width(GRID * 30.0)
        .push(widget::icon::from_name(icon).size(64).icon().class(theme::Svg::Default))
        .push(widget::text::title3(text).align_x(Alignment::Center).wrapping(wrap_words()));
    if let Some((explanation, label, message)) = action {
        column = column
            .push(
                widget::text::body(explanation)
                    .class(muted_text())
                    .align_x(Alignment::Center)
                    .wrapping(wrap_words()),
            )
            .push(widget::button::standard(label).on_press(message));
    }
    widget::container(column).center(Length::Fill).into()
}

pub fn inline_message<'a>(text: String, action: Element<'a, Message>) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::container(
        widget::row::with_capacity(3)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(widget::icon::from_name("dialog-information-symbolic").size(20))
            .push(widget::text::body(text).width(Length::Fill).wrapping(wrap_words()))
            .push(action),
    )
    .padding(spacing.space_s)
    .class(theme::Container::custom(|theme| {
        let cosmic = theme.cosmic();
        let accent: Color = cosmic.accent_color().into();
        widget::container::Style {
            background: Some(Background::Color(Color { a: 0.12, ..accent })),
            border: Border {
                radius: cosmic.corner_radii.radius_m.into(),
                width: 1.0,
                color: Color { a: 0.35, ..accent },
            },
            ..Default::default()
        }
    }))
    .width(Length::Fill)
    .into()
}

pub fn warning_message<'a>(text: String) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    widget::container(
        widget::row::with_capacity(2)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(widget::icon::from_name("dialog-warning-symbolic").size(20))
            .push(widget::text::body(text).width(Length::Fill).wrapping(wrap_words())),
    )
    .padding(spacing.space_s)
    .class(theme::Container::custom(|theme| {
        let cosmic = theme.cosmic();
        let warning: Color = cosmic.warning_color().into();
        widget::container::Style {
            background: Some(Background::Color(Color { a: 0.12, ..warning })),
            border: Border {
                radius: cosmic.corner_radii.radius_m.into(),
                width: 1.0,
                color: Color { a: 0.4, ..warning },
            },
            ..Default::default()
        }
    }))
    .width(Length::Fill)
    .into()
}

pub fn section<'a>(title: String, actions: Option<Element<'a, Message>>, body: Element<'a, Message>) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let mut header = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(widget::text::title4(title))
        .push(widget::space::horizontal());
    if let Some(actions) = actions {
        header = header.push(actions);
    }
    widget::column::with_capacity(2)
        .spacing(spacing.space_s)
        .push(header)
        .push(body)
        .into()
}

pub fn list_row<'a>(
    images: &Images,
    icon: &str,
    size: f32,
    name: &'a str,
    subtitle: Option<String>,
    trailing: Element<'a, Message>,
    on_press: Message,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let mut info = widget::column::with_capacity(2)
        .width(Length::Fill)
        .push(widget::text::heading(name).ellipsize(one_line()));
    if let Some(subtitle) = subtitle {
        info = info.push(widget::text::caption(subtitle).class(muted_text()).ellipsize(one_line()));
    }
    let row = widget::row::with_capacity(3)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(icon_tile(images, icon, size))
        .push(info)
        .push(trailing);
    widget::button::custom(row)
        .padding([spacing.space_xxs, spacing.space_xs])
        .width(Length::Fill)
        .class(theme::Button::ListItem([0.0; 4]))
        .on_press(on_press)
        .into()
}

pub fn faded<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    widget::container(content)
        .class(theme::Container::custom(|theme| widget::container::Style {
            text_color: Some(Color { a: 0.7, ..theme.cosmic().on_bg_color().into() }),
            ..Default::default()
        }))
        .into()
}
