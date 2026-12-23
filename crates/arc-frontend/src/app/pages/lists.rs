use crate::app::detail::Hover;
use crate::app::transactions::TxKind;
use crate::app::{App, Message, /* Page, */ Seed, Task};
use crate::runtime;
use crate::services::home::{Card, Category};
use crate::ui;
use crate::{tr, trn};
use cosmic::iced::widget::scrollable::Viewport;
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmic::Element;
use libarc::{Package, PackagePage, Provider, SearchFilter};

const PAGE_SIZE: u64 = 60;
const LOAD_MORE_AT: f32 = 0.85;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ListKey {
    Search,
    Installed,
    Updates,
    Category(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Paged,
    Local,
}

pub struct PackageList {
    key: ListKey,
    mode: Mode,
    pub query: String,
    pub provider: usize,
    pub state: usize,
    pub sort: usize,
    all: Vec<Package>,
    pub items: Vec<Package>,
    pub total: u64,
    providers: Vec<Provider>,
    pub provider_labels: Vec<String>,
    pub loading: bool,
    fetching: bool,
    generation: u64,
    pub category: Option<Category>,
}

pub fn provider_name(provider: &Provider) -> &'static str {
    match provider {
        Provider::Flatpak => "Flatpak",
        Provider::Distrobox => "Distrobox",
        Provider::Lutris => "Lutris",
        Provider::AppImage => "AppImage",
        Provider::Pwa => "PWA",
    }
}

fn provider_filter(provider: &Provider) -> String {
    format!("{provider:?}")
}

fn catalog_lang() -> String {
    sys_locale::get_locale().unwrap_or_default()
}

#[derive(Debug, Clone)]
pub enum Msg {
    Page { generation: u64, reset: bool, page: Option<PackagePage> },
    All { generation: u64, packages: Option<Vec<Package>> },
    OrderChanged(u64),
    Provider(usize),
    State(usize),
    Sort(usize),
    Filter(String),
    Scrolled(Viewport),
    CheckForUpdates,
}

impl PackageList {
    pub fn new(key: ListKey) -> Self {
        let mode = match key {
            ListKey::Installed | ListKey::Updates => Mode::Local,
            _ => Mode::Paged,
        };
        Self {
            key,
            mode,
            query: String::new(),
            provider: 0,
            state: 0,
            sort: 0,
            all: Vec::new(),
            items: Vec::new(),
            total: 0,
            providers: Vec::new(),
            provider_labels: vec![tr!("All sources")],
            loading: true,
            fetching: false,
            generation: 0,
            category: None,
        }
    }

    fn filter(&self) -> SearchFilter {
        SearchFilter {
            provider: self
                .provider
                .checked_sub(1)
                .and_then(|i| self.providers.get(i))
                .map(provider_filter)
                .unwrap_or_default(),
            installed: self.state as i32,
            sort_by_name: self.sort == 1,
        }
    }

    fn set_providers(&mut self, mut providers: Vec<Provider>) {
        let selected = self
            .provider
            .checked_sub(1)
            .and_then(|i| self.providers.get(i))
            .cloned();
        providers.sort_by_key(|p| provider_name(p));
        providers.dedup();
        self.provider = selected
            .and_then(|s| providers.iter().position(|p| *p == s))
            .map(|i| i + 1)
            .unwrap_or(0);
        self.provider_labels = std::iter::once(tr!("All sources"))
            .chain(providers.iter().map(|p| provider_name(p).to_string()))
            .collect();
        self.providers = providers;
    }

    fn apply_local(&mut self) {
        let providers: Vec<Provider> = self.all.iter().map(|p| p.provider.clone()).collect();
        self.set_providers(providers);
        let text = self.query.trim().to_lowercase();
        let provider = self
            .provider
            .checked_sub(1)
            .and_then(|i| self.providers.get(i))
            .cloned();
        let mut items: Vec<Package> = self
            .all
            .iter()
            .filter(|p| provider.as_ref().is_none_or(|provider| p.provider == *provider))
            .filter(|p| match self.state {
                1 => p.installed,
                2 => !p.installed,
                _ => true,
            })
            .filter(|p| {
                text.is_empty()
                    || p.name.to_lowercase().contains(&text)
                    || p.description.to_lowercase().contains(&text)
            })
            .cloned()
            .collect();
        if self.sort == 1 {
            items.sort_by_key(|p| p.name.to_lowercase());
        }
        self.total = items.len() as u64;
        self.items = items;
    }

    pub fn package_finished(&mut self, pkg_id: &str, kind: TxKind) {
        let drop_row = (kind.is_remove()
            && matches!(self.key, ListKey::Installed | ListKey::Updates))
            || (kind == TxKind::Update && self.key == ListKey::Updates);
        for list in [&mut self.all, &mut self.items] {
            if drop_row {
                list.retain(|p| p.id != pkg_id);
            } else {
                for p in list.iter_mut().filter(|p| p.id == pkg_id) {
                    p.installed = !kind.is_remove();
                }
            }
        }
        if drop_row && self.mode == Mode::Local {
            self.total = self.items.len() as u64;
        }
    }

