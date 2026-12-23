use crate::app::{App, AppRef, Message, Page, Seed, Task};
use crate::runtime;
use crate::services::blocks::{html_to_blocks, DescBlock};
use crate::services::home::Category;
use crate::tr;
use crate::ui;
use cosmic::iced::widget::scrollable::{Direction, Scrollbar};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self};
use cosmic::Element;
use std::time::{Duration, Instant};

pub const SHOT_WIDTH: u32 = 896;
const PREFETCH_FRESH: Duration = Duration::from_secs(60);
const HOVER_DELAY: Duration = Duration::from_millis(200);
const COLLAPSED_CHARS: usize = 600;

#[derive(Debug, Clone, Default)]
pub struct DetailData {
    pub remote: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub icon_url: String,
    pub developer: String,
    pub verified: bool,
    pub project_urls: std::collections::HashMap<String, String>,
    pub content_rating: String,
    pub version: String,
    pub license: String,
    pub eula_url: String,
    pub installed: bool,
    pub screenshots: Vec<String>,
    pub full_screenshots: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub installed: bool,
}

pub struct Detail {
    pub id: String,
    pub data: DetailData,
    pub blocks: Vec<DescBlock>,
    pub installed: bool,
    pub extensions: Vec<Extension>,
    pub loading: bool,
    pub refining: bool,
    pub expanded: bool,
    pub addons_expanded: bool,
    pub shot: usize,
}

impl Detail {
    fn new(seed: &Seed) -> Self {
        let seeded = !seed.app.name.is_empty();
        Self {
            id: seed.app.id.clone(),
            data: DetailData {
                name: seed.app.name.clone(),
                summary: seed.summary.clone(),
                icon_url: seed.app.icon.clone(),
                installed: seed.installed,
                ..Default::default()
            },
            blocks: Vec::new(),
            installed: seed.installed,
            extensions: Vec::new(),
            loading: !seeded,
            refining: seeded,
            expanded: false,
            addons_expanded: false,
            shot: 0,
        }
    }

    fn apply(&mut self, mut data: DetailData) {
        let found = !data.name.is_empty() || !data.description.is_empty();
        if found {
            if data.name.is_empty() {
                data.name = std::mem::take(&mut self.data.name);
            }
            self.blocks = html_to_blocks(&data.description);
            self.installed = data.installed;
            self.data = data;
        }
        self.loading = false;
        self.refining = false;
    }

    fn app(&self) -> AppRef {
        AppRef {
            id: self.id.clone(),
            name: self.data.name.clone(),
            icon: self.data.icon_url.clone(),
        }
    }
}

pub struct Prefetched {
    id: String,
    data: DetailData,
    extensions: Vec<Extension>,
    at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hover {
    App(String),
    Category(Category),
}

#[derive(Default)]
pub struct Prefetch {
    hovered: Option<Hover>,
    in_flight: Option<String>,
    ready: Option<Prefetched>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(String, Option<Box<DetailData>>),
    Extensions(String, Vec<Extension>),
    Leftover(Vec<String>),
    DeleteLeftover(String),
    LeftoverDeleted,
    ReadMore(String),
    AddonsMore(String),
    Shot(String, usize),
    Lightbox(Option<usize>),
    Hover(Option<Hover>),
    HoverElapsed(Hover),
    Prefetched(String, Option<Box<DetailData>>, Vec<Extension>),
}

fn wrap(m: Msg) -> Message {
    Message::Detail(m)
}

async fn build(proxy: &libarc::ArcDaemonProxy<'static>, pkg_id: &str) -> DetailData {
    let (info, meta) = tokio::join!(
        runtime::call("app info", proxy.app_info(pkg_id)),
        runtime::call("metadata", proxy.app_metadata(pkg_id)),
    );
    let package = info.ok().flatten();
    let meta = meta.unwrap_or_default();
    let screenshots = if meta.screenshots.is_empty() {
        package
            .as_ref()
            .map(|p| p.screenshots.clone())
            .unwrap_or_default()
    } else {
        meta.screenshots.clone()
    };
    let mut shown = screenshots.clone();
    crate::services::images::resolve_urls(
        Some(proxy),
        shown.iter_mut().collect(),
        libarc::ImageKind::Image,
        SHOT_WIDTH,
    )
    .await;
    let id = pkg_id.to_string();
    let raw_icon = package.as_ref().and_then(|p| p.icon_url.clone());
    let mut icon_url = tokio::task::spawn_blocking(move || {
        crate::services::icons::resolve(&id, raw_icon.as_deref())
    })
    .await
    .unwrap_or_default();
    crate::services::images::resolve_urls(
        Some(proxy),
        vec![&mut icon_url],
        libarc::ImageKind::Icon,
        0,
    )
    .await;
    let summary = if meta.summary.is_empty() {
        package
            .as_ref()
            .map(|p| p.description.clone())
            .unwrap_or_default()
    } else {
        meta.summary
    };
    DetailData {
        remote: package
            .as_ref()
            .and_then(|p| p.remote.clone())
            .unwrap_or_default(),
        name: package.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
        summary,
        description: meta.description,
        icon_url,
        developer: meta.developer_name.unwrap_or_default(),
        verified: meta.verified,
        project_urls: meta.project_urls,
        content_rating: meta.content_rating,
        version: package
            .as_ref()
            .map(|p| p.version.clone())
            .unwrap_or_default(),
        license: meta.license.unwrap_or_default(),
        eula_url: meta.eula_url.unwrap_or_default(),
        installed: package.as_ref().is_some_and(|p| p.installed),
        screenshots: shown,
        full_screenshots: screenshots,
    }
}

async fn extensions(proxy: &libarc::ArcDaemonProxy<'static>, pkg_id: &str) -> Vec<Extension> {
    runtime::call("extensions", proxy.extensions(pkg_id))
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|p| Extension {
            id: p.id,
            name: p.name,
            summary: p.description,
            installed: p.installed,
        })
        .collect()
}

