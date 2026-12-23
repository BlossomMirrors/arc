use cxx_qt_lib::{QString, QUrl};
use ini::Ini;
use std::sync::{Mutex, OnceLock};

pub fn parse_flatpakref(content: &str) -> (String, String, String) {
    let ini = Ini::load_from_str(content).unwrap_or_default();
    let section = ini.section(Some("Flatpak Ref"));
    let get = |key: &str| section.and_then(|s| s.get(key)).unwrap_or("").to_string();
    let name = get("Name");
    let mut title = get("Title");
    if title.is_empty() {
        title = name.clone();
    }
    (title, name, get("Url"))
}

pub fn parse_flatpakrepo(content: &str) -> (String, String) {
    let ini = Ini::load_from_str(content).unwrap_or_default();
    let section = ini.section(Some("Flatpak Repo"));
    let get = |key: &str| section.and_then(|s| s.get(key)).unwrap_or("").to_string();
    (get("Title"), get("Url"))
}

pub fn is_pkg_file(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".deb")
        || lower.ends_with(".rpm")
        || lower.ends_with(".pkg.tar.xz")
        || lower.ends_with(".pkg.tar.zst")
        || lower.ends_with(".appimage")
        || lower.ends_with(".flatpak")
}

pub fn is_flatpak_bundle(path: &str) -> bool {
    path.to_lowercase().ends_with(".flatpak")
}

pub fn is_flatpakrepo(path: &str) -> bool {
    path.to_lowercase().ends_with(".flatpakrepo")
}

pub fn is_flatpakref(path: &str) -> bool {
    path.to_lowercase().ends_with(".flatpakref")
}

pub fn is_appimage(path: &str) -> bool {
    path.to_lowercase().ends_with(".appimage")
}

pub fn pkg_name_from_filename(filename: &str) -> String {
    if filename.ends_with(".deb") {
        return filename.split('_').next().unwrap_or(filename).to_string();
    }
    if filename.ends_with(".rpm") {
        let no_ext = filename.strip_suffix(".rpm").unwrap_or(filename);
        if let Some(i) = no_ext.find('-') {
            if no_ext[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
                return no_ext[..i].to_string();
            }
        }
        return no_ext.to_string();
    }
    let no_ext = filename
        .strip_suffix(".pkg.tar.zst")
        .or_else(|| filename.strip_suffix(".pkg.tar.xz"))
        .or_else(|| filename.strip_suffix(".appimage"))
        .or_else(|| filename.strip_suffix(".AppImage"))
        .or_else(|| filename.strip_suffix(".flatpak"))
        .unwrap_or(filename);
    no_ext.split('-').next().unwrap_or(no_ext).to_string()
}

fn local_path_from_arg(arg: &str) -> String {
    let path = if arg.starts_with("file:") {
        let mut url = QUrl::from(arg);
        if url.host_or_default().to_string().eq_ignore_ascii_case("localhost") {
            url.set_host(&QString::default());
        }
        url.to_local_file()
            .map(|p| p.to_string())
            .unwrap_or_else(|| arg.to_string())
    } else {
        arg.to_string()
    };
    std::path::absolute(&path)
        .ok()
        .and_then(|p| p.to_str().map(str::to_string))
        .unwrap_or(path)
}

#[derive(Debug, Clone)]
pub enum LaunchIntent {
    Detail { pkg_id: String },
    List { slug: String },
    InstallFlatpakref { source: String, is_local_file: bool },
    AddRepo { content: String },
    InstallFile { path: String, file_name: String, pkg_name: String, is_appimage: bool, is_bundle: bool },
}

impl LaunchIntent {
    pub fn opens_page(&self) -> bool {
        matches!(
            self,
            LaunchIntent::Detail { .. }
            | LaunchIntent::List { .. }
            | LaunchIntent::AddRepo { .. }
            | LaunchIntent::InstallFlatpakref { .. }
            | LaunchIntent::InstallFile { .. }
        )
    }
}