    fn icon_urls(&self) -> Vec<String> {
        self.items
            .iter()
            .filter_map(|p| p.icon_url.clone())
            .collect()
    }

    pub fn load(&mut self, reset: bool) -> Task {
        if !reset && self.fetching {
            return Task::none();
        }
        if reset {
            self.generation += 1;
        }
        self.fetching = true;
        let generation = self.generation;
        let key = self.key.clone();
        let wrap = move |m: Msg| Message::List(key.clone(), m);
        match self.mode {
            Mode::Local => {
                if self.all.is_empty() {
                    self.loading = true;
                }
                let updates = self.key == ListKey::Updates;
                cosmic::task::future(async move {
                    let packages = fetch_all(updates).await;
                    wrap(Msg::All { generation, packages })
                })
            }
            Mode::Paged => {
                if reset {
                    self.loading = true;
                }
                if let ListKey::Search = self.key {
                    if self.query.trim().is_empty() {
                        self.fetching = false;
                        self.loading = false;
                        self.all.clear();
                        self.items.clear();
                        self.total = 0;
                        return Task::none();
                    }
                }
                let offset = if reset { 0 } else { self.all.len() as u64 };
                let filter = self.filter();
                let key = self.key.clone();
                let query = self.query.clone();
                let page = cosmic::task::future(async move {
                    let page = fetch_page(&key, &query, &filter, offset, PAGE_SIZE).await;
                    wrap(Msg::Page { generation, reset, page })
                });
                match (&self.key, reset) {
                    (ListKey::Category(id), true) => Task::batch([page, refresh_order(id.clone(), generation)]),
                    _ => page,
                }
            }
        }
    }

    fn refresh(&mut self) -> Task {
        match self.mode {
            Mode::Local => self.load(true),
            Mode::Paged => {
                if self.fetching || self.all.is_empty() {
                    return Task::none();
                }
                self.fetching = true;
                let generation = self.generation;
                let limit = (self.all.len() as u64).max(PAGE_SIZE);
                let filter = self.filter();
                let key = self.key.clone();
                let query = self.query.clone();
                cosmic::task::future(async move {
                    let page = fetch_page(&key, &query, &filter, 0, limit).await;
                    Message::List(key, Msg::Page { generation, reset: true, page })
                })
            }
        }
    }

    pub fn update(&mut self, m: Msg) -> (Task, Vec<String>) {
        match m {
            Msg::Page { generation, reset, page } => {
                if generation != self.generation {
                    return (Task::none(), Vec::new());
                }
                self.fetching = false;
                self.loading = false;
                let Some(page) = page else {
                    return (Task::none(), Vec::new());
                };
                self.total = page.total;
                if reset {
                    self.set_providers(page.providers);
                    self.all = page.items;
                } else {
                    self.all.extend(page.items);
                }
                self.items = self.all.clone();
                (Task::none(), self.icon_urls())
            }
            Msg::All { generation, packages } => {
                if generation != self.generation {
                    return (Task::none(), Vec::new());
                }
                self.fetching = false;
                self.loading = false;
                if let Some(packages) = packages {
                    self.all = packages;
                    self.apply_local();
                }
                (Task::none(), self.icon_urls())
            }
            Msg::OrderChanged(generation) => {
                if generation != self.generation {
                    return (Task::none(), Vec::new());
                }
                (self.load(true), Vec::new())
            }
            Msg::Provider(i) => {
                self.provider = i;
                self.filters_changed()
            }
            Msg::State(i) => {
                self.state = i;
                self.filters_changed()
            }
            Msg::Sort(i) => {
                self.sort = i;
                self.filters_changed()
            }
            Msg::Filter(text) => {
                self.query = text;
                self.apply_local();
                (Task::none(), self.icon_urls())
            }
            Msg::Scrolled(viewport) => {
                let more = self.mode == Mode::Paged
                    && !self.fetching
                    && (self.all.len() as u64) < self.total
                    && viewport.relative_offset().y >= LOAD_MORE_AT;
                if more {
                    (self.load(false), Vec::new())
                } else {
                    (Task::none(), Vec::new())
                }
            }
            Msg::CheckForUpdates => {
                self.loading = true;
                runtime::spawn(async move {
                    if let Some(proxy) = runtime::proxy().await {
                        if let Err(e) = proxy.refresh_catalog().await {
                            tracing::warn!("refresh_catalog failed: {e}");
                        }
                    }
                });
                (self.load(true), Vec::new())
            }
        }
    }