fn fetch(pkg_id: String) -> Task {
    let ext_id = pkg_id.clone();
    let detail = cosmic::task::future(async move {
        let data = match runtime::proxy().await {
            Some(proxy) => Some(Box::new(build(&proxy, &pkg_id).await)),
            None => None,
        };
        wrap(Msg::Loaded(pkg_id, data))
    });
    let ext = cosmic::task::future(async move {
        let list = match runtime::proxy().await {
            Some(proxy) => extensions(&proxy, &ext_id).await,
            None => Vec::new(),
        };
        wrap(Msg::Extensions(ext_id, list))
    });
    Task::batch([detail, ext])
}

pub async fn warm_data(pkg_id: String) -> Option<(DetailData, Vec<Extension>)> {
    let proxy = runtime::proxy().await?;
    Some(tokio::join!(
        build(&proxy, &pkg_id),
        extensions(&proxy, &pkg_id)
    ))
}

fn warm(pkg_id: String) -> Task {
    cosmic::task::future(async move {
        match warm_data(pkg_id.clone()).await {
            Some((data, ext)) => wrap(Msg::Prefetched(pkg_id, Some(Box::new(data)), ext)),
            None => wrap(Msg::Prefetched(pkg_id, None, Vec::new())),
        }
    })
}

fn check_leftover() -> Task {
    cosmic::task::future(async move {
        let Some(proxy) = runtime::proxy().await else {
            return Message::None;
        };
        let Ok(json) = proxy.list_leftover_data().await else {
            return Message::None;
        };
        let ids = serde_json::from_str::<Vec<serde_json::Value>>(&json)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        wrap(Msg::Leftover(ids))
    })
}

// frontpage apps are the most opened ones so their first screenshots are fetched once per session in the background
pub fn prefetch_first_shots(ids: Vec<String>) {
    use futures_util::StreamExt;
    if ids.is_empty() {
        return;
    }
    runtime::spawn(async move {
        let Some(proxy) = runtime::proxy().await else {
            return;
        };
        let mut firsts: Vec<String> = futures_util::stream::iter(ids)
            .map(|id| {
                let proxy = proxy.clone();
                async move {
                    runtime::call("metadata", proxy.app_metadata(&id))
                        .await
                        .ok()?
                        .screenshots
                        .into_iter()
                        .next()
                }
            })
            .buffer_unordered(4)
            .filter_map(|first| async move { first })
            .collect()
            .await;
        crate::services::images::resolve_urls(
            Some(&proxy),
            firsts.iter_mut().collect(),
            libarc::ImageKind::Image,
            SHOT_WIDTH,
        )
        .await;
    });
}

