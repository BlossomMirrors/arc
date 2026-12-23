use crate::app::{App, Dialog, Message, Page, Task};
use crate::runtime;
use crate::services::autostart;
use crate::tr;
use crate::ui;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, settings};
use cosmic::Element;
use libarc::{RemoteInfo, Settings};
use std::fs;

pub struct SettingsPage {
    pub settings: Settings,
    pub preload: bool,
    pub remotes: Vec<RemoteInfo>,
    pub remotes_loading: bool,
}

impl Default for SettingsPage {
    fn default() -> Self {
        Self {
            settings: Settings::load(),
            preload: autostart::is_enabled(),
            remotes: Vec::new(),
            remotes_loading: true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    AutoUpdates(bool),
    SecurityWarnings(bool),
    Preload(bool),
    ConcurrentDownloads(u32),
    Remotes(Vec<RemoteInfo>),
    AddRemote(String, String),
    AddFlatpakrepo(String),
    RemoveRemote(String),
    ForceUpdate,
    RestartDaemon,
    ClearIconCache,
    Result { message: String, reload: bool },
    DaemonRestarted,
    IconCacheCleared,
}

fn wrap(m: Msg) -> Message {
    Message::Settings(m)
}

fn result(message: impl Into<String>, reload: bool) -> Message {
    wrap(Msg::Result { message: message.into(), reload })
}

pub fn load_remotes() -> Task {
    cosmic::task::future(async move {
        let remotes = match runtime::proxy().await {
            Some(proxy) => proxy.remotes().await.unwrap_or_default(),
            None => Vec::new(),
        };
        wrap(Msg::Remotes(remotes))
    })
}

fn find_running_daemon_exe() -> Option<std::path::PathBuf> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim() != "arc-daemon" {
            continue;
        }
        if let Ok(exe) = fs::read_link(entry.path().join("exe")) {
            return Some(exe);
        }
    }
    None
}

async fn restart_daemon() -> Message {
    let daemon_path = find_running_daemon_exe()
        .unwrap_or_else(|| std::path::PathBuf::from("/usr/bin/arc-daemon"));
    let _ = tokio::process::Command::new("pkill")
        .args(["-x", "arc-daemon"])
        .status()
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let spawned = std::process::Command::new("setsid")
        .arg("--fork")
        .arg(&daemon_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if let Err(e) = spawned {
        return result(format!("Failed to start {}: {e}", daemon_path.display()), false);
    }
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let Ok(proxy) = libarc::connect().await else {
            continue;
        };
        let ready = tokio::time::timeout(std::time::Duration::from_secs(2), proxy.list_installed())
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false);
        if ready {
            runtime::invalidate_proxy();
            return wrap(Msg::DaemonRestarted);
        }
    }
    result("Daemon restart timed out", false)
}

impl App {
    fn save_settings(&mut self) -> Task {
        let settings = &mut self.settings.settings;
        settings.concurrent_downloads = settings.concurrent_downloads.max(1);
        if let Err(e) = settings.save() {
            tracing::warn!("failed to save settings: {e}");
        }
        let count = settings.concurrent_downloads;
        runtime::spawn(async move {
            if let Some(proxy) = runtime::proxy().await {
                let _ = proxy.set_concurrent_downloads(count).await;
            }
        });
        Task::none()
    }

    pub(crate) fn update_settings(&mut self, m: Msg) -> Task {
        match m {
            Msg::AutoUpdates(on) => {
                self.settings.settings.auto_updates = on;
                self.save_settings()
            }
            Msg::SecurityWarnings(on) => {
                self.settings.settings.show_security_warnings = on;
                self.save_settings()
            }
            Msg::ConcurrentDownloads(count) => {
                self.settings.settings.concurrent_downloads = count.clamp(1, 16);
                self.save_settings()
            }
            Msg::Preload(on) => {
                self.settings.preload = on;
                if let Err(e) = autostart::set_enabled(on) {
                    tracing::warn!("failed to change the autostart entry: {e}");
                    self.settings.preload = autostart::is_enabled();
                    return self.toast(e.to_string());
                }
                Task::none()
            }
            Msg::Remotes(remotes) => {
                self.settings.remotes = remotes;
                self.settings.remotes_loading = false;
                Task::none()
            }
            Msg::AddRemote(name, url) => {
                self.dialog = None;
                cosmic::task::future(async move {
                    let Some(proxy) = runtime::proxy().await else {
                        return result("Failed to connect to daemon", false);
                    };
                    match proxy.add_remote(&name, &url).await {
                        Ok(true) => result(format!("Added repository {name}"), true),
                        Ok(false) => result(format!("Could not add repository {name}"), false),
                        Err(e) => result(format!("Could not add repository {name}: {e}"), false),
                    }
                })
            }
            Msg::AddFlatpakrepo(content) => {
                let back = self.navigate(Page::Settings);
                let add = cosmic::task::future(async move {
                    let Some(proxy) = runtime::proxy().await else {
                        return result("Failed to connect to daemon", false);
                    };
                    match proxy.add_flatpakrepo(&content).await {
                        Ok(true) => result("Repository added", true),
                        Ok(false) => result("Could not add repository", false),
                        Err(e) => result(format!("Could not add repository: {e}"), false),
                    }
                });
                Task::batch([back, add])
            }
            Msg::RemoveRemote(name) => {
                self.dialog = None;
                cosmic::task::future(async move {
                    let Some(proxy) = runtime::proxy().await else {
                        return result("Failed to connect to daemon", false);
                    };
                    match proxy.remove_remote(&name).await {
                        Ok(true) => result(format!("Removed repository {name}"), true),
                        Ok(false) => result(format!("Could not remove repository {name}"), false),
                        Err(e) => result(format!("Could not remove repository {name}: {e}"), false),
                    }
                })
            }
            Msg::ForceUpdate => {
                self.dialog = None;
                cosmic::task::future(async move {
                    let status = tokio::process::Command::new("flatpak")
                        .args(["update", "-y"])
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .await;
                    match status {
                        Ok(status) if status.success() => result("Update finished", false),
                        Ok(status) => result(format!("flatpak update exited with {status}"), false),
                        Err(e) => result(format!("Failed to run flatpak update: {e}"), false),
                    }
                })
            }
            Msg::RestartDaemon => {
                self.dialog = None;
                cosmic::task::future(restart_daemon())
            }
            Msg::ClearIconCache => cosmic::task::future(async move {
                match tokio::task::spawn_blocking(crate::services::icons::clear_icon_cache).await {
                    Ok(Ok(())) => wrap(Msg::IconCacheCleared),
                    Ok(Err(e)) => result(format!("Failed to clear icon cache: {e}"), false),
                    Err(e) => result(format!("Failed to clear icon cache: {e}"), false),
                }
            }),
            Msg::Result { message, reload } => {
                let toast = self.toast(message);
                if reload {
                    Task::batch([toast, load_remotes()])
                } else {
                    toast
                }
            }
            Msg::DaemonRestarted => Task::batch([
                self.toast("Daemon restarted".to_string()),
                self.reload_home(),
                self.reload_lists(),
                self.set_frontend_visible(),
            ]),
            Msg::IconCacheCleared => {
                self.images.clear();
                Task::batch([
                    self.toast("Icon cache cleared".to_string()),
                    self.reload_home(),
                    self.reload_lists(),
                ])
            }
        }
    }

