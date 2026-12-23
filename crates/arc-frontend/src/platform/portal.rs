use cosmic::cosmic_theme::palette::Srgb;
use cosmic::cosmic_theme::ThemeBuilder;
use cosmic::dialog::ashpd::desktop::settings::{ColorScheme, Settings};
use cosmic::dialog::ashpd::desktop::Color;
use cosmic::iced::futures::{stream, SinkExt, Stream, StreamExt};
use cosmic::theme::ThemeType;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct Appearance {
    dark: bool,
    accent: Option<Color>,
}

enum Change {
    Dark(bool),
    Accent(Option<Color>),
}

fn accent(color: Color) -> Option<Color> {
    [color.red(), color.green(), color.blue()]
        .iter()
        .all(|v| (0.0..=1.0).contains(v))
        .then_some(color)
}

pub fn appearance() -> impl Stream<Item = Appearance> {
    cosmic::iced::stream::channel(4, async move |mut output| {
        if matches!(cosmic::theme::system_preference().theme_type, ThemeType::System { .. }) {
            return;
        }
        let Ok(settings) = Settings::new().await else {
            return;
        };
        let mut appearance = Appearance {
            dark: settings.color_scheme().await.is_ok_and(|s| s == ColorScheme::PreferDark),
            accent: settings.accent_color().await.ok().and_then(accent),
        };
        let _ = output.send(appearance).await;
        let (Ok(schemes), Ok(accents)) = (
            settings.receive_color_scheme_changed().await,
            settings.receive_accent_color_changed().await,
        ) else {
            return;
        };
        let mut changes = std::pin::pin!(stream::select(
            schemes.map(|s| Change::Dark(s == ColorScheme::PreferDark)),
            accents.map(|c| Change::Accent(accent(c))),
        ));
        while let Some(change) = changes.next().await {
            match change {
                Change::Dark(dark) => appearance.dark = dark,
                Change::Accent(accent) => appearance.accent = accent,
            }
            let _ = output.send(appearance).await;
        }
    })
}

// without a cosmic theme config libcosmic neither follows the portal nor keeps its accent, so the app
// builds the theme from the portal and pins prefer_dark so that libcosmic leaves it alone
pub fn theme(appearance: Appearance) -> cosmic::Theme {
    let mut builder = if appearance.dark { ThemeBuilder::dark() } else { ThemeBuilder::light() };
    if let Some(c) = appearance.accent {
        builder = builder.accent(Srgb::new(c.red() as f32, c.green() as f32, c.blue() as f32));
    }
    let mut theme = cosmic::Theme::system(Arc::new(builder.build()));
    theme.theme_type.prefer_dark(Some(appearance.dark));
    theme
}
