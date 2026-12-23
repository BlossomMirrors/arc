mod pages;
mod state;

use pages::{curated, detail, home, links, lists, settings, story};
pub use state::{images, transactions};
use state::{daemon, nav, window};

use crate::activation;
use crate::portal;
use crate::services::deeplink::LaunchIntent;
use crate::services::home::{Card, Category};
use crate::ui;
use crate::tr;
use cosmic::iced::keyboard::{self, key::Named, Key};
use cosmic::iced::{event, mouse, Event, Length, Size, Subscription};
use cosmic::widget::{self, toaster::{Toast, Toasts}};
use cosmic::{Application, Core, Element};
use lists::{ListKey, PackageList};
pub use nav::Page;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub type Task = cosmic::app::Task<Message>;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(220);
const HERO_TICK: Duration = Duration::from_millis(100);

pub struct Flags {
    pub standby: bool,
    pub intent: Option<LaunchIntent>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AppRef {
    pub id: String,
    pub name: String,
    pub icon: String,
}

impl AppRef {
    pub fn with_installed(self, installed: bool) -> Seed {
        Seed { app: self, summary: String::new(), installed }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub app: AppRef,
    pub summary: String,
    pub installed: bool,
}

impl Seed {
    pub fn id(id: &str) -> Self {
        Self {
            app: AppRef { id: id.to_string(), ..Default::default() },
            ..Default::default()
        }
    }

