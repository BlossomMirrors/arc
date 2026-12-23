use crate::app::detail::Hover;
use crate::app::{App, Message, Page, Seed, Task};
use crate::runtime;
use crate::services::home::{Card, HeroItem, HomeSection, SectionKind, Story};
use crate::services::home_cache::Preloaded;
use crate::tr;
use crate::ui;
use cosmic::iced::futures::{SinkExt, StreamExt};
use cosmic::iced::widget::scrollable::{Direction, Scrollbar};
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmic::Element;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const HERO_INTERVAL: Duration = Duration::from_secs(5);
const DOT_TRANSITION: Duration = Duration::from_millis(200);
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
const RETRY_ATTEMPTS: u32 = 4;
const PREFETCH_SHOTS: usize = 24;

#[derive(Debug, Clone)]
pub enum Msg {
    Preloaded(Option<Preloaded>),
    Planned {
        generation: u64,
        raw: Vec<HomeSection>,
        display: Vec<HomeSection>,
        pending: usize,
    },
    Resolved {
        generation: u64,
        row: usize,
        raw: HomeSection,
        display: HomeSection,
        stories: Vec<Story>,
    },
    Retry,
    HeroSelect(usize, usize),
    HeroHover(usize, bool),
    HeroTick,
    Scroll(usize, bool),
}

pub struct Hero {
    pub index: usize,
    pub previous: usize,
    pub changed: Option<Instant>,
    pub started: Instant,
    pub hovered: bool,
    pub elapsed: Duration,
}

impl Hero {
    fn new() -> Self {
        Self {
            index: 0,
            previous: 0,
            changed: None,
            started: Instant::now(),
            hovered: false,
            elapsed: Duration::ZERO,
        }
    }

    fn select(&mut self, index: usize) {
        if index != self.index {
            self.previous = self.index;
            self.index = index;
            self.changed = Some(Instant::now());
        }
        self.started = Instant::now();
        self.elapsed = Duration::ZERO;
    }

    pub fn transition(&self) -> f32 {
        self.changed.map_or(1.0, |changed| {
            (changed.elapsed().as_secs_f32() / DOT_TRANSITION.as_secs_f32()).min(1.0)
        })
    }

    pub fn progress(&self) -> f32 {
        let elapsed = if self.hovered {
            self.elapsed
        } else {
            self.elapsed + self.started.elapsed()
        };
        (elapsed.as_secs_f32() / HERO_INTERVAL.as_secs_f32()).min(1.0)
    }
}

pub struct Home {
    pub sections: Vec<HomeSection>,
    raw: Vec<HomeSection>,
    stories: Vec<Story>,
    pub loading: bool,
    generation: u64,
    pending: usize,
    attempts: u32,
    pub heroes: HashMap<usize, Hero>,
    shots_prefetched: bool,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            sections: Vec::new(),
            raw: Vec::new(),
            stories: Vec::new(),
            loading: true,
            generation: 0,
            pending: 0,
            attempts: 0,
            heroes: HashMap::new(),
            shots_prefetched: false,
        }
    }
}

fn is_empty_section(section: &HomeSection) -> bool {
    section.cards.is_empty()
        && section.hero_items.is_empty()
        && section.editorial_items.is_empty()
        && section.link_items.is_empty()
        // && section.categories.is_empty()
}

fn worth_snapshotting(sections: &[HomeSection]) -> bool {
    sections
        .iter()
        .filter(|s| {
            matches!(
                s.kind,
                SectionKind::AppRow | SectionKind::AppGrid | SectionKind::AppWideGrid
            )
        })
        .all(|s| !s.cards.is_empty())
}

pub fn blur_urls(sections: &[HomeSection]) -> Vec<String> {
    sections
        .iter()
        .flat_map(|s| s.hero_items.iter())
        .filter(|item| item.is_story && !item.apps.is_empty())
        .map(|item| item.banner_url.clone())
        .collect()
}

