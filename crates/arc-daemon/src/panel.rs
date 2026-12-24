use cosmic_config::{Config, ConfigGet, ConfigSet, Error};
use libarc::ArcError;

const PANEL: &str = "com.system76.CosmicPanel";
const VERSION: u64 = 1;

type Wings = Option<(Vec<String>, Vec<String>)>;

// puts an applet on the panel by the name of its desktop file which is how cosmic-panel looks it up
pub fn add_applet(applet: &str) -> Result<(), ArcError> {
    add_with(applet, |name| Config::new(name, VERSION)).map_err(|e| {
        ArcError::ProviderError(format!("could not add {applet} to the COSMIC panel: {e}"))
    })
}

fn add_with(applet: &str, open: impl Fn(&str) -> Result<Config, Error>) -> Result<(), Error> {
    let names: Vec<String> = open(PANEL)?.get("entries")?;
    let mut panels = Vec::new();
    for name in &names {
        let config = open(&format!("{PANEL}.{name}"))?;
        let wings = optional(config.get::<Wings>("plugins_wings"))?;
        let center = optional(config.get::<Option<Vec<String>>>("plugins_center"))?;
        let on_wings = wings
            .iter()
            .any(|(start, end)| start.iter().chain(end).any(|id| id == applet));
        if on_wings || center.iter().flatten().any(|id| id == applet) {
            return Ok(());
        }
        panels.push((name, config, wings));
    }
    // layouts with one panel per monitor call them "Panel <output>"
    let target = panels
        .iter()
        .position(|(name, ..)| *name == "Panel")
        .or_else(|| panels.iter().position(|(name, ..)| name.starts_with("Panel")))
        .unwrap_or(0);
    let Some((_, config, wings)) = panels.into_iter().nth(target) else {
        return Err(Error::NotFound);
    };
    // the inner end of the status side so the clock and its neighbours keep their corner
    let (start, mut end) = wings.unwrap_or_default();
    end.insert(0, applet.to_string());
    config.set("plugins_wings", Some((start, end)))
}

// only a missing key counts as empty because writing over an unreadable one would lose the user's applets
fn optional<T>(value: Result<Option<T>, Error>) -> Result<Option<T>, Error> {
    match value {
        Err(Error::NotFound | Error::NoConfigDirectory) => Ok(None),
        Err(Error::GetKey(_, e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("arc-panel-{}", uuid::Uuid::new_v4())))
        }

        fn open(&self, name: &str) -> Result<Config, Error> {
            Config::with_custom_path(name, VERSION, self.0.clone())
        }

        fn panel(&self, name: &str) -> Config {
            self.open(&format!("{PANEL}.{name}")).unwrap()
        }

        fn entries(&self, names: &[&str]) {
            self.open(PANEL).unwrap().set("entries", names).unwrap();
        }

        fn add(&self, applet: &str) -> Result<(), Error> {
            add_with(applet, |name| self.open(name))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn joins_the_status_side_of_the_panel_once() {
        let dir = Dir::new();
        dir.entries(&["Dock", "Panel"]);
        let wings: Wings = Some((ids(&["start"]), ids(&["tray", "clock"])));
        dir.panel("Panel").set("plugins_wings", wings).unwrap();
        dir.add("org.example.Applet").unwrap();
        dir.add("org.example.Applet").unwrap();
        assert_eq!(
            dir.panel("Panel").get::<Wings>("plugins_wings").unwrap(),
            Some((ids(&["start"]), ids(&["org.example.Applet", "tray", "clock"])))
        );
        assert!(dir.panel("Dock").get::<Wings>("plugins_wings").is_err());
    }

    #[test]
    fn an_applet_on_the_dock_stays_there() {
        let dir = Dir::new();
        dir.entries(&["Panel", "Dock"]);
        dir.panel("Dock")
            .set("plugins_center", Some(ids(&["org.example.Applet"])))
            .unwrap();
        dir.add("org.example.Applet").unwrap();
        assert!(dir.panel("Panel").get::<Wings>("plugins_wings").is_err());
    }

    #[test]
    fn finds_the_panel_of_a_monitor() {
        let dir = Dir::new();
        dir.entries(&["Dock DP-1", "Panel DP-1"]);
        dir.add("org.example.Applet").unwrap();
        assert_eq!(
            dir.panel("Panel DP-1").get::<Wings>("plugins_wings").unwrap(),
            Some((vec![], ids(&["org.example.Applet"])))
        );
    }

    #[test]
    fn unreadable_applets_are_not_overwritten() {
        let dir = Dir::new();
        dir.entries(&["Panel"]);
        dir.panel("Panel").set("plugins_wings", 5).unwrap();
        assert!(dir.add("org.example.Applet").is_err());
        assert_eq!(dir.panel("Panel").get::<i32>("plugins_wings").unwrap(), 5);
    }

    #[test]
    fn fails_without_a_panel() {
        assert!(Dir::new().add("org.example.Applet").is_err());
    }
}
