use crate::app::{daemon, App, AppRef, Dialog, Message, Task};
use crate::runtime;
use crate::tr;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

const MAX_FINISHED_ROWS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxKind {
    Install,
    Remove,
    RemoveWithData,
    Update,
    Flatpakref,
    Bundle,
}

impl TxKind {
    pub fn is_remove(self) -> bool {
        matches!(self, TxKind::Remove | TxKind::RemoveWithData)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxStatus {
    #[default]
    Pending,
    Running,
    Completed,
    Failed,
}

impl TxStatus {
    pub fn is_finished(self) -> bool {
        matches!(self, TxStatus::Completed | TxStatus::Failed)
    }
}

#[derive(Debug, Clone)]
pub struct TxInfo {
    pub id: String,
    pub pkg_id: String,
    pub name: String,
    pub icon_url: String,
    pub progress: f32,
    pub status: TxStatus,
    pub kind: TxKind,
    pub error: String,
    pub finished_at: u64,
    pub automatic: bool,
}

#[derive(Debug, Clone)]
pub struct Tx {
    pub info: TxInfo,
    pub seq: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub speed: f64,
    pub eta: Option<u64>,
    samples: VecDeque<(Instant, u64)>,
}

impl Tx {
    fn new(info: TxInfo, seq: u64) -> Self {
        Self {
            info,
            seq,
            bytes_done: 0,
            bytes_total: 0,
            speed: 0.0,
            eta: None,
            samples: VecDeque::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.info.status.is_finished()
    }

    fn push_sample(&mut self, done: u64, total: u64) {
        let now = Instant::now();
        if done < self.bytes_done {
            self.samples.clear();
        }
        self.bytes_done = done;
        self.bytes_total = total;
        self.samples.push_back((now, done));
        while let Some((t, _)) = self.samples.front() {
            if now.duration_since(*t).as_secs_f64() > 6.0 && self.samples.len() > 2 {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        if let (Some((t0, b0)), Some((t1, b1))) = (self.samples.front(), self.samples.back()) {
            let dt = t1.duration_since(*t0).as_secs_f64();
            if dt > 0.5 && b1 > b0 {
                self.speed = (b1 - b0) as f64 / dt;
                let remaining = total.saturating_sub(done) as f64;
                self.eta = (self.speed > 0.0).then(|| (remaining / self.speed).ceil() as u64);
            }
        }
    }
}

#[derive(Default)]
pub struct Transactions {
    pub rows: Vec<Tx>,
    next_seq: u64,
    pub updates_count: u32,
    pub history_loaded: bool,
    pub updating_all: bool,
}

fn is_dependency_id(pkg_id: &str) -> bool {
    matches!(
        pkg_id.rsplit('.').next(),
        Some("Locale" | "Debug" | "Sources" | "Docs" | "Sdk" | "BaseApp")
    ) || pkg_id.contains(".Platform.")
        || pkg_id.ends_with(".Platform")
}

impl Transactions {
    fn seq(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    pub fn active_for(&self, pkg_id: &str) -> Option<&Tx> {
        self.rows
            .iter()
            .find(|tx| tx.info.pkg_id == pkg_id && tx.is_active())
    }

    pub fn active_count(&self) -> usize {
        self.rows.iter().filter(|tx| tx.is_active()).count()
    }

    fn reorder(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain(|tx| !tx.info.status.is_finished() || !is_dependency_id(&tx.info.pkg_id));
        let mut newest: HashMap<String, u64> = HashMap::new();
        for tx in rows.iter().filter(|tx| tx.info.status.is_finished()) {
            let slot = newest.entry(tx.info.pkg_id.clone()).or_default();
            *slot = (*slot).max(tx.seq);
        }
        rows.retain(|tx| {
            !tx.info.status.is_finished() || newest.get(&tx.info.pkg_id) == Some(&tx.seq)
        });
        rows.sort_by(
            |a, b| match (a.info.status.is_finished(), b.info.status.is_finished()) {
                (false, true) => std::cmp::Ordering::Less,
                (true, false) => std::cmp::Ordering::Greater,
                (true, true) => (b.info.finished_at, b.seq).cmp(&(a.info.finished_at, a.seq)),
                (false, false) => a.seq.cmp(&b.seq),
            },
        );
        let running = rows.iter().filter(|tx| tx.is_active()).count();
        rows.truncate(running + MAX_FINISHED_ROWS);
        self.rows = rows;
        self.sync_launcher();
    }

    fn sync_launcher(&self) {
        let active: Vec<f64> = self
            .rows
            .iter()
            .filter(|tx| tx.is_active())
            .map(|tx| tx.info.progress as f64)
            .collect();
        let progress = if active.is_empty() {
            0.0
        } else {
            active.iter().sum::<f64>() / active.len() as f64
        };
        libarc::launcher::update_transactions(active.len() as i32, progress);
    }

    fn merge(&mut self, infos: Vec<TxInfo>) {
        for info in infos {
            if self.rows.iter().any(|tx| tx.info.id == info.id) {
                continue;
            }
            if let Some(tx) = self
                .rows
                .iter_mut()
                .find(|tx| tx.info.id.is_empty() && tx.info.pkg_id == info.pkg_id && tx.is_active())
            {
                tx.info.id = info.id;
                continue;
            }
            let seq = self.seq();
            self.rows.push(Tx::new(info, seq));
        }
        self.reorder();
    }

    fn by_id(&mut self, tx_id: &str) -> Option<&mut Tx> {
        self.rows.iter_mut().find(|tx| tx.info.id == tx_id)
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    RequestInstall(AppRef),
    Install(AppRef),
    Update(AppRef),
    UpdateAll,
    UpdatesFetched(Vec<AppRef>),
    Remove(AppRef),
    ConfirmRemove(AppRef, bool),
    InstallFlatpakref {
        source: String,
        name: String,
    },
    InstallBundle {
        path: String,
        name: String,
    },
    Started {
        pkg_id: String,
        result: Result<String, String>,
    },
    Cancel(String),
    CancelFor(String),
    ClearFinished,
    Launch(String),
    AddToPanel(String),
    AddedToPanel(Result<(), String>),
    Resynced(Vec<TxInfo>),
}

fn msg(m: Msg) -> Message {
    Message::Tx(m)
}

impl App {
    pub(crate) fn update_tx(&mut self, m: Msg) -> Task {
        match m {
            Msg::RequestInstall(app) => cosmic::task::future(async move {
                let eula = match runtime::proxy().await {
                    Some(proxy) => runtime::call("metadata", proxy.app_metadata(&app.id))
                        .await
                        .ok()
                        .and_then(|m| m.eula_url)
                        .unwrap_or_default(),
                    None => String::new(),
                };
                if eula.is_empty() {
                    msg(Msg::Install(app))
                } else {
                    Message::OpenDialog(Dialog::Eula { app, url: eula })
                }
            }),
            Msg::Install(app) => self.start_tx(app, TxKind::Install),
            Msg::Update(app) => self.start_tx(app, TxKind::Update),
            Msg::InstallFlatpakref { source, name } => self.start_tx(
                AppRef {
                    id: source,
                    name,
                    icon: String::new(),
                },
                TxKind::Flatpakref,
            ),
            Msg::InstallBundle { path, name } => self.start_tx(
                AppRef {
                    id: path,
                    name,
                    icon: String::new(),
                },
                TxKind::Bundle,
            ),
            Msg::UpdateAll => {
                self.tx.updating_all = true;
                cosmic::task::future(async move {
                    let Some(proxy) = runtime::proxy().await else {
                        return msg(Msg::UpdatesFetched(Vec::new()));
                    };
                    let updates = runtime::call("updates", proxy.updates_packages())
                        .await
                        .unwrap_or_default();
                    let apps = tokio::task::spawn_blocking(move || {
                        updates
                            .into_iter()
                            .map(|pkg| AppRef {
                                icon: crate::services::icons::resolve(
                                    &pkg.id,
                                    pkg.icon_url.as_deref(),
                                ),
                                id: pkg.id,
                                name: pkg.name,
                            })
                            .collect()
                    })
                    .await
                    .unwrap_or_default();
                    msg(Msg::UpdatesFetched(apps))
                })
            }
            Msg::UpdatesFetched(apps) => {
                self.tx.updating_all = false;
                Task::batch(
                    apps.into_iter()
                        .map(|app| self.start_tx(app, TxKind::Update))
                        .collect::<Vec<_>>(),
                )
            }
            Msg::Remove(mut app) => {
                if app.name.is_empty() {
                    app.name = app.id.clone();
                }
                self.dialog = Some(Dialog::Remove {
                    app,
                    delete_data: false,
                });
                Task::none()
            }
            Msg::ConfirmRemove(mut app, delete_data) => {
                self.dialog = None;
                if app.name.is_empty() {
                    app.name = app.id.clone();
                }
                let kind = if delete_data {
                    TxKind::RemoveWithData
                } else {
                    TxKind::Remove
                };
                self.start_tx(app, kind)
            }
            Msg::Started { pkg_id, result } => {
                if let Some(tx) =
                    self.tx.rows.iter_mut().find(|tx| {
                        tx.info.pkg_id == pkg_id && tx.is_active() && tx.info.id.is_empty()
                    })
                {
                    match result {
                        Ok(id) => {
                            tx.info.id = id;
                            tx.info.status = TxStatus::Running;
                        }
                        Err(error) => {
                            tx.info.status = TxStatus::Failed;
                            tx.info.error = error;
                            tx.info.finished_at = libarc::unix_now();
                        }
                    }
                }
                self.tx.reorder();
                Task::none()
            }
            Msg::Cancel(tx_id) => cancel(tx_id),
            Msg::CancelFor(pkg_id) => {
                let Some(tx_id) = self
                    .tx
                    .active_for(&pkg_id)
                    .map(|tx| tx.info.id.clone())
                    .filter(|id| !id.is_empty())
                else {
                    return Task::none();
                };
                cancel(tx_id)
            }
            Msg::ClearFinished => {
                self.tx.rows.retain(|tx| tx.is_active());
                self.tx.sync_launcher();
                runtime::spawn(async move {
                    if let Some(proxy) = runtime::proxy().await {
                        let _ = proxy.clear_transaction_history().await;
                    }
                });
                Task::none()
            }
            Msg::Launch(pkg_id) => {
                runtime::spawn(async move {
                    if let Some(proxy) = runtime::proxy().await {
                        if let Err(e) = proxy.run_package(&pkg_id).await {
                            tracing::warn!("failed to launch {pkg_id}: {e}");
                        }
                    }
                });
                Task::none()
            }
            Msg::AddToPanel(pkg_id) => cosmic::task::future(async move {
                msg(Msg::AddedToPanel(crate::services::applets::add_to_panel(&pkg_id).await))
            }),
            Msg::AddedToPanel(Ok(())) => self.toast(tr!("Added to the panel")),
            Msg::AddedToPanel(Err(e)) => {
                tracing::warn!("{e}");
                self.toast(tr!("Could not be added to the panel"))
            }
            Msg::Resynced(infos) => {
                self.tx.merge(infos);
                Task::none()
            }
        }
    }

    fn start_tx(&mut self, app: AppRef, kind: TxKind) -> Task {
        if self.tx.active_for(&app.id).is_some() {
            return Task::none();
        }
        let seq = self.tx.seq();
        let pkg_id = app.id.clone();
        self.tx.rows.push(Tx::new(
            TxInfo {
                id: String::new(),
                pkg_id: app.id,
                name: app.name,
                icon_url: app.icon.clone(),
                progress: 0.0,
                status: TxStatus::Pending,
                kind,
                error: String::new(),
                finished_at: 0,
                automatic: false,
            },
            seq,
        ));
        self.tx.reorder();
        let icon = self.images.request([app.icon]);
        let start = cosmic::task::future(async move {
            let Some(proxy) = runtime::proxy().await else {
                return msg(Msg::Started {
                    pkg_id,
                    result: Err("Failed to connect to daemon".into()),
                });
            };
            // the GUI always opts into notifications and lets frontend_visible decide whether one shows
            let result = match kind {
                TxKind::Install => proxy.install_package(&pkg_id, true).await,
                TxKind::Remove => proxy.remove_package(&pkg_id, true).await,
                TxKind::RemoveWithData => proxy.remove_package_with_data(&pkg_id, true, true).await,
                TxKind::Update => proxy.update_package(&pkg_id, true).await,
                TxKind::Flatpakref => proxy.install_flatpakref(&pkg_id, true).await,
                TxKind::Bundle => proxy.install_flatpak_bundle(&pkg_id, true).await,
            };
            msg(Msg::Started {
                pkg_id,
                result: result.map_err(|e| e.to_string()),
            })
        });
        Task::batch([icon, start])
    }

    pub(crate) fn on_daemon_event(&mut self, event: daemon::Event) -> Task {
        use daemon::Event;
        match event {
            Event::Transactions(infos) => {
                let icons: Vec<String> = infos.iter().map(|i| i.icon_url.clone()).collect();
                self.tx.merge(infos);
                self.images.request(icons)
            }
            Event::HistoryLoaded => {
                self.tx.history_loaded = true;
                Task::none()
            }
            Event::UpdatesCount(count) => {
                self.tx.updates_count = count;
                                Task::none()
            }
            Event::Started { tx_id, pkg_id } => {
                let known =
                    self.tx.rows.iter().any(|tx| {
                        tx.info.id == tx_id || (tx.info.pkg_id == pkg_id && tx.is_active())
                    });
                if known {
                    Task::none()
                } else {
                    resync()
                }
            }
            Event::Progress { tx_id, progress } => {
                if let Some(tx) = self.tx.by_id(&tx_id) {
                    tx.info.progress = progress;
                    if tx.info.status == TxStatus::Pending {
                        tx.info.status = TxStatus::Running;
                    }
                    self.tx.sync_launcher();
                }
                Task::none()
            }
            Event::Stats { tx_id, done, total } => {
                if let Some(tx) = self.tx.by_id(&tx_id) {
                    tx.push_sample(done, total);
                }
                Task::none()
            }
            Event::Finished {
                tx_id,
                success,
                message,
            } => {
                let Some(tx) = self.tx.by_id(&tx_id) else {
                    return resync();
                };
                tx.info.finished_at = libarc::unix_now();
                if success {
                    tx.info.status = TxStatus::Completed;
                    tx.info.progress = 1.0;
                } else {
                    tx.info.status = TxStatus::Failed;
                    tx.info.error = message;
                }
                let pkg_id = tx.info.pkg_id.clone();
                let kind = tx.info.kind;
                self.tx.reorder();
                                self.package_finished(&pkg_id, kind, success)
            }
            Event::CatalogRefreshed => self.reload_lists(),
            Event::CatalogChanged => Task::batch([self.reload_lists(), self.refresh_detail()]),
            Event::Reconnected => Task::batch([
                self.reload_lists(),
                self.refresh_detail(),
                self.set_frontend_visible(),
            ]),
        }
    }

    fn package_finished(&mut self, pkg_id: &str, kind: TxKind, success: bool) -> Task {
        if !success {
            return Task::none();
        }
        let installed = !kind.is_remove();
        self.home.set_installed(pkg_id, installed);
        for list in self.curated.values_mut() {
            list.set_installed(pkg_id, installed);
        }
        for list in self.package_lists_mut() {
            list.package_finished(pkg_id, kind);
        }
        let mut tasks = Vec::new();
        if let Some(detail) = self.details.get_mut(pkg_id) {
            detail.installed = installed;
        }
        tasks.push(self.refresh_extensions());
        if kind == TxKind::Install {
            let id = pkg_id.to_string();
            runtime::spawn(async move { crate::services::forge::post_install(id).await });
        }
        Task::batch(tasks)
    }
}

fn cancel(tx_id: String) -> Task {
    runtime::spawn(async move {
        if let Some(proxy) = runtime::proxy().await {
            let _ = proxy.cancel_transaction(&tx_id).await;
        }
    });
    Task::none()
}

fn resync() -> Task {
    cosmic::task::future(async move {
        let infos = match runtime::proxy().await {
            Some(proxy) => daemon::load_transactions(&proxy).await.unwrap_or_default(),
            None => Vec::new(),
        };
        msg(Msg::Resynced(infos))
    })
}
