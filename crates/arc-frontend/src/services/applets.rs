use libarc::ArcDaemonProxy;
use std::collections::HashSet;
use std::sync::{LazyLock, RwLock};

// installed flatpaks that belong on the panel and have nothing to start
static APPLETS: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(Default::default);

pub fn contains(id: &str) -> bool {
    APPLETS.read().unwrap_or_else(|p| p.into_inner()).contains(id)
}

pub async fn refresh(proxy: &ArcDaemonProxy<'static>) {
    match crate::runtime::call("installed applets", proxy.installed_packages()).await {
        Ok(packages) => {
            let applets = packages.into_iter().filter(|p| p.applet).map(|p| p.id).collect();
            *APPLETS.write().unwrap_or_else(|p| p.into_inner()) = applets;
        }
        Err(e) => tracing::warn!("failed to load the installed applets: {e}"),
    }
}

// the daemon answers a request to run an applet by adding it to the panel
pub async fn add_to_panel(id: &str) -> Result<(), String> {
    let proxy = crate::runtime::proxy().await.ok_or("Failed to connect to daemon")?;
    let answer = crate::runtime::call("add to panel", async { Ok(proxy.run_package(id).await?) })
        .await
        .map_err(|e| e.to_string())?;
    let answer: serde_json::Value = serde_json::from_str(&answer).map_err(|e| e.to_string())?;
    if answer["success"].as_bool() == Some(true) {
        return Ok(());
    }
    Err(answer["error"].as_str().unwrap_or_default().to_string())
}