pub fn parse_args(args: &[String]) -> Option<LaunchIntent> {

    if let Some(a) = args.iter().find(|a| a.starts_with("appstream://") || a.starts_with("appstream:")) {
        let id = a
            .trim_start_matches("appstream://")
            .trim_start_matches("appstream:")
            .trim_start_matches("//")
            .trim_start_matches('/');
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        if !id.is_empty() {
            return Some(LaunchIntent::Detail { pkg_id: id.to_string() });
        }
    }

    if let Some(a) = args.iter().find(|a| a.starts_with("arc://") || a.starts_with("arc:")) {
        let rest = a
            .trim_start_matches("arc://")
            .trim_start_matches("arc:")
            .trim_start_matches("//");
        if let Some(slug) = rest.strip_prefix("list/").or_else(|| rest.strip_prefix("list")) {
            let slug = slug.trim_matches('/').trim();
            if !slug.is_empty() {
                return Some(LaunchIntent::List { slug: slug.to_string() });
            }
        }
    }

    if let Some(a) = args.iter().find(|a| a.starts_with("flatpak+https://") || a.starts_with("flatpak+http://")) {
        let url = a.trim_start_matches("flatpak+").to_string();
        let flathub_app_id = url
            .strip_prefix("https://dl.flathub.org/repo/appstream/")
            .or_else(|| url.strip_prefix("http://dl.flathub.org/repo/appstream/"))
            .and_then(|s| s.strip_suffix(".flatpakref"));
        return Some(match flathub_app_id {
            Some(id) => LaunchIntent::Detail { pkg_id: id.to_string() },
            None => LaunchIntent::InstallFlatpakref { source: url, is_local_file: false },
        });
    }

    let file_args: Vec<String> = args
        .iter()
        .skip(1)
        .map(|a| local_path_from_arg(a))
        .collect();

    if let Some(path) = file_args.iter().find(|a| is_flatpakref(a)) {
        return Some(LaunchIntent::InstallFlatpakref { source: path.clone(), is_local_file: true });
    }

    if let Some(path) = file_args.iter().find(|a| is_flatpakrepo(a)) {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        return Some(LaunchIntent::AddRepo { content });
    }

    if let Some(path) = file_args.iter().find(|a| is_pkg_file(a)) {
        let file_name = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string();
        let pkg_name = pkg_name_from_filename(&file_name);
        return Some(LaunchIntent::InstallFile {
            path: path.clone(),
            file_name,
            pkg_name,
            is_appimage: is_appimage(path),
            is_bundle: is_flatpak_bundle(path),
        });
    }

    None
}

static INTENT: OnceLock<Mutex<Option<LaunchIntent>>> = OnceLock::new();

pub fn init() {
    let args: Vec<String> = std::env::args().collect();
    let _ = INTENT.set(Mutex::new(parse_args(&args)));
}

pub fn set_intent(intent: Option<LaunchIntent>) {
    if let Some(slot) = INTENT.get() {
        *slot.lock().unwrap() = intent;
    }
}

pub fn pending_opens_page() -> bool {
    INTENT
        .get()
        .is_some_and(|m| m.lock().unwrap().as_ref().is_some_and(LaunchIntent::opens_page))
}

pub fn take_intent() -> Option<LaunchIntent> {
    INTENT.get().and_then(|m| m.lock().unwrap().take())
}

#[cfg(test)]
mod tests {
    use super::local_path_from_arg;

    #[test]
    fn file_uri_args() {
        assert_eq!(local_path_from_arg("file:///home/x/My%20App%C3%A4.AppImage"), "/home/x/My Appä.AppImage");
        assert_eq!(local_path_from_arg("file://localhost/tmp/a.deb"), "/tmp/a.deb");
        assert_eq!(local_path_from_arg("/tmp/c%20d.rpm"), "/tmp/c%20d.rpm");
    }
}