    fn filters_changed(&mut self) -> (Task, Vec<String>) {
        match self.mode {
            Mode::Paged => (self.load(true), Vec::new()),
            Mode::Local => {
                self.apply_local();
                (Task::none(), self.icon_urls())
            }
        }
    }
}

async fn resolve_icons(mut packages: Vec<Package>) -> Vec<Package> {
    crate::services::images::resolve_packages(&mut packages).await;
    tokio::task::spawn_blocking(move || {
        for pkg in &mut packages {
            pkg.icon_url = Some(crate::services::icons::resolve(
                &pkg.id,
                pkg.icon_url.as_deref(),
            ));
        }
        packages
    })
    .await
    .unwrap_or_default()
}

async fn fetch_all(updates: bool) -> Option<Vec<Package>> {
    let proxy = runtime::proxy().await?;
    let result = if updates {
        runtime::call("load updates", proxy.updates_packages()).await
    } else {
        runtime::call("load installed", proxy.installed_packages()).await
    };
    match result {
        Ok(packages) => Some(resolve_icons(packages).await),
        Err(e) => {
            tracing::warn!("loading the package list failed: {e}");
            None
        }
    }
}

async fn fetch_page(
    key: &ListKey,
    query: &str,
    filter: &SearchFilter,
    offset: u64,
    limit: u64,
) -> Option<PackagePage> {
    let proxy = runtime::proxy().await?;
    let lang = catalog_lang();
    let page = match key {
        ListKey::Category(id) => {
            let cache_key = id.clone();
            let priority = tokio::task::spawn_blocking(move || crate::cache::forge_lists().get(&cache_key))
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            runtime::call(
                "category",
                proxy.category_packages_page(id, &lang, priority, offset, limit),
            )
            .await
        }
        _ => {
            runtime::call(
                "search",
                proxy.search_packages_page(query, &lang, filter, offset, limit),
            )
            .await
        }
    };
    match page {
        Ok(mut page) => {
            page.items = resolve_icons(page.items).await;
            Some(page)
        }
        Err(e) => {
            tracing::warn!("list page failed: {e}");
            None
        }
    }
}

// the curated order is refreshed after the first page is already on screen
fn refresh_order(category: String, generation: u64) -> Task {
    let Some(slug) = crate::services::forge::category_list_slug(&category) else {
        return Task::none();
    };
    cosmic::task::future(async move {
        let Some(list) = crate::services::forge::fetch_list(slug).await else {
            return Message::None;
        };
        let fresh: Vec<String> = list.apps.into_iter().map(|a| a.app_ref).collect();
        let key = category.clone();
        let changed = tokio::task::spawn_blocking(move || {
            let changed = crate::cache::forge_lists().get(&key).as_ref() != Some(&fresh);
            if changed {
                crate::cache::forge_lists().insert(key, fresh);
            }
            changed
        })
        .await
        .unwrap_or(false);
        if changed {
            Message::List(ListKey::Category(category), Msg::OrderChanged(generation))
        } else {
            Message::None
        }
    })
}

impl App {
    pub(crate) fn list(&self, key: &ListKey) -> Option<&PackageList> {
        match key {
            ListKey::Search => Some(&self.search),
            ListKey::Installed => Some(&self.installed),
            ListKey::Updates => Some(&self.updates),
            ListKey::Category(id) => self.categories.get(id),
        }
    }

    fn list_mut(&mut self, key: &ListKey) -> Option<&mut PackageList> {
        match key {
            ListKey::Search => Some(&mut self.search),
            ListKey::Installed => Some(&mut self.installed),
            ListKey::Updates => Some(&mut self.updates),
            ListKey::Category(id) => self.categories.get_mut(id),
        }
    }

    pub(crate) fn package_lists_mut(&mut self) -> impl Iterator<Item = &mut PackageList> {
        [&mut self.search, &mut self.installed, &mut self.updates]
            .into_iter()
            .chain(self.categories.values_mut())
    }

    pub(crate) fn update_list(&mut self, key: ListKey, m: Msg) -> Task {
        if let Msg::Scrolled(viewport) = &m {
            self.page_scrolled(viewport.absolute_offset().y);
        }
        let Some(list) = self.list_mut(&key) else {
            return Task::none();
        };
        let (task, icons) = list.update(m);
        Task::batch([task, self.images.request(icons)])
    }

    pub(crate) fn reload_lists(&mut self) -> Task {
        let mut tasks = Vec::new();
        for list in self.package_lists_mut() {
            let loaded = !list.all.is_empty() || list.mode == Mode::Local && !list.loading;
            if loaded {
                tasks.push(list.refresh());
            }
        }
        Task::batch(tasks)
    }

    pub(crate) fn prefetch_category(&mut self, category: Category) -> Task {
        if self.categories.contains_key(&category.id) {
            return Task::none();
        }
        let id = category.id.clone();
        let mut list = PackageList::new(ListKey::Category(id.clone()));
        list.category = Some(category);
        let task = list.load(true);
        self.categories.insert(id, list);
        task
    }

