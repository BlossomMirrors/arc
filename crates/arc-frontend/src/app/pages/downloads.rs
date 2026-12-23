use crate::app::lists::{ListKey, Msg as ListMsg};
use crate::app::transactions::{Msg as TxMsg, Tx, TxKind, TxStatus};
use crate::app::detail::Hover;
use crate::app::{App, AppRef, Message, Seed};
use crate::ui;
use crate::{tr, trc};
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmic::Element;

fn format_bytes(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else if bytes >= 1e6 {
        format!("{:.1} MB", bytes / 1e6)
    } else if bytes >= 1e3 {
        format!("{:.0} KB", bytes / 1e3)
    } else {
        format!("{bytes:.0} B")
    }
}

fn format_eta(secs: u64) -> String {
    if secs >= 3600 {
        tr!("%1 h %2 min remaining", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        tr!("%1 min remaining", secs / 60)
    } else {
        tr!("%1 s remaining", secs)
    }
}

fn kind_label(kind: TxKind) -> String {
    match kind {
        TxKind::Remove | TxKind::RemoveWithData => tr!("Removing"),
        TxKind::Update => tr!("Updating"),
        _ => tr!("Installing"),
    }
}

fn finished_label(tx: &Tx) -> String {
    let failed = tx.info.status == TxStatus::Failed;
    match (tx.info.kind, failed) {
        (TxKind::Remove | TxKind::RemoveWithData, true) => tr!("Removal failed"),
        (TxKind::Update, true) => tr!("Update failed"),
        (_, true) => tr!("Installation failed"),
        (TxKind::Remove | TxKind::RemoveWithData, false) => tr!("Removed"),
        (TxKind::Update, false) if tx.info.automatic => tr!("Updated in the background"),
        (TxKind::Update, false) => tr!("Updated"),
        _ => tr!("Installed"),
    }
}

fn finished_time(at: u64) -> String {
    use chrono::TimeZone;
    if at == 0 {
        return String::new();
    }
    let Some(time) = chrono::Local.timestamp_opt(at as i64, 0).single() else {
        return String::new();
    };
    let locale = sys_locale::get_locale()
        .map(|l| l.replace('-', "_"))
        .and_then(|l| chrono::Locale::try_from(l.as_str()).ok())
        .unwrap_or(chrono::Locale::POSIX);
    time.format_localized("%x %R", locale).to_string()
}

fn seed(tx: &Tx) -> Seed {
    Seed {
        app: AppRef {
            id: tx.info.pkg_id.clone(),
            name: tx.info.name.clone(),
            icon: tx.info.icon_url.clone(),
        },
        summary: String::new(),
        installed: false,
    }
}

impl App {
    pub(crate) fn view_downloads(&self) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let ready = !self.updates.loading && self.tx.history_loaded;
        if !ready {
            return ui::conveyor_loader(self.anim_phase());
        }
        let running: Vec<&Tx> = self
            .tx
            .rows
            .iter()
            .filter(|tx| tx.info.status == TxStatus::Running)
            .collect();
        let queued: Vec<&Tx> = self
            .tx
            .rows
            .iter()
            .filter(|tx| tx.info.status == TxStatus::Pending)
            .collect();
        let done: Vec<&Tx> = self
            .tx
            .rows
            .iter()
            .filter(|tx| tx.info.status.is_finished())
            .collect();
        let updates: Vec<_> = self
            .updates
            .items
            .iter()
            .filter(|p| self.tx.active_for(&p.id).is_none())
            .collect();

        if running.is_empty() && queued.is_empty() && done.is_empty() && updates.is_empty() {
            return ui::placeholder(
                "checkmark",
                tr!("Everything is up to date"),
                Some((
                    tr!("No updates available. Installs, removals and updates show up here."),
                    tr!("Check for Updates"),
                    Message::List(ListKey::Updates, ListMsg::CheckForUpdates),
                )),
            );
        }

        let mut column = widget::column::with_capacity(12)
            .spacing(spacing.space_m)
            .padding([spacing.space_m, spacing.space_l, spacing.space_xl, spacing.space_l])
            .max_width(ui::DETAIL_WIDTH);

        for tx in &running {
            column = column.push(self.running_card(tx));
        }

        if !queued.is_empty() {
            let mut list = widget::list_column();
            for tx in &queued {
                let cancel = ui::icon_tooltip_button(
                    "process-stop-symbolic",
                    tr!("Cancel"),
                    Some(Message::Tx(TxMsg::Cancel(tx.info.id.clone()))),
                );
                list = list.add(ui::list_row(
                    &self.images,
                    &tx.info.icon_url,
                    32.0,
                    &tx.info.name,
                    Some(tr!("Queued")),
                    cancel,
                    Message::OpenApp(seed(tx)),
                ));
            }
            column = column.push(ui::section(tr!("Up Next"), None, list.into()));
        }

        let check = widget::button::text(tr!("Check"))
            .leading_icon(widget::icon::from_name("view-refresh-symbolic"))
            .on_press(Message::List(ListKey::Updates, ListMsg::CheckForUpdates));
        let mut header_actions = widget::row::with_capacity(2)
            .spacing(spacing.space_xs)
            .align_y(Alignment::Center)
            .push(check);
        if !updates.is_empty() {
            let label = if self.tx.updating_all { tr!("Updating") } else { tr!("Update All") };
            let mut update_all = widget::button::suggested(label);
            if !self.tx.updating_all {
                update_all = update_all
                    .leading_icon(widget::icon::from_name("update-none-symbolic"))
                    .on_press(Message::Tx(TxMsg::UpdateAll));
            }
            header_actions = header_actions.push(update_all);
        }
        let updates_body: Element<'_, Message> = if updates.is_empty() {
            widget::text::body(tr!("Everything is up to date."))
                .class(ui::muted_text())
                .into()
        } else {
            let mut list = widget::list_column();
            for pkg in &updates {
                let icon = pkg.icon_url.clone().unwrap_or_default();
                let app = AppRef { id: pkg.id.clone(), name: pkg.name.clone(), icon };
                let buttons = ui::item_buttons(&app, pkg.installed, false, ui::ButtonsMode::Update, false);
                list = list.add(self.prefetching(
                    ui::list_row(
                        &self.images,
                        pkg.icon_url.as_deref().unwrap_or_default(),
                        48.0,
                        &pkg.name,
                        (!pkg.version.is_empty()).then(|| pkg.version.clone()),
                        buttons,
                        Message::OpenApp(Seed { app, summary: String::new(), installed: true }),
                    ),
                    Hover::App(pkg.id.clone()),
                ));
            }
            list.into()
        };
        column = column.push(ui::section(
            tr!("Available Updates"),
            Some(header_actions.into()),
            updates_body,
        ));

        if !done.is_empty() {
            let clear = widget::button::text(tr!("Clear"))
                .leading_icon(widget::icon::from_name("edit-clear-history-symbolic"))
                .on_press(Message::Tx(TxMsg::ClearFinished));
            let mut list = widget::list_column();
            for tx in &done {
                let action = finished_label(tx);
                let when = finished_time(tx.info.finished_at);
                let subtitle = if when.is_empty() {
                    action
                } else {
                    trc!("what happened to an app and when", "%1 · %2", action, when)
                };
                let failed = tx.info.status == TxStatus::Failed;
                let mut row = ui::list_row(
                    &self.images,
                    &tx.info.icon_url,
                    32.0,
                    &tx.info.name,
                    Some(subtitle),
                    widget::Space::new().width(0).height(0).into(),
                    Message::OpenApp(seed(tx)),
                );
                if failed && !tx.info.error.is_empty() {
                    row = widget::column::with_capacity(2)
                        .push(row)
                        .push(
                            widget::text::caption(&tx.info.error)
                                .class(ui::danger_text())
                                .wrapping(ui::wrap_words()),
                        )
                        .into();
                } else {
                    row = ui::faded(row);
                }
                list = list.add(row);
            }
            column = column.push(ui::section(tr!("Completed"), Some(clear.into()), list.into()));
        }

        ui::page(column.into())
    }

    fn running_card<'a>(&'a self, tx: &'a Tx) -> Element<'a, Message> {
        let spacing = cosmic::theme::spacing();
        let mut title = widget::column::with_capacity(2)
            .width(Length::Fill)
            .push(widget::text::title3(&tx.info.name).ellipsize(ui::one_line()))
            .push(widget::text::body(kind_label(tx.info.kind)).class(ui::muted_text()));
        let mut header = widget::row::with_capacity(4)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(ui::icon_tile(&self.images, &tx.info.icon_url, 64.0));
        title = title.spacing(spacing.space_xxxs);
        header = header.push(title);
        if tx.info.progress > 0.0 {
            header = header.push(widget::text::title3(format!(
                "{}%",
                (tx.info.progress * 100.0).round() as u32
            )));
        }
        header = header.push(ui::icon_tooltip_button(
            "process-stop-symbolic",
            tr!("Cancel"),
            Some(Message::Tx(TxMsg::Cancel(tx.info.id.clone()))),
        ));
        let mut stats = widget::row::with_capacity(4).spacing(spacing.space_m);
        if tx.bytes_total > 0 {
            stats = stats.push(widget::text::caption(tr!(
                "%1 of %2",
                format_bytes(tx.bytes_done as f64),
                format_bytes(tx.bytes_total as f64)
            )));
        }
        if tx.speed > 0.0 {
            stats = stats.push(widget::text::caption(format!("{}/s", format_bytes(tx.speed))));
        }
        stats = stats.push(widget::space::horizontal());
        if let Some(eta) = tx.eta.filter(|e| *e > 0) {
            stats = stats.push(widget::text::caption(format_eta(eta)));
        }
        let content = widget::column::with_capacity(3)
            .spacing(spacing.space_s)
            .push(header)
            .push(ui::tx_progress(tx))
            .push(stats);
        ui::card_button(content.into(), Message::OpenApp(seed(tx)))
    }
}
