use crate::ui::*;
use crate::app::Seed;
use crate::services::blocks::DescBlock;

pub const SHOT_HEIGHT: f32 = 320.0;

pub fn screenshot<'a>(images: &Images, url: &str, width: f32, on_press: Message) -> Element<'a, Message> {
    let radius = cosmic::theme::active().cosmic().corner_radii.radius_s;
    let content: Element<'a, Message> = match images.get(url) {
        Some(Loaded::Raster { handle, .. }) => widget::button::custom(
            widget::image(handle.clone())
                .height(Length::Fixed(SHOT_HEIGHT))
                .content_fit(cosmic::iced::ContentFit::Contain)
                .border_radius(radius),
        )
        .padding(0)
        .class(theme::Button::Image)
        .on_press(on_press)
        .into(),
        Some(Loaded::Failed) => widget::icon::from_name("image-missing-symbolic").size(64).into(),
        _ => skeleton_block(Length::Fixed(SHOT_HEIGHT * 16.0 / 9.0), SHOT_HEIGHT, radius[0]),
    };
    widget::container(content)
        .center_x(Length::Fixed(width))
        .center_y(Length::Fixed(SHOT_HEIGHT))
        .into()
}

fn block_text(strong: bool) -> theme::Text {
    if strong {
        theme::Text::Default
    } else {
        theme::Text::Custom(|theme| cosmic::iced::widget::text::Style {
            color: Some(Color { a: 0.85, ..theme.cosmic().on_bg_color().into() }),
            ..Default::default()
        })
    }
}

pub fn desc_block<'a>(images: &Images, block: &'a DescBlock) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let font = if block.is_bold { cosmic::font::bold() } else { cosmic::font::default() };
    if block.is_image {
        let mut column = widget::column::with_capacity(2).spacing(spacing.space_xs).padding([spacing.space_xs, 0, 0, 0]);
        column = column.push(match images.get(&block.image_url) {
            Some(Loaded::Raster { handle, .. }) => Element::from(
                widget::image(handle.clone())
                    .width(Length::Fill)
                    .content_fit(cosmic::iced::ContentFit::Contain)
                    .border_radius([cosmic::theme::active().cosmic().corner_radii.radius_m[0]; 4]),
            ),
            Some(Loaded::Failed) => widget::Space::new().width(0).height(0).into(),
            _ => skeleton(Length::Fill, GRID * 14.0),
        });
        if !block.text.is_empty() {
            column = column.push(
                widget::text::caption(&block.text)
                    .class(muted_text())
                    .align_x(Alignment::Center)
                    .width(Length::Fill)
                    .wrapping(wrap_words()),
            );
        }
        return column.into();
    }
    if block.is_app {
        if block.app_name.is_empty() {
            return widget::Space::new().width(0).height(0).into();
        }
        let mut info = widget::column::with_capacity(2)
            .width(Length::Fill)
            .push(widget::text::heading(&block.app_name).ellipsize(one_line()));
        if !block.app_summary.is_empty() {
            info = info.push(widget::text::caption(single_paragraph(&block.app_summary)).class(muted_text()).ellipsize(lines(2)));
        }
        let content = widget::row::with_capacity(3)
            .spacing(spacing.space_m)
            .align_y(Alignment::Center)
            .push(icon_tile(images, &block.app_icon_url, 48.0))
            .push(info)
            .push(widget::icon::from_name("go-next-symbolic").size(16));
        let seed = Seed {
            app: AppRef { id: block.app_id.clone(), name: block.app_name.clone(), icon: block.app_icon_url.clone() },
            summary: block.app_summary.clone(),
            installed: false,
        };
        return card_button(content.into(), Message::OpenApp(seed));
    }
    if block.is_heading {
        return widget::text::title4(&block.text).wrapping(wrap_words()).into();
    }
    let text = widget::text::body(&block.text)
        .font(font)
        .class(block_text(block.is_bold && !block.is_list_item))
        .width(Length::Fill)
        .wrapping(wrap_words());
    if block.is_list_item {
        return widget::row::with_capacity(2)
            .spacing(spacing.space_xs)
            .padding([0, 0, 0, spacing.space_xs])
            .push(widget::text::body("•"))
            .push(text)
            .into();
    }
    text.into()
}

pub fn lightbox<'a>(
    images: &Images,
    url: &str,
    prev: Option<Message>,
    next: Option<Message>,
    close: Message,
) -> Element<'a, Message> {
    let spacing = cosmic::theme::spacing();
    let image: Element<'a, Message> = match images.get(url) {
        Some(Loaded::Raster { handle, .. }) => widget::image(handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(cosmic::iced::ContentFit::Contain)
            .border_radius([10.0; 4])
            .into(),
        _ => widget::progress_bar::indeterminate_circular().size(48.0).into(),
    };
    let arrow = |icon: &'static str, message: Option<Message>| -> Element<'a, Message> {
        match message {
            Some(message) => widget::button::icon(widget::icon::from_name(icon))
                .large()
                .class(theme::Button::Standard)
                .on_press(message)
                .into(),
            None => widget::Space::new().width(Length::Fixed(48.0)).into(),
        }
    };
    let row = widget::row::with_capacity(3)
        .spacing(spacing.space_m)
        .align_y(Alignment::Center)
        .push(arrow("go-previous-symbolic", prev))
        .push(widget::container(image).center(Length::Fill))
        .push(arrow("go-next-symbolic", next));
    let close_button = widget::button::icon(widget::icon::from_name("window-close-symbolic"))
        .class(theme::Button::Standard)
        .on_press(close.clone());
    let content = widget::column::with_capacity(2)
        .spacing(spacing.space_s)
        .push(widget::container(close_button).align_right(Length::Fill))
        .push(row);
    widget::mouse_area(
        widget::container(content)
            .padding(spacing.space_l)
            .width(Length::Fill)
            .height(Length::Fill)
            .class(theme::Container::custom(|_| widget::container::Style {
                background: Some(Background::Color(Color { a: 0.85, ..Color::BLACK })),
                ..Default::default()
            })),
    )
    .on_press(close)
    .into()
}