pub fn image_urls(sections: &[HomeSection]) -> Vec<String> {
    let mut urls = Vec::new();
    for section in sections {
        urls.extend(section.cards.iter().map(|c| c.icon_url.clone()));
        for item in section
            .hero_items
            .iter()
            .chain(section.editorial_items.iter())
        {
            urls.push(item.banner_url.clone());
            urls.push(item.icon_url.clone());
            urls.extend(item.apps.iter().map(|c| c.icon_url.clone()));
        }
    }
    urls
}

impl Home {
    pub fn set_installed(&mut self, pkg_id: &str, installed: bool) {
        for section in self.sections.iter_mut().chain(self.raw.iter_mut()) {
            for card in section.cards.iter_mut().filter(|c| c.id == pkg_id) {
                card.installed = installed;
            }
            for item in section
                .hero_items
                .iter_mut()
                .chain(section.editorial_items.iter_mut())
            {
                for card in item.apps.iter_mut().filter(|c| c.id == pkg_id) {
                    card.installed = installed;
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.loading && self.sections.is_empty()
    }

    pub fn wants_retry(&self) -> bool {
        self.is_empty() || self.attempts < RETRY_ATTEMPTS
    }

    pub fn retry_interval() -> Duration {
        RETRY_INTERVAL
    }

    pub fn has_hero(&self) -> bool {
        self.sections
            .iter()
            .any(|s| s.kind == SectionKind::Carousel && s.hero_items.len() > 1)
    }

    fn save(&mut self) {
        if !worth_snapshotting(&self.raw) {
            return;
        }
        if !self.shots_prefetched {
            self.shots_prefetched = true;
            let mut ids: Vec<String> = Vec::new();
            for section in &self.raw {
                let cards = section.cards.iter().map(|c| c.id.clone());
                let heroes = section
                    .hero_items
                    .iter()
                    .chain(section.editorial_items.iter())
                    .map(|h| h.id.clone());
                for id in cards.chain(heroes) {
                    if !id.is_empty() && !id.starts_with("pwa:") && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
            ids.truncate(PREFETCH_SHOTS);
            crate::app::detail::prefetch_first_shots(ids);
        }
        let sections = self.raw.clone();
        let stories = self.stories.clone();
        runtime::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || {
                crate::services::home_cache::save(&sections, &stories);
            })
            .await;
        });
    }
}

fn fetch(generation: u64) -> Task {
    cosmic::task::stream(cosmic::iced::stream::channel(16, async move |mut out| {
        let proxy = runtime::proxy().await;
        let (plan, ctx) = crate::services::home::plan_home(proxy).await;
        let raw = plan.sections;
        let mut display = raw.clone();
        let images_proxy = runtime::proxy().await;
        crate::services::images::resolve_sections(images_proxy.as_ref(), &mut display).await;
        let pending = plan.pending.len();
        let _ = out
            .send(Message::Home(Msg::Planned {
                generation,
                raw,
                display,
                pending,
            }))
            .await;
        let mut resolving: futures_util::stream::FuturesUnordered<_> = plan
            .pending
            .into_iter()
            .map(|pending| {
                let ctx = ctx.clone();
                async move {
                    let (row, raw, stories) =
                        crate::services::home::resolve_pending_section(pending, &ctx).await;
                    let mut display = raw.clone();
                    let images_proxy = runtime::proxy().await;
                    crate::services::images::resolve_sections(
                        images_proxy.as_ref(),
                        std::slice::from_mut(&mut display),
                    )
                    .await;
                    Msg::Resolved {
                        generation,
                        row,
                        raw,
                        display,
                        stories,
                    }
                }
            })
            .collect();
        while let Some(msg) = resolving.next().await {
            let _ = out.send(Message::Home(msg)).await;
        }
    }))
}

impl App {
    pub(crate) fn request_home_images(&mut self) -> Task {
        let urls = image_urls(&self.home.sections);
        let blur = blur_urls(&self.home.sections);
        Task::batch([self.images.request(urls), self.images.request_blurred(blur)])
    }

    pub(crate) fn load_home(&mut self) -> Task {
        let preloaded = match crate::services::home_cache::take_preloaded() {
            Some(preloaded) => self.update_home(Msg::Preloaded(Some(preloaded))),
            None => cosmic::task::future(async move {
                Message::Home(Msg::Preloaded(
                    crate::services::home_cache::wait_preloaded().await,
                ))
            }),
        };
        Task::batch([preloaded, self.refresh_home()])
    }

    pub(crate) fn refresh_home(&mut self) -> Task {
        self.home.loading = self.home.sections.is_empty();
        self.home.generation += 1;
        fetch(self.home.generation)
    }

    pub(crate) fn reload_home(&mut self) -> Task {
        self.home.sections.clear();
        self.home.raw.clear();
        self.refresh_home()
    }

    pub(crate) fn update_home(&mut self, m: Msg) -> Task {
        let home = &mut self.home;
        match m {
            Msg::Preloaded(preloaded) => {
                let Some(preloaded) = preloaded else {
                    return Task::none();
                };
                if !home.sections.is_empty() {
                    return Task::none();
                }
                home.sections = preloaded.display;
                home.raw = preloaded.raw;
                home.loading = false;
                home.heroes.clear();
                self.request_home_images()
            }
            Msg::Planned {
                generation,
                raw,
                display,
                pending,
            } => {
                if generation != home.generation {
                    return Task::none();
                }
                if home.sections.is_empty() {
                    home.sections = display;
                    home.raw = raw;
                    home.heroes.clear();
                }
                home.stories.clear();
                home.pending = pending;
                home.loading = false;
                if pending == 0 {
                    home.save();
                }
                self.request_home_images()
            }
            Msg::Resolved {
                generation,
                row,
                raw,
                display,
                stories,
            } => {
                if generation != home.generation {
                    return Task::none();
                }
                let unchanged = home.raw.get(row) == Some(&raw);
                let mut urls = Vec::new();
                let mut blur = Vec::new();
                match home.raw.get(row) {
                    _ if unchanged => {}
                    Some(old) if is_empty_section(&raw) && !is_empty_section(old) => {
                        if let Some(slot) = home.sections.get_mut(row) {
                            slot.loading = false;
                        }
                        if let Some(slot) = home.raw.get_mut(row) {
                            slot.loading = false;
                        }
                    }
                    Some(_) => {
                        urls = image_urls(std::slice::from_ref(&display));
                        blur = blur_urls(std::slice::from_ref(&display));
                        home.raw[row] = raw;
                        if let Some(slot) = home.sections.get_mut(row) {
                            *slot = display;
                        }
                        home.heroes.remove(&row);
                    }
                    None => {}
                }
                crate::services::stories::remember_all(&stories);
                home.stories.extend(stories);
                home.pending = home.pending.saturating_sub(1);
                if home.pending == 0 {
                    home.save();
                }
                Task::batch([self.images.request(urls), self.images.request_blurred(blur)])
            }
            Msg::Retry => {
                if !home.wants_retry() {
                    return Task::none();
                }
                home.attempts += 1;
                self.refresh_home()
            }
            Msg::HeroSelect(row, index) => {
                home.heroes
                    .entry(row)
                    .or_insert_with(Hero::new)
                    .select(index);
                Task::none()
            }
            Msg::HeroHover(row, hovered) => {
                let hero = home.heroes.entry(row).or_insert_with(Hero::new);
                if hero.hovered == hovered {
                    return Task::none();
                }
                if hovered {
                    hero.elapsed += hero.started.elapsed();
                } else {
                    hero.started = Instant::now();
                }
                hero.hovered = hovered;
                Task::none()
            }
            Msg::HeroTick => {
                for (row, section) in home.sections.iter().enumerate() {
                    let count = section.hero_items.len();
                    if section.kind != SectionKind::Carousel || count < 2 {
                        continue;
                    }
                    let hero = home.heroes.entry(row).or_insert_with(Hero::new);
                    if !hero.hovered && hero.progress() >= 1.0 {
                        hero.select((hero.index + 1) % count);
                    }
                }
                Task::none()
            }
            Msg::Scroll(row, forward) => ui::drag_step(row_scroll_id(row), forward),
        }
    }

    pub(crate) fn view_home(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        if self.home.loading && self.home.sections.is_empty() {
            return ui::conveyor_loader(self.anim_phase());
        }
        if self.home.is_empty() {
            return ui::placeholder(
                "network-disconnect-symbolic",
                tr!("Could not load the front page"),
                Some((
                    tr!("Check your connection. This retries on its own."),
                    tr!("View Installed Apps"),
                    Message::Navigate(Page::Installed),
                )),
            );
        }
        let mut column = widget::column::with_capacity(self.home.sections.len())
            .spacing(spacing.space_l)
            .padding([spacing.space_xxs, 0, spacing.space_xl, 0]);
        for (row, section) in self.home.sections.iter().enumerate() {
            if let Some(element) = self.home_section(row, section) {
                column = column.push(element);
            }
        }
        ui::page(column.into())
    }

    fn home_section<'a>(
        &'a self,
        row: usize,
        section: &'a HomeSection,
    ) -> Option<Element<'a, Message>> {
        let spacing = cosmic::theme::spacing();
        let element: Element<'a, Message> =
            match section.kind {
                SectionKind::H1 => widget::text::title1(&section.text).into(),
                SectionKind::H2 => widget::text::title2(&section.text).into(),
                SectionKind::H3 => widget::text::title3(&section.text).into(),
                SectionKind::P => widget::text::body(&section.text)
                    .class(ui::muted_text())
                    .into(),
                SectionKind::Br if row == 0 => return None,
                SectionKind::Br => widget::divider::horizontal::default().into(),
                // SectionKind::Categories => {
                //     let cards: Vec<Element<'a, Message>> = section
                //         .categories
                //         .iter()
                //         .map(|c| {
                //             self.prefetching(
                //                 ui::category_card(
                //                     crate::app::lists::tr_dynamic(&c.label),
                //                     &c.icon_name,
                //                     &c.color,
                //                     Message::OpenCategory(c.clone()),
                //                 ),
                //                 Hover::Category(c.clone()),
                //             )
                //         })
                //         .collect();
                //     widget::column::with_capacity(2)
                //         .spacing(spacing.space_s)
                //         .push(widget::text::title3(tr!("Categories")))
                //         .push(
                //             widget::container(ui::grid_columns(cards, 3, spacing.space_s))
                //                 .max_width(ui::CATEGORIES_WIDTH)
                //                 .center_x(Length::Fill),
                //         )
                //         .into()
                // }
                SectionKind::AppRow => {
                    return Some(if section.loading {
                        self.titled(
                            &section.title,
                            ui::skeleton(Length::Fill, ui::app_card_height()),
                            None,
                            false,
                        )
                    } else {
                        self.titled(
                            &section.title,
                            ui::card_carousel(
                                row_scroll_id(row),
                                section.cards.iter().map(|c| self.app_card(c)).collect(),
                            ),
                            Some(ui::carousel_arrows(move |forward| {
                                Message::Home(Msg::Scroll(row, forward))
                            })),
                            true,
                        )
                    });
                }
                SectionKind::AppGrid => {
                    let body = if section.loading {
                        ui::skeleton(Length::Fill, ui::app_card_height())
                    } else {
                        ui::grid_columns(
                            section.cards.iter().map(|c| self.app_card(c)).collect(),
                            self.columns(ui::APP_CARD_MIN_WIDTH),
                            spacing.space_s,
                        )
                    };
                    return Some(self.titled(&section.title, body, None, !section.loading));
                }
                SectionKind::AppWideGrid => {
                    let body = if section.loading {
                        ui::skeleton(Length::Fill, ui::grid_card_height())
                    } else {
                        ui::grid_columns(
                            section.cards.iter().map(|c| self.grid_card(c)).collect(),
                            self.columns(ui::GRID_CARD_MIN_WIDTH),
                            spacing.space_s,
                        )
                    };
                    return Some(self.titled(&section.title, body, None, !section.loading));
                }
                SectionKind::Carousel => {
                    if section.loading {
                        return Some(ui::padded(ui::skeleton(Length::Fill, 400.0), false));
                    }
                    let mut column = widget::column::with_capacity(3).spacing(spacing.space_l);
                    if !section.hero_items.is_empty() {
                        column = column.push(ui::padded(
                            self.hero_carousel(row, &section.hero_items),
                            false,
                        ));
                    }
                    if !section.editorial_items.is_empty() {
                        let editorial_row = row + 10_000;
                        column = column.push(
                            self.titled(
                                "",
                                ui::card_carousel(
                                    row_scroll_id(editorial_row),
                                    section
                                        .editorial_items
                                        .iter()
                                        .map(|h| self.editorial_card(h))
                                        .collect(),
                                ),
                                Some(ui::carousel_arrows(move |forward| {
                                    Message::Home(Msg::Scroll(editorial_row, forward))
                                })),
                                false,
                            ),
                        );
                    }
                    if !section.cards.is_empty() {
                        column = column.push(ui::padded(
                            ui::grid_columns(
                                section.cards.iter().map(|c| self.grid_card(c)).collect(),
                                self.columns(ui::GRID_CARD_MIN_WIDTH),
                                spacing.space_s,
                            ),
                            true,
                        ));
                    }
                    return Some(column.into());
                }
                SectionKind::Links => {
                    let mut column = widget::column::with_capacity(section.link_items.len() + 1);
                    if !section.link_title.is_empty() {
                        column =
                            column.push(
                                widget::container(widget::text::title3(&section.link_title))
                                    .padding([0, 0, spacing.space_s, 0]),
                            );
                    }
                    if section.loading {
                        column = column.push(ui::skeleton(Length::Fill, 90.0));
                    }
                    let mut list = widget::list_column();
                    for link in section.link_items.iter().filter(|_| !section.loading) {
                        let message = if link.story_index >= 0 {
                            Message::Navigate(Page::Story(format!("story-{}", link.story_index)))
                        } else if !link.app_id.is_empty() {
                            Message::OpenApp(Seed::id(&link.app_id))
                        } else if !link.href.is_empty() {
                            Message::OpenUrl(link.href.clone())
                        } else {
                            Message::None
                        };
                        list = list.add(ui::link_row(&link.text, !link.href.is_empty(), message));
                    }
                    column.push(list).into()
                }
            };
        Some(ui::padded(element, false))
    }