fn detail_images(data: &DetailData) -> Vec<String> {
    std::iter::once(data.icon_url.clone())
        .chain(data.screenshots.iter().cloned())
        .collect()
}

impl App {
    pub(crate) fn open_app(&mut self, seed: Seed) -> Task {
        let id = seed.app.id.clone();
        if id.is_empty() {
            return Task::none();
        }
        let mut detail = Detail::new(&seed);
        let prefetched = self
            .prefetch
            .ready
            .take_if(|p| p.id == id && p.at.elapsed() < PREFETCH_FRESH);
        let mut tasks = vec![check_leftover()];
        match prefetched {
            Some(p) if !p.data.name.is_empty() || !p.data.description.is_empty() => {
                detail.apply(p.data);
                detail.extensions = p.extensions;
            }
            _ if self.prefetch.in_flight.as_deref() == Some(id.as_str()) => {}
            _ => tasks.push(fetch(id.clone())),
        }
        tasks.push(self.images.request(detail_images(&detail.data)));
        self.details.insert(id.clone(), detail);
        tasks.push(self.navigate(Page::Detail(id)));
        Task::batch(tasks)
    }

    pub(crate) fn prefetch_ready(
        &mut self,
        id: String,
        data: DetailData,
        extensions: Vec<Extension>,
    ) {
        self.prefetch.ready = Some(Prefetched {
            id,
            data,
            extensions,
            at: Instant::now(),
        });
    }

    pub(crate) fn refresh_detail(&mut self) -> Task {
        self.prefetch.ready = None;
        match self.nav.current() {
            Page::Detail(id) => fetch(id.clone()),
            _ => Task::none(),
        }
    }

    pub(crate) fn refresh_extensions(&mut self) -> Task {
        let Page::Detail(id) = self.nav.current() else {
            return Task::none();
        };
        let id = id.clone();
        cosmic::task::future(async move {
            let list = match runtime::proxy().await {
                Some(proxy) => extensions(&proxy, &id).await,
                None => Vec::new(),
            };
            wrap(Msg::Extensions(id, list))
        })
    }

    pub(crate) fn update_detail(&mut self, m: Msg) -> Task {
        match m {
            Msg::Loaded(id, data) => {
                let Some(detail) = self.details.get_mut(&id) else {
                    return Task::none();
                };
                match data {
                    Some(data) => {
                        let urls = detail_images(&data);
                        detail.apply(*data);
                        self.images.request(urls)
                    }
                    None => {
                        detail.loading = false;
                        detail.refining = false;
                        Task::none()
                    }
                }
            }
            Msg::Extensions(id, list) => {
                if let Some(detail) = self.details.get_mut(&id) {
                    detail.extensions = list;
                }
                Task::none()
            }
            Msg::Leftover(ids) => {
                self.leftover = ids;
                Task::none()
            }
            Msg::DeleteLeftover(id) => {
                self.leftover_busy = true;
                cosmic::task::future(async move {
                    if let Some(proxy) = runtime::proxy().await {
                        let _ = proxy.delete_leftover_data(vec![id]).await;
                    }
                    wrap(Msg::LeftoverDeleted)
                })
            }
            Msg::LeftoverDeleted => {
                self.leftover_busy = false;
                check_leftover()
            }
            Msg::ReadMore(id) => {
                if let Some(detail) = self.details.get_mut(&id) {
                    detail.expanded = true;
                }
                Task::none()
            }
            Msg::AddonsMore(id) => {
                if let Some(detail) = self.details.get_mut(&id) {
                    detail.addons_expanded = true;
                }
                Task::none()
            }
            Msg::Shot(id, index) => {
                if let Some(detail) = self.details.get_mut(&id) {
                    detail.shot = index;
                }
                Task::none()
            }
            Msg::Lightbox(index) => {
                self.lightbox = index;
                let Some(index) = index else {
                    return Task::none();
                };
                let url = match self.nav.current() {
                    Page::Detail(id) => self
                        .details
                        .get(id)
                        .and_then(|d| d.data.full_screenshots.get(index).cloned()),
                    _ => None,
                };
                self.images.request(url)
            }
            Msg::Hover(hover) => {
                self.prefetch.hovered = hover.clone();
                let Some(hover) = hover else {
                    return Task::none();
                };
                cosmic::task::future(async move {
                    tokio::time::sleep(HOVER_DELAY).await;
                    wrap(Msg::HoverElapsed(hover))
                })
            }
            Msg::HoverElapsed(hover) => {
                if self.prefetch.hovered.as_ref() != Some(&hover) {
                    return Task::none();
                }
                let id = match hover {
                    Hover::App(id) => id,
                    Hover::Category(category) => return self.prefetch_category(category),
                };
                let fresh = self
                    .prefetch
                    .ready
                    .as_ref()
                    .is_some_and(|p| p.id == id && p.at.elapsed() < PREFETCH_FRESH);
                if fresh || self.prefetch.in_flight.is_some() || self.details.contains_key(&id) {
                    return Task::none();
                }
                self.prefetch.in_flight = Some(id.clone());
                warm(id)
            }
            Msg::Prefetched(id, data, extensions) => {
                if self.prefetch.in_flight.as_deref() == Some(id.as_str()) {
                    self.prefetch.in_flight = None;
                }
                let waiting = self
                    .details
                    .get(&id)
                    .is_some_and(|d| d.loading || d.refining);
                match data {
                    Some(data) if waiting => {
                        let urls = detail_images(&data);
                        if let Some(detail) = self.details.get_mut(&id) {
                            detail.apply(*data);
                            detail.extensions = extensions;
                        }
                        self.images.request(urls)
                    }
                    Some(data) => {
                        let urls = detail_images(&data);
                        self.prefetch.ready = Some(Prefetched {
                            id,
                            data: *data,
                            extensions,
                            at: Instant::now(),
                        });
                        self.images.request(urls)
                    }
                    None if waiting => fetch(id),
                    None => Task::none(),
                }
            }
        }
    }