    pub fn card(card: &Card) -> Self {
        Self {
            app: AppRef {
                id: card.id.clone(),
                name: card.name.clone(),
                icon: card.icon_url.clone(),
            },
            summary: card.summary.clone(),
            installed: card.installed,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Dialog {
    Remove { app: AppRef, delete_data: bool },
    Eula { app: AppRef, url: String },
    AddRemote { name: String, url: String },
    RemoveRemote(String),
    ForceUpdate,
    RestartDaemon,
}

pub struct Labels {
    pub states: Vec<String>,
    pub sorts: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    None,
    Batch(Vec<Message>),
    NavTab(Page),
    NavCategory(Category),
    Navigate(Page),
    OpenApp(Seed),
    // OpenCategory(Category),
    Back,
    Forward,
    SearchInput(String),
    SearchClear,
    SearchDebounced(u64),
    TypeAhead(String),
    FocusSearch,
    OpenUrl(String),
    OpenDialog(Dialog),
    CloseDialog,
    RemoveData(bool),
    RemoteName(String),
    RemoteUrl(String),
    CloseToast(widget::ToastId),
    ImageLoaded(String, images::Loaded),
    ImageBlurred(String, cosmic::widget::image::Handle),
    Daemon(daemon::Event),
    Tx(transactions::Msg),
    Home(home::Msg),
    List(ListKey, lists::Msg),
    Detail(detail::Msg),
    Curated(curated::Msg),
    Story(story::Msg),
    Settings(settings::Msg),
    Activation(activation::Request),
    Appearance(portal::Appearance),
    IntentResolved(links::Resolved),
    ShowFallback,
    WindowOpened(cosmic::iced::window::Id, Option<String>),
    WindowResized(cosmic::iced::window::Id, Size),
    WindowClosed(cosmic::iced::window::Id),
    SaveWindowState(u64),
    PageScrolled(f32),
    Frame,
}

pub struct App {
    core: Core,
    nav: nav::Nav,
    window: window::WindowState,
    standby: bool,
    images: images::Images,
    tx: transactions::Transactions,
    home: home::Home,
    search: PackageList,
    installed: PackageList,
    updates: PackageList,
    categories: HashMap<String, PackageList>,
    details: HashMap<String, detail::Detail>,
    prefetch: detail::Prefetch,
    leftover: Vec<String>,
    leftover_busy: bool,
    lightbox: Option<usize>,
    curated: HashMap<String, curated::Curated>,
    stories: HashMap<String, story::Story>,
    settings: settings::SettingsPage,
    dialog: Option<Dialog>,
    toasts: Toasts<Message>,
    search_text: String,
    search_id: widget::Id,
    search_token: u64,
    labels: Labels,
    page_entered: Instant,
    scroll_offsets: Vec<(Page, f32)>,
    pending_token: Option<String>,
}

fn is_intent_page(intent: &Option<LaunchIntent>) -> bool {
    intent.as_ref().is_some_and(LaunchIntent::opens_page)
}

impl App {
    fn toast(&mut self, text: String) -> Task {
        self.toasts.push(Toast::new(text)).map(cosmic::Action::App)
    }

    fn navigate(&mut self, page: Page) -> Task {
        let changed = match page {
            Page::Home | Page::Search | Page::Installed | Page::Downloads | Page::Settings => {
                self.nav.open_tab(page)
            }
            page => self.nav.push(page),
        };
        if !changed {
            return Task::none();
        }
        self.page_changed(true)
    }

    fn page_changed(&mut self, to_top: bool) -> Task {
        self.lightbox = None;
        self.page_entered = Instant::now();
        let pages: Vec<Page> = self.nav.pages().cloned().collect();
        self.details
            .retain(|id, _| pages.iter().any(|p| matches!(p, Page::Detail(d) if d == id)));
        self.stories
            .retain(|id, _| pages.iter().any(|p| matches!(p, Page::Story(s) if s == id)));
        self.categories
            .retain(|id, _| pages.iter().any(|p| matches!(p, Page::Category(c) if c == id)));
        self.scroll_offsets.retain(|(page, _)| pages.contains(page));
        if self.nav.tab() != &Page::Search {
            self.search_text.clear();
        }
        let offset = match to_top {
            true => 0.0,
            false => self
                .scroll_offsets
                .iter()
                .find(|(page, _)| page == self.nav.current())
                .map_or(0.0, |(_, offset)| *offset),
        };
        let tasks = vec![self.enter_page(), ui::scroll_page_to(offset)];
        if self.core.is_condensed() {
            self.core.nav_bar_set_toggled(false);
        }
        Task::batch(tasks)
    }

    fn page_scrolled(&mut self, offset: f32) {
        let current = self.nav.current().clone();
        match self.scroll_offsets.iter_mut().find(|(page, _)| *page == current) {
            Some(entry) => entry.1 = offset,
            None => self.scroll_offsets.push((current, offset)),
        }
    }

    fn enter_page(&mut self) -> Task {
        match self.nav.current().clone() {
            Page::Home => self.request_home_images(),
            Page::Search => Task::none(),
            Page::Installed => self.installed.load(true),
            Page::Downloads => self.updates.load(true),
            Page::Settings => settings::load_remotes(),
            Page::List(slug) => self.load_curated(&slug),
            Page::Category(id) => match self.categories.get(&id) {
                Some(list) => {
                    let urls: Vec<String> = list.items.iter().filter_map(|p| p.icon_url.clone()).collect();
                    self.images.request(urls)
                }
                None => Task::none(),
            },
            Page::Detail(id) => match self.details.get(&id) {
                Some(d) => {
                    let urls: Vec<String> = std::iter::once(d.data.icon_url.clone())
                        .chain(d.data.screenshots.iter().cloned())
                        .collect();
                    self.images.request(urls)
                }
                None => {
                    self.nav.back();
                    self.open_app(Seed::id(&id))
                }
            },
            Page::Story(id) => self.load_story(&id),
            Page::Flatpakref(_) | Page::AddRepo(_) | Page::InstallFile(_) => Task::none(),
        }
    }

    fn content_width(&self) -> f32 {
        let nav = if self.core.nav_bar_active() && !self.core.is_condensed() {
            ui::NAV_WIDTH
        } else {
            0.0
        };
        (self.window.size.width - nav - 2.0 * ui::PAGE_PADDING).max(0.0)
    }

    fn columns(&self, min_width: f32) -> usize {
        let spacing = cosmic::theme::spacing().space_s as f32;
        let width = self.content_width().min(ui::CONTENT_WIDTH);
        (((width + spacing) / (min_width + spacing)).floor() as usize).max(1)
    }

    fn anim_phase(&self) -> f32 {
        self.page_entered.elapsed().as_secs_f32()
    }

    fn animating(&self) -> bool {
        if self.window.open.is_none() {
            return false;
        }
        match self.nav.current() {
            Page::Home => {
                (self.home.loading && self.home.sections.is_empty())
                    || self.home.sections.iter().any(|s| s.loading)
                    || self.home.heroes.values().any(|h| h.transition() < 1.0)
            }
            Page::Search => self.search.loading,
            Page::Installed => self.installed.loading,
            Page::Downloads => self.updates.loading || !self.tx.history_loaded,
            Page::Category(id) => self.categories.get(id).is_some_and(|l| l.loading),
            Page::Detail(id) => self.details.get(id).is_none_or(|d| d.loading || d.refining),
            Page::List(slug) => self.curated.get(slug).is_none_or(|l| l.loading),
            Page::Story(id) => self.stories.get(id).is_none_or(|s| s.loading),
            _ => false,
        }
    }

    fn search_changed(&mut self, text: String) -> Task {
        self.search_text = text;
        self.search_token += 1;
        let mut tasks = Vec::new();
        if !self.search_text.trim().is_empty() && self.nav.current() != &Page::Search {
            tasks.push(self.navigate(Page::Search));
        }
        let token = self.search_token;
        tasks.push(cosmic::task::future(async move {
            tokio::time::sleep(SEARCH_DEBOUNCE).await;
            Message::SearchDebounced(token)
        }));
        Task::batch(tasks)
    }

    fn activate(&mut self, request: activation::Request) -> Task {
        let intent = crate::services::deeplink::parse_args(&request.args);
        let Some(intent) = intent.filter(LaunchIntent::opens_page) else {
            return self.show_window(request.token);
        };
        let resolve = links::resolve(intent);
        if self.window.open.is_some() {
            return Task::batch([resolve, self.show_window(request.token)]);
        }
        self.window.waiting = true;
        self.pending_token = request.token;
        Task::batch([resolve, show_fallback()])
    }
}

fn show_fallback() -> Task {
    cosmic::task::future(async move {
        tokio::time::sleep(window::SHOW_FALLBACK).await;
        Message::ShowFallback
    })
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;

    const APP_ID: &'static str = "org.blossomos.Arc";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, flags: Flags) -> (Self, Task) {
        let mut app = App {
            core,
            nav: nav::Nav::default(),
            window: window::WindowState::default(),
            standby: flags.standby,
            images: images::Images::default(),
            tx: transactions::Transactions::default(),
            home: home::Home::default(),
            search: PackageList::new(ListKey::Search),
            installed: PackageList::new(ListKey::Installed),
            updates: PackageList::new(ListKey::Updates),
            categories: HashMap::new(),
            details: HashMap::new(),
            prefetch: detail::Prefetch::default(),
            leftover: Vec::new(),
            leftover_busy: false,
            lightbox: None,
            curated: HashMap::new(),
            stories: HashMap::new(),
            settings: settings::SettingsPage::default(),
            dialog: None,
            toasts: Toasts::new(Message::CloseToast),
            search_text: String::new(),
            search_id: widget::Id::unique(),
            search_token: 0,
            labels: Labels {
                states: vec![tr!("Everything"), tr!("Installed"), tr!("Not installed")],
                sorts: vec![tr!("Relevance"), tr!("Name A-Z")],
            },
            page_entered: Instant::now(),
            scroll_offsets: Vec::new(),
            pending_token: None,
        };
        app.search.loading = false;
        let mut tasks = vec![app.load_home()];
        if is_intent_page(&flags.intent) {
            app.window.waiting = true;
            if let Some(intent) = flags.intent {
                tasks.push(links::resolve(intent));
            }
            tasks.push(show_fallback());
        } else if !flags.standby {
            tasks.push(app.show_window(None));
        }
        (app, Task::batch(tasks))
    }

    fn nav_bar(&self) -> Element<'_, cosmic::Action<Message>> {
        let categories = crate::services::home::build_categories();
        let tab = match self.nav.current() {
            page @ Page::Category(id) if categories.iter().any(|c| &c.id == id) => page,
            _ => self.nav.tab(),
        };
        let badge = self.tx.active_count() + self.tx.updates_count as usize;
        let mut items: Vec<Element<'_, Message>> = vec![ui::nav_item(
            "go-home-symbolic",
            tr!("Home"),
            None,
            *tab == Page::Home,
            Message::NavTab(Page::Home),
        )];
        items.push(ui::nav_divider());
        for category in categories {
            let selected = matches!(tab, Page::Category(id) if *id == category.id);
            items.push(self.prefetching(
                ui::nav_list_item(
                    &category.icon_name,
                    &category.color,
                    lists::tr_dynamic(&category.label),
                    selected,
                    Message::NavCategory(category.clone()),
                ),
                detail::Hover::Category(category),
            ));
        }
        items.push(ui::nav_divider());
        items.push(ui::nav_item(
            "drive-harddisk-symbolic",
            tr!("Installed"),
            None,
            *tab == Page::Installed,
            Message::NavTab(Page::Installed),
        ));
        items.push(ui::nav_item(
            "download-symbolic",
            tr!("Downloads"),
            (badge > 0).then_some((badge, self.tx.active_count() > 0)),
            *tab == Page::Downloads,
            Message::NavTab(Page::Downloads),
        ));
        items.push(ui::nav_item(
            "settings-configure-symbolic",
            tr!("Settings"),
            None,
            *tab == Page::Settings,
            Message::NavTab(Page::Settings),
        ));
        ui::nav_bar(items).map(cosmic::Action::App)
    }