    fn titled<'a>(
        &'a self,
        title: &'a str,
        body: Element<'a, Message>,
        actions: Option<Element<'a, Message>>,
        bleed: bool,
    ) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let mut column = widget::column::with_capacity(2).spacing(spacing.space_s);
        if !title.is_empty() || actions.is_some() {
            let mut header = widget::row::with_capacity(3)
                .align_y(Alignment::Center)
                .padding([0, if bleed { spacing.space_s } else { 0 }])
                .push(widget::text::title3(crate::app::lists::tr_dynamic(title)))
                .push(widget::space::horizontal());
            if let Some(actions) = actions {
                header = header.push(actions);
            }
            column = column.push(header);
        }
        ui::padded(column.push(body).into(), bleed)
    }

    pub(crate) fn app_card<'a>(&'a self, card: &'a Card) -> Element<'a, Message> {
        let busy = self.tx.active_for(&card.id);
        self.prefetching(
            ui::app_card(&self.images, card, busy, Message::OpenApp(Seed::card(card))),
            Hover::App(card.id.clone()),
        )
    }

    pub(crate) fn grid_card<'a>(&'a self, card: &'a Card) -> Element<'a, Message> {
        let busy = self.tx.active_for(&card.id);
        self.prefetching(
            ui::grid_card(
                &self.images,
                card,
                busy,
                None,
                false,
                Message::OpenApp(Seed::card(card)),
            ),
            Hover::App(card.id.clone()),
        )
    }

    fn hero_target(item: &HeroItem) -> Message {
        if item.is_story {
            Message::Navigate(Page::Story(format!("story-{}", item.story_index)))
        } else {
            Message::OpenApp(Seed::id(&item.id))
        }
    }

    fn editorial_card<'a>(&'a self, item: &'a HeroItem) -> Element<'a, Message> {
        let card = ui::editorial_card(&self.images, item, Self::hero_target(item));
        if item.is_story {
            card
        } else {
            self.prefetching(card, Hover::App(item.id.clone()))
        }
    }

    fn hero_slide<'a>(
        &'a self,
        item: &'a HeroItem,
        size: cosmic::iced::Size,
    ) -> Element<'a, Message> {
        let dark = self
            .images
            .luma(&item.banner_url)
            .is_none_or(|luma| luma < ui::DARK_BANNER_LUMA);
        let apps: Vec<Element<'a, Message>> = item
            .apps
            .iter()
            .map(|card| {
                self.prefetching(
                    ui::hero_app_row(
                        &self.images,
                        card,
                        self.tx.active_for(&card.id).is_some(),
                        dark,
                        Message::OpenApp(Seed::card(card)),
                    ),
                    Hover::App(card.id.clone()),
                )
            })
            .collect();
        let slide = ui::hero_slide(
            &self.images,
            item,
            dark,
            apps,
            size,
            Self::hero_target(item),
        );
        if item.is_story {
            slide
        } else {
            self.prefetching(slide, Hover::App(item.id.clone()))
        }
    }

    fn hero_carousel<'a>(&'a self, row: usize, items: &'a [HeroItem]) -> Element<'a, Message> {
        let hero = self.home.heroes.get(&row);
        let index = hero.map(|h| h.index).unwrap_or(0).min(items.len() - 1);
        let height = ui::hero_height(self.window.size.height);
        let gap = cosmic::theme::spacing().space_s as f32;
        let slides = widget::responsive(move |size| {
            let slide = cosmic::iced::Size::new(size.width, height);
            let row_slides: Vec<Element<'a, Message>> = items
                .iter()
                .map(|item| self.hero_slide(item, slide))
                .collect();
            ui::drag(
                widget::scrollable(widget::row::with_children(row_slides).spacing(gap))
                    .direction(Direction::Horizontal(Scrollbar::hidden()))
                    .width(Length::Fill),
            )
            .paging(index, size.width + gap, move |i| {
                Message::Home(Msg::HeroSelect(row, i))
            })
            .on_hover(move |hovered| Message::Home(Msg::HeroHover(row, hovered)))
            .radius(cosmic::theme::active().cosmic().corner_radii.radius_m[0])
            .into()
        });
        let indicator = ui::hero_indicator(
            items.len(),
            index,
            hero.map_or(index, |h| h.previous),
            hero.map_or(1.0, Hero::transition),
            if items.len() > 1 {
                hero.map_or(0.0, Hero::progress)
            } else {
                1.0
            },
            move |i| Message::Home(Msg::HeroSelect(row, i)),
        );
        let carousel = widget::column::with_capacity(2)
            .spacing(ui::HERO_GAP)
            .push(widget::container(slides).height(Length::Fixed(height)))
            .push(widget::container(indicator).center_x(Length::Fill));
        carousel.into()
    }
}

pub fn row_scroll_id(row: usize) -> widget::Id {
    widget::Id::new(format!("home-row-{row}"))
}