    // pub(crate) fn open_category(&mut self, category: Category) -> Task {
    //     let id = category.id.clone();
    //     let task = self.prefetch_category(category);
    //     Task::batch([task, self.navigate(Page::Category(id))])
    // }

    pub(crate) fn view_list(&self, key: &ListKey) -> Element<'_, Message> {
        let Some(list) = self.list(key) else {
            return widget::Space::new().width(Length::Fill).height(Length::Fill).into();
        };
        let spacing = cosmic::theme::spacing();
        let wrap = {
            let key = key.clone();
            move |m: Msg| Message::List(key.clone(), m)
        };

        let mut toolbar = widget::row::with_capacity(5)
            .spacing(spacing.space_xs)
            .align_y(Alignment::Center);
        if *key == ListKey::Search {
            let w = wrap.clone();
            toolbar = toolbar.push(widget::dropdown(
                &list.provider_labels,
                Some(list.provider),
                move |i| w(Msg::Provider(i)),
            ));
            let w = wrap.clone();
            toolbar = toolbar.push(widget::dropdown(
                &self.labels.states,
                Some(list.state),
                move |i| w(Msg::State(i)),
            ));
            let w = wrap.clone();
            toolbar = toolbar.push(widget::dropdown(
                &self.labels.sorts,
                Some(list.sort),
                move |i| w(Msg::Sort(i)),
            ));
        }
        toolbar = toolbar.push(widget::space::horizontal());
        if !list.loading && !(list.items.is_empty() && list.total == 0) {
            toolbar = toolbar.push(widget::text::body(trn!("%1 app", "%1 apps", list.total)));
        }
        if *key == ListKey::Installed {
            let w = wrap.clone();
            toolbar = toolbar.push(
                widget::search_input(tr!("Search apps..."), &list.query)
                    .width(Length::Fixed(240.0))
                    .on_input(move |t| w(Msg::Filter(t)))
                    .on_clear(wrap(Msg::Filter(String::new()))),
            );
        }

        let header = list.category.as_ref().map(|category| {
            ui::category_header(tr_dynamic(&category.label), &category.icon_name, &category.color)
        });
        let inset = spacing.space_l - spacing.space_s;
        let mut column = widget::column::with_capacity(3)
            .spacing(spacing.space_xs)
            .padding([0, inset, spacing.space_l, inset])
            .max_width(ui::CONTENT_WIDTH + 2.0 * f32::from(spacing.space_s))
            .push(widget::container(toolbar).padding([0, spacing.space_s]));
        let mut page = widget::column::with_capacity(3).push_maybe(header);

        if list.items.is_empty() {
            let status = if list.loading {
                ui::conveyor_loader(self.anim_phase())
            } else {
                let (icon, text) = match key {
                    ListKey::Installed => ("view-list-details-symbolic", tr!("Nothing installed yet")),
                    ListKey::Category(_) => ("edit-find-symbolic", tr!("No apps found in this category")),
                    _ => ("edit-find-symbolic", tr!("Search for apps to install")),
                };
                ui::placeholder(icon, text, None)
            };
            return page
                .height(Length::Fill)
                .push(widget::container(column).center_x(Length::Fill))
                .push(status)
                .into();
        }
        let cards: Vec<Element<'_, Message>> = list.items.iter().map(|pkg| self.package_card(pkg, *key == ListKey::Installed)).collect();
        column = column.push(ui::grid_columns(cards, self.columns(ui::GRID_CARD_MIN_WIDTH), spacing.space_s));
        if list.fetching && !list.loading {
            column = column.push(
                widget::container(widget::progress_bar::indeterminate_circular().size(24.0))
                    .center_x(Length::Fill),
            );
        }
        page = page.push(widget::container(column).center_x(Length::Fill));

        let w = wrap.clone();
        widget::scrollable(page)
            .id(ui::page_scroll_id())
            .on_scroll(move |v| w(Msg::Scrolled(v)))
            .height(Length::Fill)
            .into()
    }

    fn package_card<'a>(&'a self, pkg: &'a Package, allow_remove: bool) -> Element<'a, Message> {
        let card = Card {
            id: pkg.id.clone(),
            name: pkg.name.clone(),
            summary: pkg.description.clone(),
            icon_url: pkg.icon_url.clone().unwrap_or_default(),
            installed: pkg.installed,
        };
        self.prefetching(
            ui::grid_card(
                &self.images,
                &card,
                self.tx.active_for(&pkg.id),
                None,
                allow_remove,
                Message::OpenApp(Seed::card(&card)),
            ),
            Hover::App(pkg.id.clone()),
        )
    }
}

pub fn tr_dynamic(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    gettextrs::gettext(text)
}
