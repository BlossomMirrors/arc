use crate::app::detail::{DetailData, Extension};
use crate::app::nav::{FileLink, FlatpakrefLink, RepoLink};
use crate::app::settings::Msg as SettingsMsg;
use crate::app::transactions::Msg as TxMsg;
use crate::app::{App, AppRef, Message, Page, Seed, Task};
use crate::runtime;
use crate::services::deeplink::{self, LaunchIntent};
use crate::tr;
use crate::ui;
use cosmic::iced::Length;
use cosmic::widget;
use cosmic::{theme, Element};
use std::time::Duration;

const DETAIL_WAIT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub enum Resolved {
    Detail(String, Option<Box<(DetailData, Vec<Extension>)>>),
    List(String),
    Page(Page),
}

async fn canonical_pkg_id(pkg_id: String) -> String {
    let Some(proxy) = runtime::proxy().await else {
        return pkg_id;
    };
    if let Ok(installed) = proxy.installed_packages().await {
        if let Some(p) = installed.into_iter().find(|p| p.id.eq_ignore_ascii_case(&pkg_id)) {
            return p.id;
        }
    }
    if let Ok(found) = proxy.search_packages(&pkg_id).await {
        if let Some(p) = found.into_iter().find(|p| p.id.eq_ignore_ascii_case(&pkg_id)) {
            return p.id;
        }
    }
    pkg_id
}

async fn find_flatpak_alternative(pkg_name: &str) -> Option<(String, String)> {
    let proxy = runtime::proxy().await?;
    let pkgs = proxy.search_packages(pkg_name).await.ok()?;
    pkgs.into_iter()
        .find(|p| p.provider == libarc::Provider::Flatpak)
        .map(|p| (p.id, p.name))
}

async fn catalog_id_for_ref(app_id: &str, repo_url: &str) -> Option<String> {
    let proxy = runtime::proxy().await?;
    let repo_url = repo_url.trim_end_matches('/');
    let known = proxy
        .remotes()
        .await
        .ok()?
        .iter()
        .any(|r| r.url.trim_end_matches('/') == repo_url);
    if !known {
        return None;
    }
    proxy.app_info(app_id).await.ok()?.map(|pkg| pkg.id)
}

async fn warm(pkg_id: &str) -> Option<Box<(DetailData, Vec<Extension>)>> {
    tokio::time::timeout(DETAIL_WAIT, crate::app::detail::warm_data(pkg_id.to_string()))
        .await
        .ok()
        .flatten()
        .map(Box::new)
}

pub fn resolve(intent: LaunchIntent) -> Task {
    cosmic::task::future(async move {
        let resolved = match intent {
            LaunchIntent::Detail { pkg_id } => {
                let pkg_id = canonical_pkg_id(pkg_id).await;
                let warmed = warm(&pkg_id).await;
                Resolved::Detail(pkg_id, warmed)
            }
            LaunchIntent::List { slug } => Resolved::List(slug),
            LaunchIntent::InstallFlatpakref { source, is_local_file } => {
                let content = if is_local_file {
                    tokio::fs::read_to_string(&source).await.unwrap_or_default()
                } else {
                    let request = reqwest::Client::new()
                        .get(&source)
                        .timeout(Duration::from_secs(15))
                        .send()
                        .await;
                    match request {
                        Ok(r) => r.text().await.unwrap_or_default(),
                        Err(_) => String::new(),
                    }
                };
                let (title, app_id, repo_url) = deeplink::parse_flatpakref(&content);
                match catalog_id_for_ref(&app_id, &repo_url).await {
                    Some(id) => {
                        let warmed = warm(&id).await;
                        Resolved::Detail(id, warmed)
                    }
                    None => Resolved::Page(Page::Flatpakref(FlatpakrefLink {
                        title,
                        source: if is_local_file { format!("file://{source}") } else { source },
                    })),
                }
            }
            LaunchIntent::AddRepo { content } => {
                let (title, url) = deeplink::parse_flatpakrepo(&content);
                Resolved::Page(Page::AddRepo(RepoLink { title, url, content }))
            }
            LaunchIntent::InstallFile { path, file_name, pkg_name, is_appimage, is_bundle } => {
                let flatpak_alt = if !is_appimage && !is_bundle {
                    find_flatpak_alternative(&pkg_name).await
                } else {
                    None
                };
                Resolved::Page(Page::InstallFile(FileLink {
                    path,
                    file_name,
                    pkg_name,
                    is_appimage,
                    is_bundle,
                    flatpak_alt,
                }))
            }
        };
        Message::IntentResolved(resolved)
    })
}

impl App {
    pub(crate) fn apply_intent(&mut self, resolved: Resolved) -> Task {
        match resolved {
            Resolved::Detail(id, warmed) => {
                if let Some(warmed) = warmed {
                    let (data, extensions) = *warmed;
                    self.prefetch_ready(id.clone(), data, extensions);
                }
                self.open_app(Seed::id(&id))
            }
            Resolved::List(slug) => self.navigate(Page::List(slug)),
            Resolved::Page(page) => self.navigate(page),
        }
    }

