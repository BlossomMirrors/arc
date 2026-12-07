// What the organisation's Policy Manager allows this user to do in Arc. The
// values come from polmand (GetEffective on the system bus), which answers
// with nothing for administrators and when no policy is set, so on a
// computer without the Policy Manager everything stays allowed.
//
// The system enforces the same rules on its own (polkit for system-wide
// Flatpak installs, a read-only per-user Flatpak installation, blocked
// programs); Arc checks them first so users get a clear message instead of
// a failed transaction, and covers the app sources only Arc knows about
// (AppImages, Distrobox packages, web apps, Lutris games).

use serde::Deserialize;
use std::sync::RwLock;
use std::time::Duration;
use tr::tr;
use tracing::warn;

const APP_ID: &str = "org.blossomos.Arc";
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, rename_all = "kebab-case")]
pub struct Restrictions {
    pub blocked: Vec<String>,
    pub allowed: Vec<String>,
    pub install_user: bool,
    pub install_system: bool,
    pub remove: bool,
}

impl Default for Restrictions {
    fn default() -> Self {
        Self {
            blocked: Vec::new(),
            allowed: Vec::new(),
            install_user: true,
            install_system: true,
            remove: true,
        }
    }
}

static CURRENT: RwLock<Option<Restrictions>> = RwLock::new(None);

/// The last known restrictions, for code that can't wait on the bus.
pub fn cached() -> Restrictions {
    CURRENT.read().ok().and_then(|c| c.clone()).unwrap_or_default()
}

async fn query() -> zbus::Result<String> {
    let conn = zbus::Connection::system().await?;
    let reply = conn
        .call_method(
            Some("org.blossomos.PolicyManager1"),
            "/org/blossomos/PolicyManager1",
            Some("org.blossomos.PolicyManager1"),
            "GetEffective",
            &(APP_ID,),
        )
        .await?;
    reply.body().deserialize::<String>()
}

fn polman_missing(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, _, _)
        if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
            || name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner")
}

/// Asks polmand. When it is installed but doesn't answer, the last known
/// restrictions stay in force.
pub async fn current() -> Restrictions {
    let fresh = match tokio::time::timeout(TIMEOUT, query()).await {
        Ok(Ok(text)) => serde_json::from_str::<Restrictions>(&text).ok(),
        Ok(Err(e)) if polman_missing(&e) => Some(Restrictions::default()),
        Ok(Err(e)) => {
            warn!("Policy Manager: {e}");
            None
        }
        Err(_) => {
            warn!("Policy Manager did not answer");
            None
        }
    };
    match fresh {
        Some(r) => {
            if let Ok(mut c) = CURRENT.write() {
                *c = Some(r.clone());
            }
            r
        }
        None => cached(),
    }
}

// "org.gimp.GIMP" also matches the desktop id "org.gimp.GIMP.desktop".
fn listed(list: &[String], package_id: &str) -> bool {
    let id = package_id
        .strip_prefix("flatpak:")
        .unwrap_or(package_id)
        .trim_end_matches(".desktop");
    list.iter()
        .any(|entry| entry.trim_end_matches(".desktop") == id || entry == package_id)
}

/// Where an install puts the app.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// A Flatpak from a remote: the system installation when user installs
    /// aren't allowed.
    Flatpak,
    /// Only into the user's own account (AppImages, Distrobox, web apps,
    /// Lutris, .flatpakref and bundle files).
    User,
}

impl Restrictions {
    pub fn check_install(&self, package_id: &str, scope: Scope) -> Result<(), String> {
        if listed(&self.blocked, package_id) {
            return Err(tr!("Your organization doesn't allow this app"));
        }
        if !self.allowed.is_empty() && !listed(&self.allowed, package_id) {
            return Err(tr!("Your organization allows only selected apps"));
        }
        let allowed = match scope {
            Scope::Flatpak => self.install_user || self.install_system,
            Scope::User => self.install_user,
        };
        if allowed {
            Ok(())
        } else {
            Err(tr!("Your organization doesn't allow installing apps"))
        }
    }

    pub fn check_remove(&self, installed_for_everyone: bool) -> Result<(), String> {
        if installed_for_everyone && !self.remove {
            Err(tr!("Your organization doesn't allow removing apps"))
        } else {
            Ok(())
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "blocked": self.blocked,
            "allowed": self.allowed,
            "installUser": self.install_user,
            "installSystem": self.install_system,
            "remove": self.remove,
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Restrictions {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn nothing_set_allows_everything() {
        let r = parse("{}");
        assert_eq!(r, Restrictions::default());
        assert!(r.check_install("org.gimp.GIMP", Scope::Flatpak).is_ok());
        assert!(r.check_install("appimage:x", Scope::User).is_ok());
        assert!(r.check_remove(true).is_ok());
    }

    #[test]
    fn lists_and_scopes() {
        let r = parse(r#"{"blocked":["org.gimp.GIMP.desktop"],"install-user":false}"#);
        assert!(r.check_install("org.gimp.GIMP", Scope::Flatpak).is_err());
        assert!(r.check_install("org.kde.kate", Scope::Flatpak).is_ok());
        assert!(r.check_install("pwa:x", Scope::User).is_err());
        let r = parse(r#"{"allowed":["org.kde.kate"],"remove":false}"#);
        assert!(r.check_install("org.kde.kate", Scope::Flatpak).is_ok());
        assert!(r.check_install("org.gimp.GIMP", Scope::Flatpak).is_err());
        assert!(r.check_remove(true).is_err());
        assert!(r.check_remove(false).is_ok());
    }
}
