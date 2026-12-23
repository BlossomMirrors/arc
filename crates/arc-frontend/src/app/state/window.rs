use crate::app::{App, Message, Task};
use crate::runtime;
use cosmic::cosmic_config::{self, ConfigGet, ConfigSet};
use cosmic::iced::{window, Size};
use cosmic::{Application, ApplicationExt};
use std::os::unix::process::CommandExt;
use std::time::Duration;

const DEFAULT_SIZE: Size = Size::new(1188.0, 792.0);
const MIN_SIZE: Size = Size::new(810.0, 576.0);
const SAVE_DELAY: Duration = Duration::from_millis(500);
// a window that waits hidden for its deep link page shows up anyway after this long
pub const SHOW_FALLBACK: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct WindowState {
    pub open: Option<window::Id>,
    pub waiting: bool,
    pub size: Size,
    save_token: u64,
    maximize_pending: bool,
}

fn config() -> Option<cosmic_config::Config> {
    cosmic_config::Config::new(App::APP_ID, 1).ok()
}

impl App {
    pub(crate) fn show_window(&mut self, token: Option<String>) -> Task {
        self.window.waiting = false;
        if self.window.open.is_some() {
            return match token {
                Some(token) => cosmic::task::message(cosmic::Action::Cosmic(
                    cosmic::app::Action::Activate(token),
                )),
                None => Task::none(),
            };
        }
        let config = config();
        let width = config.as_ref().and_then(|c| c.get::<f32>("width").ok()).unwrap_or(0.0);
        let height = config.as_ref().and_then(|c| c.get::<f32>("height").ok()).unwrap_or(0.0);
        let size = if width > 0.0 && height > 0.0 {
            Size::new(width.max(MIN_SIZE.width), height.max(MIN_SIZE.height))
        } else {
            DEFAULT_SIZE
        };
        self.window.maximize_pending = config
            .as_ref()
            .and_then(|c| c.get::<bool>("maximized").ok())
            .unwrap_or(false);
        self.window.size = size;
        let mut settings = window::Settings {
            size,
            min_size: Some(MIN_SIZE),
            decorations: false,
            exit_on_close_request: true,
            ..Default::default()
        };
        settings.platform_specific.application_id = App::APP_ID.to_string();
        let (id, open) = window::open(settings);
        self.window.open = Some(id);
        self.core.set_main_window_id(Some(id));
        let title = self.set_window_title(crate::tr!("Arc Store"), id);
        Task::batch([
            open.map(move |id| cosmic::Action::App(Message::WindowOpened(id, token.clone()))),
            title,
        ])
    }

    pub(crate) fn window_opened(&mut self, id: window::Id, token: Option<String>) -> Task {
        let mut tasks = vec![self.set_frontend_visible(), self.enter_page()];
        if self.standby {
            tasks.push(self.refresh_home());
        }
        if std::mem::take(&mut self.window.maximize_pending) {
            tasks.push(self.core.maximize(Some(id), true));
        }
        if let Some(token) = token {
            tasks.push(cosmic::task::message(cosmic::Action::Cosmic(
                cosmic::app::Action::Activate(token),
            )));
        }
        Task::batch(tasks)
    }

    pub(crate) fn window_resized(&mut self, id: window::Id, size: Size) -> Task {
        if self.window.open != Some(id) {
            return Task::none();
        }
        self.window.size = size;
        self.window.save_token += 1;
        let token = self.window.save_token;
        cosmic::task::future(async move {
            tokio::time::sleep(SAVE_DELAY).await;
            Message::SaveWindowState(token)
        })
    }

    // debounced because the wm can report the maximized geometry before the maximized state
    pub(crate) fn save_window_state(&mut self, token: Option<u64>) {
        if token.is_some_and(|t| t != self.window.save_token) || self.window.open.is_none() {
            return;
        }
        if self.window.maximize_pending {
            return;
        }
        let Some(config) = config() else {
            return;
        };
        if self.core.window.is_maximized {
            let _ = config.set("maximized", true);
        } else {
            let _ = config.set("maximized", false);
            let _ = config.set("width", self.window.size.width);
            let _ = config.set("height", self.window.size.height);
        }
    }

    pub(crate) fn window_closed(&mut self, id: window::Id) -> Task {
        if self.window.open != Some(id) {
            return Task::none();
        }
        self.save_window_state(None);
        self.window.open = None;
        self.core.set_main_window_id(None);
        if crate::services::autostart::is_enabled() {
            return_to_standby();
        }
        cosmic::iced::exit()
    }

    pub(crate) fn set_frontend_visible(&self) -> Task {
        let visible = self.window.open.is_some();
        runtime::spawn(async move {
            if let Some(proxy) = runtime::proxy().await {
                let _ = proxy.set_frontend_visible(visible).await;
            }
        });
        Task::none()
    }
}

// the process is replaced so the memory of the closed window goes back to the system
fn return_to_standby() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let error = std::process::Command::new(exe)
        .arg(crate::STANDBY_ARG)
        .exec();
    tracing::error!("could not restart into standby: {error}");
}