    fn link_page<'a>(
        &'a self,
        icon: &'static str,
        title: String,
        description: String,
        warning: Option<String>,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let mut column = widget::column::with_capacity(5)
            .spacing(spacing.space_m)
            .padding(spacing.space_l)
            .max_width(ui::DIALOG_PAGE_WIDTH)
            .align_x(cosmic::iced::Alignment::Center)
            .push(widget::icon::from_name(icon).size(96))
            .push(widget::text::title2(title).wrapping(ui::wrap_words()));
        if !description.is_empty() {
            column = column.push(
                widget::text::body(description)
                    .class(ui::muted_text())
                    .wrapping(ui::wrap_words()),
            );
        }
        if let Some(warning) = warning.filter(|_| self.settings.settings.show_security_warnings) {
            column = column.push(ui::warning_message(warning));
        }
        column = column.push(content);
        ui::page(widget::container(column).center(Length::Fill).into())
    }

    pub(crate) fn view_flatpakref(&self, link: &FlatpakrefLink) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let buttons = widget::row::with_capacity(2)
            .spacing(spacing.space_s)
            .push(widget::button::standard(tr!("Cancel")).on_press(Message::Navigate(Page::Home)))
            .push(widget::button::suggested(tr!("Install")).on_press(Message::Batch(vec![
                Message::Tx(TxMsg::InstallFlatpakref {
                    source: link.source.clone(),
                    name: link.title.clone(),
                }),
                Message::Navigate(Page::Downloads),
            ])));
        self.link_page(
            "folder-download-symbolic",
            link.title.clone(),
            tr!("This app comes from a third-party source outside your configured repositories."),
            Some(tr!(
                "Third-party software has broad access to system resources and may pose a security risk. Only install files from sources you trust."
            )),
            buttons.into(),
        )
    }

    pub(crate) fn view_add_repo(&self, link: &RepoLink) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let buttons = widget::row::with_capacity(2)
            .spacing(spacing.space_s)
            .push(widget::button::standard(tr!("Cancel")).on_press(Message::Navigate(Page::Settings)))
            .push(
                widget::button::suggested(tr!("Add Repository"))
                    .on_press(Message::Settings(SettingsMsg::AddFlatpakrepo(link.content.clone()))),
            );
        self.link_page(
            "folder-remote-symbolic",
            link.title.clone(),
            link.url.clone(),
            Some(tr!(
                "Adding a third-party repository gives it the ability to distribute software to your system. Only add repositories from sources you trust."
            )),
            buttons.into(),
        )
    }

    pub(crate) fn view_install_file(&self, link: &FileLink) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let then_downloads = |m: Message| Message::Batch(vec![m, Message::Navigate(Page::Downloads)]);
        let mut buttons = widget::column::with_capacity(4)
            .spacing(spacing.space_xs)
            .width(Length::Fill);
        let file_app = AppRef { id: link.path.clone(), name: link.file_name.clone(), icon: String::new() };
        if link.is_appimage {
            buttons = buttons.push(ui::wide_button(
                tr!("Install AppImage"),
                theme::Button::Suggested,
                Length::Fill,
                then_downloads(Message::Tx(TxMsg::Install(file_app.clone()))),
            ));
        }
        if link.is_bundle {
            buttons = buttons.push(ui::wide_button(
                tr!("Install Flatpak Bundle"),
                theme::Button::Suggested,
                Length::Fill,
                then_downloads(Message::Tx(TxMsg::InstallBundle {
                    path: link.path.clone(),
                    name: link.file_name.clone(),
                })),
            ));
        }
        if !link.is_appimage && !link.is_bundle {
            let distrobox = AppRef { id: link.path.clone(), name: link.pkg_name.clone(), icon: String::new() };
            let message = then_downloads(Message::Tx(TxMsg::Install(distrobox)));
            let class = if link.flatpak_alt.is_some() { theme::Button::Standard } else { theme::Button::Suggested };
            buttons = buttons.push(ui::wide_button(tr!("Install via Distrobox"), class, Length::Fill, message));
        }
        if let Some((id, _)) = &link.flatpak_alt {
            buttons = buttons.push(ui::wide_button(
                tr!("Install Flatpak Instead"),
                theme::Button::Suggested,
                Length::Fill,
                Message::OpenApp(Seed::id(id)),
            ));
        }
        buttons = buttons.push(ui::wide_button(tr!("Cancel"), theme::Button::Standard, Length::Fill, Message::Navigate(Page::Home)));
        let description = link
            .flatpak_alt
            .as_ref()
            .map(|(_, name)| tr!("A Flatpak version of this app is also available: %1", name))
            .unwrap_or_default();
        self.link_page(
            "package-x-generic-symbolic",
            link.file_name.clone(),
            description,
            Some(tr!(
                "Third-party software has broad access to system resources and may pose a security risk. Only install files from sources you trust."
            )),
            buttons.into(),
        )
    }
}
