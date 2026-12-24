use crate::app::transactions::{TxInfo, TxKind, TxStatus};
use crate::app::Message;
use crate::runtime;
use crate::services::applets;
use cosmic::iced::futures::{SinkExt, Stream, StreamExt};
use futures_util::future::join_all;
use libarc::{ArcDaemonProxy, Package};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub enum Event {
    Transactions(Vec<TxInfo>),
    HistoryLoaded,
    UpdatesCount(u32),
    Started { tx_id: String, pkg_id: String },
    Progress { tx_id: String, progress: f32 },
    Stats { tx_id: String, done: u64, total: u64 },
    Finished { tx_id: String, success: bool, message: String },
    CatalogRefreshed,
    CatalogChanged,
    Reconnected,
}

type Sender = cosmic::iced::futures::channel::mpsc::Sender<Message>;

async fn send(out: &mut Sender, event: Event) {
    let _ = out.send(Message::Daemon(event)).await;
}

async fn retry<T, F, Fut>(mut call: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..5 {
        if let Ok(Some(value)) = tokio::time::timeout(STARTUP_TIMEOUT, call()).await {
            return Some(value);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    None
}

pub async fn load_transactions(proxy: &ArcDaemonProxy<'static>) -> Option<Vec<TxInfo>> {
    let txs = proxy.transactions().await.ok()?;
    let unique: HashSet<String> = txs.iter().map(|tx| tx.package_id.clone()).collect();
    let resolved: HashMap<String, Package> = join_all(
        unique
            .into_iter()
            .map(|id| async move { (id.clone(), proxy.app_info(&id).await.ok().flatten()) }),
    )
    .await
    .into_iter()
    .filter_map(|(id, pkg)| pkg.map(|pkg| (id, pkg)))
    .collect();
    let lookup: Vec<(String, Option<String>)> = txs
        .iter()
        .map(|tx| {
            (
                tx.package_id.clone(),
                resolved.get(&tx.package_id).and_then(|p| p.icon_url.clone()),
            )
        })
        .collect();
    let icons: HashMap<String, String> = tokio::task::spawn_blocking(move || {
        lookup
            .into_iter()
            .map(|(id, raw)| {
                let icon = crate::services::icons::resolve(&id, raw.as_deref());
                (id, icon)
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    Some(
        txs.into_iter()
            .map(|tx| {
                let (status, error) = match &tx.status {
                    libarc::TransactionStatus::Pending => (TxStatus::Pending, String::new()),
                    libarc::TransactionStatus::Running => (TxStatus::Running, String::new()),
                    libarc::TransactionStatus::Success => (TxStatus::Completed, String::new()),
                    libarc::TransactionStatus::Failed(msg) => (TxStatus::Failed, msg.clone()),
                };
                let kind = match tx.transaction_type {
                    libarc::TransactionType::Install => TxKind::Install,
                    libarc::TransactionType::Remove => TxKind::Remove,
                    libarc::TransactionType::Update => TxKind::Update,
                };
                let name = resolved
                    .get(&tx.package_id)
                    .map(|p| p.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| tx.package_id.clone());
                TxInfo {
                    id: tx.id.to_string(),
                    icon_url: icons.get(&tx.package_id).cloned().unwrap_or_default(),
                    pkg_id: tx.package_id,
                    name,
                    progress: tx.progress as f32 / 100.0,
                    status,
                    kind,
                    error,
                    finished_at: tx.finished_at,
                    automatic: tx.automatic,
                }
            })
            .collect(),
    )
}

pub async fn updates_count(proxy: &ArcDaemonProxy<'static>) -> Option<u32> {
    let updates = proxy.updates_packages().await.ok()?;
    let count = updates.len() as u32;
    libarc::launcher::update_badge(count as i32);
    Some(count)
}

async fn sync(proxy: &ArcDaemonProxy<'static>, out: &mut Sender) {
    applets::refresh(proxy).await;
    if let Some(txs) = retry(|| load_transactions(proxy)).await {
        send(out, Event::Transactions(txs)).await;
    }
    send(out, Event::HistoryLoaded).await;
    if let Some(count) = retry(|| updates_count(proxy)).await {
        send(out, Event::UpdatesCount(count)).await;
    }
}

async fn prepare_installed_icons(proxy: ArcDaemonProxy<'static>) {
    let Ok(Ok(packages)) = tokio::time::timeout(STARTUP_TIMEOUT, proxy.installed_packages()).await
    else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        for pkg in packages {
            crate::services::icons::resolve(&pkg.id, pkg.icon_url.as_deref());
        }
    })
    .await;
}

async fn listen(proxy: &ArcDaemonProxy<'static>, out: &mut Sender) {
    let subscribed = tokio::time::timeout(STARTUP_TIMEOUT, async {
        tokio::join!(
            proxy.receive_transaction_progress(),
            proxy.receive_transaction_finished(),
            proxy.receive_updates_available(),
            proxy.receive_transaction_stats(),
            proxy.receive_transaction_started(),
            proxy.receive_catalog_refreshed(),
            proxy.receive_catalog_changed(),
        )
    })
    .await;
    let Ok((
        Ok(mut progress),
        Ok(mut finished),
        Ok(mut updates),
        Ok(mut stats),
        Ok(mut started),
        Ok(mut refreshed),
        Ok(mut changed),
    )) = subscribed
    else {
        tracing::warn!("failed to subscribe to the daemon signals");
        return;
    };

    loop {
        let event = tokio::select! {
            sig = stats.next() => {
                let Some(sig) = sig else { break };
                let Ok(args) = sig.args() else { continue };
                Event::Stats {
                    tx_id: args.transaction_id().to_string(),
                    done: *args.bytes_done(),
                    total: *args.bytes_total(),
                }
            }
            sig = updates.next() => {
                let Some(sig) = sig else { break };
                let Ok(args) = sig.args() else { continue };
                let count = *args.count();
                libarc::launcher::update_badge(count as i32);
                Event::UpdatesCount(count)
            }
            sig = refreshed.next() => {
                if sig.is_none() { break }
                if let Some(count) = updates_count(proxy).await {
                    send(out, Event::UpdatesCount(count)).await;
                }
                Event::CatalogRefreshed
            }
            sig = changed.next() => {
                if sig.is_none() { break }
                applets::refresh(proxy).await;
                Event::CatalogChanged
            }
            sig = started.next() => {
                let Some(sig) = sig else { break };
                let Ok(args) = sig.args() else { continue };
                Event::Started {
                    tx_id: args.transaction_id().to_string(),
                    pkg_id: args.package_id().to_string(),
                }
            }
            sig = progress.next() => {
                let Some(sig) = sig else { break };
                let Ok(args) = sig.args() else { continue };
                Event::Progress {
                    tx_id: args.transaction_id().to_string(),
                    progress: *args.progress() as f32 / 100.0,
                }
            }
            sig = finished.next() => {
                let Some(sig) = sig else { break };
                let Ok(args) = sig.args() else { continue };
                let success = *args.success();
                if success {
                    // the buttons have to know what was installed before they show it
                    applets::refresh(proxy).await;
                }
                send(out, Event::Finished {
                    tx_id: args.transaction_id().to_string(),
                    success,
                    message: args.message().to_string(),
                }).await;
                if success {
                    if let Some(count) = updates_count(proxy).await {
                        send(out, Event::UpdatesCount(count)).await;
                    }
                }
                continue;
            }
        };
        send(out, event).await;
    }
}

pub fn events() -> impl Stream<Item = Message> {
    cosmic::iced::stream::channel(64, |mut out: Sender| async move {
        let mut proxy = loop {
            if let Some(proxy) = runtime::proxy().await {
                break proxy;
            }
            send(&mut out, Event::HistoryLoaded).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        sync(&proxy, &mut out).await;
        tokio::spawn(prepare_installed_icons(proxy.clone()));
        loop {
            listen(&proxy, &mut out).await;
            tokio::time::sleep(Duration::from_secs(2)).await;
            runtime::invalidate_proxy();
            let Some(fresh) = runtime::proxy().await else {
                continue;
            };
            proxy = fresh;
            sync(&proxy, &mut out).await;
            send(&mut out, Event::Reconnected).await;
        }
    })
}