    fn nav_bar_enabled(&self) -> bool {
        true
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        vec![
            ui::icon_tooltip_button(
                "go-previous-symbolic",
                tr!("Back (Alt+Left)"),
                self.nav.can_back().then_some(Message::Back),
            ),
            ui::icon_tooltip_button(
                "go-next-symbolic",
                tr!("Forward (Alt+Right)"),
                self.nav.can_forward().then_some(Message::Forward),
            ),
        ]
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        vec![widget::search_input(tr!("Search apps..."), &self.search_text)
            .id(self.search_id.clone())
            .width(Length::Fixed(280.0))
            .on_input(Message::SearchInput)
            .on_submit(|_| Message::SearchDebounced(u64::MAX))
            .on_clear(Message::SearchClear)
            .into()]
    }

    fn view(&self) -> Element<'_, Message> {
        let page: Element<'_, Message> = match self.nav.current() {
            Page::Home => self.view_home(),
            Page::Search => self.view_list(&ListKey::Search),
            Page::Installed => self.view_list(&ListKey::Installed),
            Page::Category(id) => self.view_list(&ListKey::Category(id.clone())),
            Page::Downloads => self.view_downloads(),
            Page::Settings => self.view_settings(),
            Page::List(slug) => self.view_curated(slug),
            Page::Detail(id) => self.view_detail(id),
            Page::Story(id) => self.view_story(id),
            Page::Flatpakref(link) => self.view_flatpakref(link),
            Page::AddRepo(link) => self.view_add_repo(link),
            Page::InstallFile(link) => self.view_install_file(link),
        };
        widget::toaster(&self.toasts, page)
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        if let Some(lightbox) = self.view_lightbox() {
            return Some(lightbox);
        }
        let dialog = match self.dialog.as_ref()? {
            Dialog::Remove { app, delete_data } => widget::dialog()
                .title(tr!("Remove %1?", app.name))
                .body(tr!("The application will be uninstalled from your system."))
                .control(widget::checkbox(*delete_data).label(tr!("Also delete app data")).on_toggle(Message::RemoveData))
                .primary_action(
                    widget::button::destructive(tr!("Remove"))
                        .on_press(Message::Tx(transactions::Msg::ConfirmRemove(app.clone(), *delete_data))),
                )
                .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog)),
            Dialog::Eula { app, url } => widget::dialog()
                .title(tr!("License Agreement"))
                .body(tr!(
                    "%1 requires you to accept its End User License Agreement before installing.",
                    app.name
                ))
                .control(
                    widget::button::link(tr!("Read License Agreement"))
                        .on_press(Message::OpenUrl(url.clone())),
                )
                .primary_action(widget::button::suggested(tr!("Accept & Install")).on_press(Message::Batch(vec![
                    Message::CloseDialog,
                    Message::Tx(transactions::Msg::Install(app.clone())),
                ])))
                .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog)),
            Dialog::AddRemote { name, url } => {
                let mut add = widget::button::suggested(tr!("Add Repository"));
                if !name.trim().is_empty() && !url.trim().is_empty() {
                    add = add.on_press(Message::Settings(settings::Msg::AddRemote(
                        name.trim().to_string(),
                        url.trim().to_string(),
                    )));
                }
                widget::dialog()
                    .title(tr!("Add Repository"))
                    .control(
                        widget::column::with_capacity(2)
                            .spacing(cosmic::theme::spacing().space_s)
                            .push(widget::text_input(tr!("Name"), name).label(tr!("Name")).on_input(Message::RemoteName))
                            .push(widget::text_input(tr!("URL"), url).label(tr!("URL")).on_input(Message::RemoteUrl)),
                    )
                    .primary_action(add)
                    .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog))
            }
            Dialog::RemoveRemote(name) => widget::dialog()
                .title(tr!("Remove %1?", name))
                .body(tr!(
                    "Apps installed from this repository keep working, but it will no longer offer updates or new installs."
                ))
                .primary_action(
                    widget::button::destructive(tr!("Remove"))
                        .on_press(Message::Settings(settings::Msg::RemoveRemote(name.clone()))),
                )
                .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog)),
            Dialog::ForceUpdate => widget::dialog()
                .title(tr!("Force update now?"))
                .body(tr!("Runs flatpak update directly, bypassing the daemon and its progress tracking."))
                .primary_action(
                    widget::button::suggested(tr!("Update")).on_press(Message::Settings(settings::Msg::ForceUpdate)),
                )
                .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog)),
            Dialog::RestartDaemon => widget::dialog()
                .title(tr!("Restart the daemon?"))
                .body(tr!("Cancels every running install, remove and update right now."))
                .primary_action(
                    widget::button::destructive(tr!("Restart"))
                        .on_press(Message::Settings(settings::Msg::RestartDaemon)),
                )
                .secondary_action(widget::button::standard(tr!("Cancel")).on_press(Message::CloseDialog)),
        };
        Some(dialog.into())
    }

    fn on_escape(&mut self) -> Task {
        if self.lightbox.is_some() {
            self.lightbox = None;
        } else if self.dialog.is_some() {
            self.dialog = None;
        }
        Task::none()
    }

    fn on_close_requested(&self, id: cosmic::iced::window::Id) -> Option<Message> {
        Some(Message::WindowClosed(id))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            Subscription::run(activation::requests).map(Message::Activation),
            Subscription::run(portal::appearance).map(Message::Appearance),
            Subscription::run(daemon::events),
            cosmic::iced::window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
            event::listen_with(|event, status, _| match (event, status) {
                (Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, text, .. }), status) => {
                    match key {
                        Key::Named(Named::ArrowLeft) if modifiers.alt() => Some(Message::Back),
                        Key::Named(Named::ArrowRight) if modifiers.alt() => Some(Message::Forward),
                        Key::Character(c) if modifiers.control() && c.as_str() == "f" => {
                            Some(Message::FocusSearch)
                        }
                        _ if status == event::Status::Ignored
                            && !modifiers.control()
                            && !modifiers.alt()
                            && !modifiers.logo() =>
                        {
                            text.filter(|t| t.chars().all(|c| !c.is_control()) && !t.trim().is_empty())
                                .map(|t| Message::TypeAhead(t.to_string()))
                        }
                        _ => None,
                    }
                }
                (Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)), _) => Some(Message::Back),
                (Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)), _) => {
                    Some(Message::Forward)
                }
                _ => None,
            }),
        ];
        if self.animating() {
            subscriptions.push(cosmic::iced::window::frames().map(|_| Message::Frame));
        }
        if self.window.open.is_some() && self.nav.current() == &Page::Home && self.home.has_hero() {
            subscriptions.push(cosmic::iced::time::every(HERO_TICK).map(|_| Message::Home(home::Msg::HeroTick)));
        }
        if self.home.wants_retry() {
            subscriptions.push(
                cosmic::iced::time::every(home::Home::retry_interval()).map(|_| Message::Home(home::Msg::Retry)),
            );
        }
        Subscription::batch(subscriptions)
    }

    fn update(&mut self, message: Message) -> Task {
        match message {
            Message::None | Message::Frame => Task::none(),
            Message::PageScrolled(offset) => {
                self.page_scrolled(offset);
                Task::none()
            }
            Message::Batch(messages) => {
                Task::batch(messages.into_iter().map(|m| self.update(m)).collect::<Vec<_>>())
            }
            Message::NavTab(page) => self.navigate(page),
            Message::NavCategory(category) => {
                let page = Page::Category(category.id.clone());
                let task = self.prefetch_category(category);
                if self.nav.open_tab(page) {
                    Task::batch([task, self.page_changed(true)])
                } else {
                    task
                }
            }
            Message::Navigate(page) => self.navigate(page),
            Message::OpenApp(seed) => self.open_app(seed),
            // Message::OpenCategory(category) => self.open_category(category),
            Message::Back => {
                if self.nav.back() {
                    self.page_changed(false)
                } else {
                    Task::none()
                }
            }
            Message::Forward => {
                if self.nav.forward() {
                    self.page_changed(false)
                } else {
                    Task::none()
                }
            }
            Message::SearchInput(text) => self.search_changed(text),
            Message::SearchClear => self.search_changed(String::new()),
            Message::TypeAhead(text) => {
                let mut value = self.search_text.clone();
                value.push_str(&text);
                Task::batch([
                    self.search_changed(value),
                    widget::text_input::focus(self.search_id.clone()),
                    widget::text_input::move_cursor_to_end(self.search_id.clone()),
                ])
            }
            Message::FocusSearch => Task::batch([
                widget::text_input::focus(self.search_id.clone()),
                widget::text_input::select_all(self.search_id.clone()),
            ]),
            Message::SearchDebounced(token) => {
                if token != u64::MAX && token != self.search_token {
                    return Task::none();
                }
                let query = self.search_text.trim().to_string();
                if query == self.search.query && !self.search.items.is_empty() {
                    return Task::none();
                }
                self.search.query = query;
                self.search.load(true)
            }
            Message::OpenUrl(url) => {
                if let Err(e) = open::that_detached(&url) {
                    tracing::warn!("failed to open {url}: {e}");
                }
                Task::none()
            }
            Message::OpenDialog(dialog) => {
                self.dialog = Some(dialog);
                Task::none()
            }
            Message::CloseDialog => {
                self.dialog = None;
                Task::none()
            }
            Message::RemoveData(on) => {
                if let Some(Dialog::Remove { delete_data, .. }) = &mut self.dialog {
                    *delete_data = on;
                }
                Task::none()
            }
            Message::RemoteName(text) => {
                if let Some(Dialog::AddRemote { name, .. }) = &mut self.dialog {
                    *name = text;
                }
                Task::none()
            }
            Message::RemoteUrl(text) => {
                if let Some(Dialog::AddRemote { url, .. }) = &mut self.dialog {
                    *url = text;
                }
                Task::none()
            }
            Message::CloseToast(id) => {
                self.toasts.remove(id);
                Task::none()
            }
            Message::ImageLoaded(url, loaded) => self.images.loaded(url, loaded),
            Message::ImageBlurred(url, handle) => {
                self.images.store_blurred(url, handle);
                Task::none()
            }
            Message::Daemon(event) => self.on_daemon_event(event),
            Message::Tx(m) => self.update_tx(m),
            Message::Home(m) => self.update_home(m),
            Message::List(key, m) => self.update_list(key, m),
            Message::Detail(m) => self.update_detail(m),
            Message::Curated(m) => self.update_curated(m),
            Message::Story(m) => self.update_story(m),
            Message::Settings(m) => self.update_settings(m),
            Message::Activation(request) => self.activate(request),
            Message::Appearance(appearance) => cosmic::command::set_theme(portal::theme(appearance)),
            Message::IntentResolved(resolved) => {
                let task = self.apply_intent(resolved);
                if self.window.waiting {
                    let token = self.pending_token.take();
                    return Task::batch([task, self.show_window(token)]);
                }
                task
            }
            Message::ShowFallback => {
                if self.window.waiting {
                    let token = self.pending_token.take();
                    return self.show_window(token);
                }
                Task::none()
            }
            Message::WindowOpened(id, token) => self.window_opened(id, token),
            Message::WindowResized(id, size) => self.window_resized(id, size),
            Message::WindowClosed(id) => self.window_closed(id),
            Message::SaveWindowState(token) => {
                self.save_window_state(Some(token));
                Task::none()
            }
        }
    }
}