    pub(crate) fn view_settings(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let s = &self.settings;

        let general = settings::section()
            .title(tr!("General"))
            .add(
                settings::item::builder(tr!("Automatic updates"))
                    .description(tr!("Update installed apps in the background"))
                    .toggler(s.settings.auto_updates, |on| wrap(Msg::AutoUpdates(on))),
            )
            .add(
                settings::item::builder(tr!("Security warnings"))
                    .description(tr!(
                        "Warn before installing third-party software or adding repositories"
                    ))
                    .toggler(s.settings.show_security_warnings, |on| {
                        wrap(Msg::SecurityWarnings(on))
                    }),
            )
            .add(
                settings::item::builder(tr!("Preload store window"))
                    .description(tr!(
                        "Prepare the Arc Store window in the background after login so it opens instantly"
                    ))
                    .toggler(s.preload, |on| wrap(Msg::Preload(on))),
            )
            .add(settings::item::builder(tr!("Concurrent downloads")).control(
                widget::spin_button(
                    s.settings.concurrent_downloads.to_string(),
                    tr!("Concurrent downloads"),
                    s.settings.concurrent_downloads,
                    1,
                    1,
                    16,
                    |v| wrap(Msg::ConcurrentDownloads(v)),
                ),
            ));

        let mut repositories = settings::section().title(tr!("Repositories"));
        if s.remotes_loading {
            repositories = repositories.add(settings::item_row(vec![
                widget::text::body(tr!("Loading...")).into(),
            ]));
        }
        for remote in &s.remotes {
            let tooltip = if remote.protected {
                tr!("Protected system repository")
            } else {
                tr!("Remove repository")
            };
            let on_press = (!remote.protected)
                .then(|| Message::OpenDialog(Dialog::RemoveRemote(remote.name.clone())));
            repositories = repositories.add(
                settings::item::builder(remote.name.clone())
                    .description(remote.url.clone())
                    .control(ui::icon_tooltip_button("delete", tooltip, on_press)),
            );
        }
        repositories = repositories.add(settings::item_row(vec![
            widget::space::horizontal().into(),
            widget::button::standard(tr!("Add Repository..."))
                .leading_icon(widget::icon::from_name("list-add-symbolic"))
                .on_press(Message::OpenDialog(Dialog::AddRemote {
                    name: String::new(),
                    url: String::new(),
                }))
                .into(),
        ]));

        let danger = settings::section()
            .title(tr!("Danger Zone"))
            .add(
                settings::item::builder(tr!("Force update"))
                    .description(tr!("Runs flatpak update directly, bypassing the daemon"))
                    .control(
                        widget::button::standard(tr!("Force update"))
                            .on_press(Message::OpenDialog(Dialog::ForceUpdate)),
                    ),
            )
            .add(
                settings::item::builder(tr!("Restart daemon"))
                    .description(tr!("Kills the running arc-daemon and starts a fresh one"))
                    .control(
                        widget::button::destructive(tr!("Restart daemon"))
                            .on_press(Message::OpenDialog(Dialog::RestartDaemon)),
                    ),
            )
            .add(
                settings::item::builder(tr!("Clear icon cache"))
                    .description(tr!("Reprocesses app icons the next time they're shown"))
                    .control(
                        widget::button::standard(tr!("Clear icon cache"))
                            .on_press(wrap(Msg::ClearIconCache)),
                    ),
            );

        let column = widget::column::with_capacity(3)
            .spacing(spacing.space_l)
            .padding([spacing.space_m, spacing.space_l, spacing.space_xl, spacing.space_l])
            .max_width(ui::SETTINGS_WIDTH)
            .align_x(Alignment::Start)
            .width(Length::Fill)
            .push(general)
            .push(repositories)
            .push(danger);
        ui::page(column.into())
    }
}
