use crate::services::forge::{self, ForgeStory, FpLinksItem, FpSection};
use crate::services::icons;
use futures_util::future::join_all;
use libarc::ArcDaemonProxy;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon_url: String,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct HeroItem {
    pub id: String,
    pub banner_url: String,
    pub icon_url: String,
    pub title: String,
    pub body: String,
    pub is_story: bool,
    pub story_index: i32,
    #[serde(default)]
    pub apps: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct LinkItem {
    pub text: String,
    pub href: String,
    pub story_index: i32,
    pub app_id: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct Category {
    pub id: String,
    pub label: String,
    pub icon_name: String,
    pub color: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SectionKind {
    H1,
    H2,
    H3,
    #[default]
    P,
    Br,
    Categories,
    AppRow,
    AppGrid,
    AppWideGrid,
    Carousel,
    Links,
}

impl SectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SectionKind::H1 => "h1",
            SectionKind::H2 => "h2",
            SectionKind::H3 => "h3",
            SectionKind::P => "p",
            SectionKind::Br => "br",
            SectionKind::Categories => "categories",
            SectionKind::AppRow => "app-row",
            SectionKind::AppGrid => "app-grid",
            SectionKind::AppWideGrid => "app-wide-grid",
            SectionKind::Carousel => "carousel",
            SectionKind::Links => "links",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HomeSection {
    pub kind: SectionKind,
    pub text: String,
    pub title: String,
    pub cards: Vec<Card>,
    pub hero_items: Vec<HeroItem>,
    pub editorial_items: Vec<HeroItem>,
    pub link_title: String,
    pub link_items: Vec<LinkItem>,
    pub app_cloud_overlay: bool,
    pub categories: Vec<Category>,
    #[serde(skip)]
    pub loading: bool,
}

const STORY_INDEX_STRIDE: i32 = 1000;

const DAEMON_STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

const DAEMON_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

pub struct PendingSection {
    pub row_index: usize,
    section: FpSection,
}

pub struct HomeCtx {
    proxy: Option<ArcDaemonProxy<'static>>,
    pwa_map: HashMap<String, forge::PwaApp>,
    installed_ids: HashSet<String>,
    app_meta_map: HashMap<String, forge::HomeAppMeta>,
}

pub struct HomePlan {
    pub sections: Vec<HomeSection>,
    pub pending: Vec<PendingSection>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Story {
    pub id: String,
    pub title: String,
    pub banner_url: String,
    pub body_html: String,
}

struct AppEntry {
    id: String,
    name: String,
    summary: String,
    icon_url: Option<String>,
}

const CATEGORY_DEFS: &[(&str, &str, &str, &str); 9] = &[
    (
        "AudioVideo",
        "Multimedia",
        "applications-multimedia",
        "#2980b9",
    ),
    (
        "Development",
        "Developer Tools",
        "applications-development",
        "#8e44ad",
    ),
    (
        "Education",
        "Education",
        "applications-education",
        "#27ae60",
    ),
    ("Graphics", "Graphics", "applications-graphics", "#c0392b"),
    ("Network", "Internet", "applications-internet", "#16a085"),
    ("Office", "Office", "applications-office", "#d35400"),
    ("Science", "Science", "applications-science", "#2980b9"),
    ("System", "System", "applications-system", "#64646e"),
    ("Utility", "Utilities", "applications-utilities", "#c0392b"),
];

fn strip_html_tags(s: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => result.push(ch),
            _ => {}
        }
    }
    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn resolve_ids_cached(
    ids: &[String],
    meta_map: &HashMap<String, forge::HomeAppMeta>,
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
) -> Vec<AppEntry> {
    resolve_id_slots(ids, meta_map, proxy, pwa_map)
        .await
        .into_iter()
        .flatten()
        .collect()
}

async fn resolve_id_slots(
    ids: &[String],
    meta_map: &HashMap<String, forge::HomeAppMeta>,
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
) -> Vec<Option<AppEntry>> {
    let mut result = Vec::with_capacity(ids.len());
    let mut missing: Vec<String> = Vec::new();

    for id in ids {
        if let Some(m) = meta_map.get(id) {
            result.push(Some(AppEntry {
                id: m.id.clone(),
                name: m.name.clone(),
                summary: m.summary.clone(),
                icon_url: m.icon_url.clone(),
            }));
        } else {
            missing.push(id.clone());
            result.push(None);
        }
    }

    let fallbacks = resolve_ids(&missing, proxy, pwa_map).await;
    let mut fb_iter = fallbacks.into_iter();
    for slot in result.iter_mut() {
        if slot.is_none() {
            *slot = fb_iter.next().flatten();
        }
    }
    result
}

async fn resolve_ids(
    ids: &[String],
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
) -> Vec<Option<AppEntry>> {
    let futs: Vec<_> = ids
        .iter()
        .map(|id| {
            let id = id.clone();
            let p = proxy.cloned();
            let pwa = pwa_map.get(&id).cloned();
            async move {
                let daemon = if let Some(p) = p {
                    tokio::time::timeout(DAEMON_CALL_TIMEOUT, p.app_info(&id))
                        .await
                        .ok()
                        .and_then(|r| r.ok())
                        .flatten()
                        .map(|pkg| AppEntry {
                            id: pkg.id,
                            name: pkg.name,
                            summary: pkg.description,
                            icon_url: pkg.icon_url,
                        })
                } else {
                    None
                };
                daemon.or_else(|| {
                    pwa.map(|p| AppEntry {
                        id: p.appid,
                        name: p.name,
                        summary: p.summary,
                        icon_url: p.icon_url,
                    })
                })
            }
        })
        .collect();

    join_all(futs).await
}

async fn entries_to_cards(entries: Vec<AppEntry>, installed: &HashSet<String>) -> Vec<Card> {
    entries
        .into_iter()
        .map(|e| {
            let icon_url = icons::resolve(&e.id, e.icon_url.as_deref());
            Card {
                installed: installed.contains(&e.id),
                id: e.id,
                name: e.name,
                summary: e.summary,
                icon_url,
            }
        })
        .collect()
}

pub async fn plan_home(
    proxy: Option<ArcDaemonProxy<'static>>,
) -> (HomePlan, std::sync::Arc<HomeCtx>) {
    let lang = sys_locale::get_locale()
        .unwrap_or_default()
        .split(['_', '-'])
        .next()
        .unwrap_or("en")
        .to_string();

    let (fp_sections, installed_raw, pwa_list, app_meta_raw) = tokio::join!(
        forge::fetch_frontpage(),
        async {
            if let Some(ref p) = proxy {
                tokio::time::timeout(DAEMON_STARTUP_TIMEOUT, p.installed_packages())
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|pkg| pkg.id)
                    .collect::<HashSet<_>>()
            } else {
                HashSet::new()
            }
        },
        forge::fetch_pwas(&lang),
        forge::fetch_home_app_metadata(),
    );

    let pwa_map: HashMap<String, forge::PwaApp> =
        pwa_list.into_iter().map(|a| (a.appid.clone(), a)).collect();
    let installed_ids = installed_raw;
    let app_meta_map = app_meta_raw;

    let show_categories = fp_sections
        .iter()
        .any(|s| matches!(s, FpSection::Categories));

    let mut sections = Vec::with_capacity(fp_sections.len());
    let mut pending = Vec::new();

    for section in fp_sections {
        let row_index = sections.len();
        let stub = match &section {
            FpSection::H1(t) => HomeSection {
                kind: SectionKind::H1,
                text: t.clone(),
                ..Default::default()
            },
            FpSection::H2(t) => HomeSection {
                kind: SectionKind::H2,
                text: t.clone(),
                ..Default::default()
            },
            FpSection::H3(t) => HomeSection {
                kind: SectionKind::H3,
                text: t.clone(),
                ..Default::default()
            },
            FpSection::P(t) => HomeSection {
                kind: SectionKind::P,
                text: t.clone(),
                ..Default::default()
            },
            FpSection::Br => HomeSection {
                kind: SectionKind::Br,
                ..Default::default()
            },
            FpSection::Categories => HomeSection {
                kind: SectionKind::Categories,
                categories: if show_categories {
                    build_categories()
                } else {
                    vec![]
                },
                ..Default::default()
            },
            FpSection::Top => HomeSection {
                kind: SectionKind::AppWideGrid,
                title: "Popular".into(),
                loading: true,
                ..Default::default()
            },
            FpSection::New => HomeSection {
                kind: SectionKind::AppWideGrid,
                title: "Recently Added".into(),
                loading: true,
                ..Default::default()
            },
            FpSection::Trending => HomeSection {
                kind: SectionKind::AppWideGrid,
                title: "Trending".into(),
                loading: true,
                ..Default::default()
            },
            FpSection::Charts { cards: as_cards } => HomeSection {
                kind: if *as_cards {
                    SectionKind::AppRow
                } else {
                    SectionKind::AppWideGrid
                },
                title: "Charts".into(),
                loading: true,
                ..Default::default()
            },
            FpSection::Custom { title, .. } => HomeSection {
                kind: SectionKind::AppWideGrid,
                title: title.clone(),
                loading: true,
                ..Default::default()
            },
            FpSection::CarouselSection {
                app_cloud_overlay, ..
            } => HomeSection {
                kind: SectionKind::Carousel,
                app_cloud_overlay: *app_cloud_overlay,
                loading: true,
                ..Default::default()
            },
            FpSection::LinksSection { title, .. } => HomeSection {
                kind: SectionKind::Links,
                link_title: title.clone(),
                loading: true,
                ..Default::default()
            },
        };
        let needs_resolution = stub.loading;
        sections.push(stub);
        if needs_resolution {
            pending.push(PendingSection { row_index, section });
        }
    }

    let ctx = std::sync::Arc::new(HomeCtx {
        proxy,
        pwa_map,
        installed_ids,
        app_meta_map,
    });
    (HomePlan { sections, pending }, ctx)
}

pub async fn resolve_pending_section(
    pending: PendingSection,
    ctx: &HomeCtx,
) -> (usize, HomeSection, Vec<Story>) {
    let PendingSection { row_index, section } = pending;
    let p = ctx.proxy.as_ref();
    let base_story_index = row_index as i32 * STORY_INDEX_STRIDE;

    let (item, stories) = match section {
        FpSection::Top => {
            let ids = forge::fetch_app_ids("api/top", 12).await;
            let entries = resolve_ids_cached(&ids, &ctx.app_meta_map, p, &ctx.pwa_map).await;
            let cards = entries_to_cards(entries, &ctx.installed_ids).await;
            (
                HomeSection {
                    kind: SectionKind::AppWideGrid,
                    title: "Popular".into(),
                    cards,
                    ..Default::default()
                },
                vec![],
            )
        }
        FpSection::New => {
            let ids = forge::fetch_app_ids("api/new", 20).await;
            let entries = resolve_ids_cached(&ids, &ctx.app_meta_map, p, &ctx.pwa_map).await;
            let cards = entries_to_cards(entries, &ctx.installed_ids).await;
            (
                HomeSection {
                    kind: SectionKind::AppWideGrid,
                    title: "Recently Added".into(),
                    cards,
                    ..Default::default()
                },
                vec![],
            )
        }
        FpSection::Trending => {
            let ids = forge::fetch_app_ids("api/trending", 12).await;
            let entries = resolve_ids_cached(&ids, &ctx.app_meta_map, p, &ctx.pwa_map).await;
            let cards = entries_to_cards(entries, &ctx.installed_ids).await;
            (
                HomeSection {
                    kind: SectionKind::AppWideGrid,
                    title: "Trending".into(),
                    cards,
                    ..Default::default()
                },
                vec![],
            )
        }
        FpSection::Charts { cards: as_cards } => {
            let ids = forge::fetch_chart_ids(12).await;
            let entries = resolve_ids_cached(&ids, &ctx.app_meta_map, p, &ctx.pwa_map).await;
            let cards = entries_to_cards(entries, &ctx.installed_ids).await;
            (
                HomeSection {
                    kind: if as_cards {
                        SectionKind::AppRow
                    } else {
                        SectionKind::AppWideGrid
                    },
                    title: "Charts".into(),
                    cards,
                    ..Default::default()
                },
                vec![],
            )
        }
        FpSection::Custom { title, app_ids } => {
            let entries = resolve_ids_cached(&app_ids, &ctx.app_meta_map, p, &ctx.pwa_map).await;
            let cards = entries_to_cards(entries, &ctx.installed_ids).await;
            (
                HomeSection {
                    kind: SectionKind::AppWideGrid,
                    title,
                    cards,
                    ..Default::default()
                },
                vec![],
            )
        }
        FpSection::CarouselSection {
            breakpoint,
            items,
            app_cloud_overlay,
        } => {
            build_carousel(
                breakpoint,
                items,
                p,
                &ctx.pwa_map,
                &ctx.installed_ids,
                &ctx.app_meta_map,
                app_cloud_overlay,
                base_story_index,
            )
            .await
        }
        FpSection::LinksSection { title, items, .. } => {
            build_links(
                title,
                items,
                p,
                &ctx.pwa_map,
                &ctx.installed_ids,
                &ctx.app_meta_map,
                base_story_index,
            )
            .await
        }
        // H1/H2/H3/P/Br/Categories never produce a PendingSection in plan_home
        _ => unreachable!("non-pending FpSection reached resolve_pending_section"),
    };

    (row_index, item, stories)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ListData {
    pub slug: String,
    pub description: String,
    pub cards: Vec<Card>,
}

pub async fn load_list(slug: &str) -> Option<ListData> {
    let list = forge::fetch_list(slug).await?;

    let proxy = crate::runtime::proxy().await;
    let lang = forge::user_lang();

    let (installed_ids, pwa_list, app_meta_map) = tokio::join!(
        async {
            match proxy.as_ref() {
                Some(p) => tokio::time::timeout(DAEMON_STARTUP_TIMEOUT, p.installed_packages())
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|pkg| pkg.id)
                    .collect::<HashSet<_>>(),
                None => HashSet::new(),
            }
        },
        forge::fetch_pwas(&lang),
        forge::fetch_home_app_metadata(),
    );

    let pwa_map: HashMap<String, forge::PwaApp> =
        pwa_list.into_iter().map(|a| (a.appid.clone(), a)).collect();

    let ids: Vec<String> = list.apps.iter().map(|a| a.app_ref.clone()).collect();
    let slots = resolve_id_slots(&ids, &app_meta_map, proxy.as_ref(), &pwa_map).await;

    let cards = slots
        .into_iter()
        .zip(list.apps.iter())
        .map(|(slot, forge_app)| {
            let entry = slot.unwrap_or_else(|| AppEntry {
                id: forge_app.app_ref.clone(),
                name: forge_app.name.clone(),
                summary: String::new(),
                icon_url: forge_app.icon_url.clone(),
            });
            let icon_url = icons::resolve(&entry.id, entry.icon_url.as_deref());
            Card {
                installed: installed_ids.contains(&entry.id),
                id: entry.id,
                name: entry.name,
                summary: entry.summary,
                icon_url,
            }
        })
        .collect();

    Some(ListData {
        slug: slug.to_string(),
        description: list.description.unwrap_or_default(),
        cards,
    })
}

pub fn build_categories() -> Vec<Category> {
    CATEGORY_DEFS
        .iter()
        .map(|(id, label, icon_name, color)| Category {
            id: id.to_string(),
            label: label.to_string(),
            icon_name: icon_name.to_string(),
            color: color.to_string(),
        })
        .collect()
}

async fn load_stories(
    stories: Vec<(usize, ForgeStory)>,
    base_story_index: i32,
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
    installed: &HashSet<String>,
) -> Vec<Story> {
    let _ = (proxy, pwa_map, installed);
    stories
        .into_iter()
        .map(|(idx, s)| Story {
            id: format!("story-{}", base_story_index + idx as i32),
            title: s.title,
            banner_url: s.banner_url.unwrap_or_default(),
            body_html: s.body,
        })
        .collect()
}

async fn build_carousel(
    breakpoint: usize,
    items: Vec<forge::CarouselItem>,
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
    installed: &HashSet<String>,
    app_meta_map: &HashMap<String, forge::HomeAppMeta>,
    app_cloud_overlay: bool,
    base_story_index: i32,
) -> (HomeSection, Vec<Story>) {
    use forge::CarouselItem;

    let hero_count = breakpoint.min(items.len());
    let mut story_positions: Vec<usize> = Vec::new();
    let mut story_forge: Vec<ForgeStory> = Vec::new();
    let mut app_id_list: Vec<String> = Vec::new();

    for (pos, item) in items.iter().enumerate() {
        match item {
            CarouselItem::Story(s) => {
                story_positions.push(pos);
                story_forge.push(s.clone());
            }
            CarouselItem::App(id) => app_id_list.push(id.clone()),
        }
    }

    let story_app_ids: Vec<Vec<String>> = story_forge.iter().map(|s| s.app_ids.clone()).collect();

    let mut lookup_ids = app_id_list.clone();
    for ids in &story_app_ids {
        lookup_ids.extend(ids.iter().cloned());
    }
    let mut seen = HashSet::new();
    lookup_ids.retain(|id| seen.insert(id.clone()));

    let indexed = story_forge.into_iter().enumerate().collect::<Vec<_>>();
    let (loaded_stories, app_slots) = tokio::join!(
        load_stories(indexed, base_story_index, proxy, pwa_map, installed),
        resolve_id_slots(&lookup_ids, app_meta_map, proxy, pwa_map),
    );
    let card_by_id: HashMap<String, Card> = lookup_ids
        .iter()
        .zip(app_slots)
        .filter_map(|(requested, slot)| {
            let entry = slot?;
            let icon_url = icons::resolve(&entry.id, entry.icon_url.as_deref());
            Some((
                requested.clone(),
                Card {
                    installed: installed.contains(&entry.id),
                    id: entry.id,
                    name: entry.name,
                    summary: entry.summary,
                    icon_url,
                },
            ))
        })
        .collect();
    let pos_to_story_idx: HashMap<usize, usize> = story_positions
        .iter()
        .enumerate()
        .map(|(si, &pos)| (pos, si))
        .collect();

    let mut hero_items: Vec<HeroItem> = Vec::new();
    let mut editorial_items: Vec<HeroItem> = Vec::new();
    let mut editorial_app_cards: Vec<Card> = Vec::new();

    for (pos, carousel_item) in items.iter().enumerate() {
        match carousel_item {
            CarouselItem::Story(s) => {
                let story_idx = pos_to_story_idx[&pos];
                let rs = loaded_stories.get(story_idx);
                let global_story_index = base_story_index + story_idx as i32;
                let apps = story_app_ids
                    .get(story_idx)
                    .map(|ids| {
                        ids.iter()
                            .filter_map(|id| card_by_id.get(id).cloned())
                            .collect()
                    })
                    .unwrap_or_default();
                let hero_item = HeroItem {
                    id: rs
                        .map(|r| r.id.clone())
                        .unwrap_or_else(|| format!("story-{global_story_index}")),
                    banner_url: rs.map(|r| r.banner_url.clone()).unwrap_or_default(),
                    icon_url: String::new(),
                    title: s.title.clone(),
                    body: strip_html_tags(&s.body),
                    is_story: true,
                    story_index: global_story_index,
                    apps,
                };
                if pos < hero_count {
                    hero_items.push(hero_item);
                } else {
                    editorial_items.push(hero_item);
                }
            }
            CarouselItem::App(id) => {
                let card = card_by_id.get(id);
                if pos < hero_count {
                    hero_items.push(HeroItem {
                        id: id.clone(),
                        banner_url: String::new(),
                        icon_url: card.map(|c| c.icon_url.clone()).unwrap_or_default(),
                        title: card.map(|c| c.name.clone()).unwrap_or_default(),
                        body: card.map(|c| c.summary.clone()).unwrap_or_default(),
                        is_story: false,
                        story_index: -1,
                        apps: vec![],
                    });
                } else if let Some(c) = card {
                    editorial_app_cards.push(c.clone());
                }
            }
        }
    }

    (
        HomeSection {
            kind: SectionKind::Carousel,
            cards: editorial_app_cards,
            hero_items,
            editorial_items,
            app_cloud_overlay,
            ..Default::default()
        },
        loaded_stories,
    )
}

async fn build_links(
    title: String,
    items: Vec<FpLinksItem>,
    proxy: Option<&ArcDaemonProxy<'static>>,
    pwa_map: &HashMap<String, forge::PwaApp>,
    installed: &HashSet<String>,
    app_meta_map: &HashMap<String, forge::HomeAppMeta>,
    base_story_index: i32,
) -> (HomeSection, Vec<Story>) {
    enum LinkKind {
        Story(usize),
        App(String),
        Url,
    }
    let mut link_kinds: Vec<LinkKind> = Vec::new();
    let mut link_items: Vec<LinkItem> = Vec::new();
    let mut story_forge: Vec<ForgeStory> = Vec::new();
    let mut app_ids_batch: Vec<String> = Vec::new();

    for item in &items {
        match item {
            FpLinksItem::Story(s) => {
                let idx = story_forge.len();
                story_forge.push(s.clone());
                link_kinds.push(LinkKind::Story(idx));
                link_items.push(LinkItem {
                    text: s.title.clone(),
                    href: String::new(),
                    story_index: -1,
                    app_id: String::new(),
                });
            }
            FpLinksItem::App(id) => {
                app_ids_batch.push(id.clone());
                link_kinds.push(LinkKind::App(id.clone()));
                link_items.push(LinkItem {
                    text: String::new(),
                    href: String::new(),
                    story_index: -1,
                    app_id: id.clone(),
                });
            }
            FpLinksItem::Url { text, href } => {
                link_kinds.push(LinkKind::Url);
                link_items.push(LinkItem {
                    text: text.clone(),
                    href: href.clone(),
                    story_index: -1,
                    app_id: String::new(),
                });
            }
        }
    }

    let indexed = story_forge.into_iter().enumerate().collect::<Vec<_>>();
    let (loaded_stories, app_entries) = tokio::join!(
        load_stories(indexed, base_story_index, proxy, pwa_map, installed),
        resolve_ids_cached(&app_ids_batch, app_meta_map, proxy, pwa_map),
    );

    let app_name_map: HashMap<String, String> =
        app_entries.into_iter().map(|e| (e.id, e.name)).collect();

    for (kind, item) in link_kinds.iter().zip(link_items.iter_mut()) {
        match kind {
            LinkKind::Story(idx) => {
                item.story_index = base_story_index + *idx as i32;
                if let Some(rs) = loaded_stories.get(*idx) {
                    item.text = rs.title.clone();
                }
            }
            LinkKind::App(id) => {
                item.text = app_name_map
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| id.clone());
            }
            LinkKind::Url => {}
        }
    }

    (
        HomeSection {
            kind: SectionKind::Links,
            link_title: title,
            link_items,
            ..Default::default()
        },
        loaded_stories,
    )
}