    pub(crate) fn prefetching<'a>(
        &self,
        element: Element<'a, Message>,
        hover: Hover,
    ) -> Element<'a, Message> {
        widget::mouse_area(element)
            .on_enter(wrap(Msg::Hover(Some(hover))))
            .on_exit(wrap(Msg::Hover(None)))
            .into()
    }

    pub(crate) fn desc_block<'a>(&self, block: &'a DescBlock) -> Element<'a, Message> {
        let element = ui::desc_block(&self.images, block);
        if block.is_app && !block.app_name.is_empty() {
            self.prefetching(element, Hover::App(block.app_id.clone()))
        } else {
            element
        }
    }

    pub(crate) fn view_detail(&self, id: &str) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let Some(detail) = self.details.get(id) else {
            return ui::conveyor_loader(self.anim_phase());
        };
        let mut column = widget::column::with_capacity(12)
            .spacing(spacing.space_m)
            .padding([
                spacing.space_m,
                spacing.space_l,
                spacing.space_xl,
                spacing.space_l,
            ])
            .max_width(ui::DETAIL_WIDTH);

        if detail.loading {
            column = column.push(ui::detail_skeleton());
            return ui::page(column.into());
        }

        let busy = self.tx.active_for(&detail.id);
        column = column
            .push(self.app_header(detail, busy.is_some()))
            .push(widget::divider::horizontal::default());

        if !detail.installed && self.leftover.iter().any(|l| *l == detail.id) {
            let mut delete = widget::button::standard(tr!("Delete Data"))
                .leading_icon(widget::icon::from_name("delete"));
            if !self.leftover_busy {
                delete = delete.on_press(wrap(Msg::DeleteLeftover(detail.id.clone())));
            }
            column = column.push(ui::inline_message(
                tr!("This app left data behind on your system."),
                delete.into(),
            ));
        }
        if let Some(tx) = busy {
            column = column.push(ui::tx_progress(tx));
        }
        if !detail.data.screenshots.is_empty() {
            column = column.push(self.screenshots(detail));
        }
        if detail.refining {
            column = column.push(ui::text_skeleton());
        }
        if !detail.blocks.is_empty() {
            let mut used = 0;
            let mut truncated = false;
            let mut description =
                widget::column::with_capacity(detail.blocks.len()).spacing(spacing.space_xs);
            for block in &detail.blocks {
                if !detail.expanded && used >= COLLAPSED_CHARS {
                    truncated = true;
                    break;
                }
                used += block.text.len();
                description = description.push(self.desc_block(block));
            }
            column = column.push(description);
            if truncated {
                column = column.push(
                    widget::container(
                        widget::button::text(tr!("Read More"))
                            .on_press(wrap(Msg::ReadMore(detail.id.clone()))),
                    )
                    .center_x(Length::Fill),
                );
            }
        }
        if detail.installed && !detail.extensions.is_empty() {
            column = column.push(self.addons(detail));
        }
        if !detail.data.version.is_empty() {
            column = column.push(widget::text::title4(tr!("Version %1", detail.data.version)));
        }
        if !detail.data.license.is_empty() {
            column = column.push(self.licenses(detail));
        }
        let links = self.project_links(detail);
        if !links.is_empty() {
            column = column.push(
                widget::flex_row(links)
                    .column_spacing(spacing.space_s)
                    .row_spacing(spacing.space_xxxs),
            );
        }
        ui::page(column.into())
    }

    fn app_header<'a>(&'a self, detail: &'a Detail, busy: bool) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let data = &detail.data;
        let developer = if data.developer.is_empty() {
            tr!("%1 Developers", data.name)
        } else {
            data.developer.clone()
        };
        let mut byline = widget::row::with_capacity(3)
            .spacing(spacing.space_xxs)
            .align_y(Alignment::Center)
            .push(widget::text::body(developer).class(ui::muted_text()));
        if data.verified {
            byline = byline.push(widget::tooltip(
                widget::icon::from_name("checkmark-symbolic")
                    .size(16)
                    .icon()
                    .class(ui::success_icon()),
                widget::text(tr!("Verified developer")),
                widget::tooltip::Position::Bottom,
            ));
        }
        if !data.remote.is_empty() {
            let mut remote = data.remote.chars();
            let source = remote
                .next()
                .map(|c| c.to_uppercase().chain(remote).collect::<String>())
                .unwrap_or_default();
            byline = byline.push(widget::text::body(format!("· {source}")).class(ui::muted_text()));
        }
        let mut info = widget::column::with_capacity(5)
            .width(Length::Fill)
            .push(widget::text::title2(&data.name).wrapping(ui::wrap_words()))
            .push(byline);
        if !data.summary.is_empty() {
            info = info.push(widget::text::body(&data.summary).wrapping(ui::wrap_words()));
        }
        info = info
            .push(widget::Space::new().height(Length::Fixed(spacing.space_s.into())))
            .push(ui::item_buttons(
                &detail.app(),
                detail.installed,
                busy,
                ui::ButtonsMode::Install,
                true,
            ));
        widget::row::with_capacity(2)
            .spacing(spacing.space_m)
            .align_y(Alignment::Center)
            .push(ui::app_icon(&self.images, &data.icon_url, 128.0))
            .push(info)
            .into()
    }

    fn screenshots<'a>(&'a self, detail: &'a Detail) -> Element<'a, Message> {
        let shots = &detail.data.screenshots;
        let count = shots.len();
        let index = detail.shot.min(count - 1);
        let gap = cosmic::theme::spacing().space_s as f32;
        let pager = widget::responsive(move |size| {
            let slides: Vec<Element<'a, Message>> = shots
                .iter()
                .enumerate()
                .map(|(i, url)| {
                    ui::screenshot(&self.images, url, size.width, wrap(Msg::Lightbox(Some(i))))
                })
                .collect();
            let id = detail.id.clone();
            ui::drag(
                widget::scrollable(widget::row::with_children(slides).spacing(gap))
                    .direction(Direction::Horizontal(Scrollbar::hidden()))
                    .width(Length::Fill),
            )
            .paging(index, size.width + gap, move |i| {
                wrap(Msg::Shot(id.clone(), i))
            })
            .into()
        });
        let pager = widget::container(pager)
            .width(Length::Fill)
            .height(Length::Fixed(ui::SHOT_HEIGHT));
        if count < 2 {
            return pager.into();
        }
        let arrow = |icon: &'static str, target: usize| {
            widget::button::icon(widget::icon::from_name(icon).size(16))
                .on_press(wrap(Msg::Shot(detail.id.clone(), target)))
        };
        widget::row::with_capacity(3)
            .align_y(Alignment::Center)
            .push(arrow("go-previous-symbolic", (index + count - 1) % count))
            .push(pager)
            .push(arrow("go-next-symbolic", (index + 1) % count))
            .into()
    }

    fn addons<'a>(&'a self, detail: &'a Detail) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let count = detail.extensions.len();
        let shown = if detail.addons_expanded { count } else { 4 };
        let mut list = widget::list::list_column::with_capacity(shown + 1)
            .list_item_padding([spacing.space_xxs, 0])
            .style(cosmic::theme::Container::Transparent);
        for ext in detail.extensions.iter().take(shown) {
            let app = AppRef {
                id: ext.id.clone(),
                name: ext.name.clone(),
                icon: String::new(),
            };
            let busy = self.tx.active_for(&ext.id).is_some();
            let mut item = widget::settings::item::builder(&ext.name);
            if !ext.summary.is_empty() {
                item = item.description(&ext.summary);
            }
            list = list.add(item.control(ui::item_buttons(
                &app,
                ext.installed,
                busy,
                ui::ButtonsMode::Install,
                true,
            )));
        }
        if count > shown {
            list = list.add(
                widget::button::text(tr!("View more"))
                    .on_press(wrap(Msg::AddonsMore(detail.id.clone()))),
            );
        }
        widget::column::with_capacity(2)
            .spacing(spacing.space_xxxs)
            .push(widget::text::title4(tr!("Add-ons")))
            .push(list)
            .into()
    }

    fn licenses<'a>(&'a self, detail: &'a Detail) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let data = &detail.data;
        let proprietary = || -> Element<'a, Message> {
            if data.eula_url.is_empty() {
                widget::text::body(tr!("Proprietary")).into()
            } else {
                widget::button::link(tr!("Proprietary"))
                    .on_press(Message::OpenUrl(data.eula_url.clone()))
                    .padding(0)
                    .into()
            }
        };
        let mut column = widget::column::with_capacity(2)
            .spacing(spacing.space_xxxs)
            .push(widget::text::title4(tr!("Licenses")));
        if data.license == "Proprietary" {
            return column.push(proprietary()).into();
        }
        match spdx::Expression::parse_mode(&data.license, spdx::ParseMode::LAX) {
            Ok(expression) => {
                for item in expression.requirements() {
                    column = match &item.req.license {
                        spdx::LicenseItem::Spdx { id, .. } => {
                            column.push(widget::text::body(id.full_name))
                        }
                        spdx::LicenseItem::Other(_) => column.push(proprietary()),
                    };
                }
            }
            Err(_) => column = column.push(widget::text::body(&data.license)),
        }
        column.into()
    }

    fn project_links<'a>(&'a self, detail: &'a Detail) -> Vec<Element<'a, Message>> {
        let urls = &detail.data.project_urls;
        let flathub = (detail.data.remote == "flathub")
            .then(|| format!("https://flathub.org/apps/{}", detail.id))
            .unwrap_or_default();
        let get = |key: &str| urls.get(key).cloned().unwrap_or_default();
        [
            (tr!("Flathub Page"), flathub),
            (tr!("Project Website"), get("homepage")),
            (tr!("Bug Tracker"), get("bugtracker")),
            (tr!("FAQ"), get("faq")),
            (tr!("Help"), get("help")),
            (tr!("Donate"), get("donation")),
            (tr!("Translate"), get("translate")),
            (tr!("Contact"), get("contact")),
            (tr!("Source Code"), get("vcs-browser")),
            (tr!("Contribute"), get("contribute")),
        ]
        .into_iter()
        .filter(|(_, url)| !url.is_empty())
        .map(|(label, url)| {
            widget::button::link(label)
                .on_press(Message::OpenUrl(url))
                .padding(0)
                .into()
        })
        .collect()
    }

    pub(crate) fn view_lightbox(&self) -> Option<Element<'_, Message>> {
        let index = self.lightbox?;
        let Page::Detail(id) = self.nav.current() else {
            return None;
        };
        let detail = self.details.get(id)?;
        let shots = &detail.data.full_screenshots;
        let url = shots.get(index)?;
        let count = shots.len();
        Some(ui::lightbox(
            &self.images,
            url,
            (count > 1).then(|| wrap(Msg::Lightbox(Some((index + count - 1) % count)))),
            (count > 1).then(|| wrap(Msg::Lightbox(Some((index + 1) % count)))),
            wrap(Msg::Lightbox(None)),
        ))
    }
}
