use super::PackageProvider;
use anvil_appimage::{
    find_icons_in_dir, move_appimage, select_best_icon, set_executable_permissions,
};
use async_trait::async_trait;
use futures_util::future::join_all;
use futures_util::StreamExt;
use libarc::desktop_entry::{quote_exec_arg, DesktopEntry};
use libarc::{ArcError, Package, Provider};
use notify::{
    event::{AccessKind, AccessMode},
    Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
};
use reqwest::Client;
use std::env;
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::spawn;
use tokio::task::spawn_blocking;
use tracing::{debug, info, warn};
use uuid::Uuid;

pub struct AppImageProvider {
    pub appimages_dir: PathBuf,
    desktop_dir: PathBuf,
    data_dir: PathBuf,
    home: PathBuf,
    http: Client,
}

struct AppImageMeta {
    name: String,
    version: String,
    description: String,
    categories: String,
    update_info: String,
    icon_path: Option<PathBuf>,
}

impl AppImageProvider {
    pub fn new() -> Self {
        let home = PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/root".to_string()));
        Self {
            appimages_dir: home.join(".appimages"),
            desktop_dir: home.join(".local/share/applications"),
            data_dir: home.join(".local/share/arc/appimages"),
            home: home.clone(),
            http: Client::new(),
        }
    }

    fn hicolor_icon_path(&self, stem: &str, ext: &str) -> PathBuf {
        let size_dir = if ext == "svg" || ext == "svgz" {
            "scalable"
        } else {
            "256x256"
        };
        self.home
            .join(".local/share/icons/hicolor")
            .join(size_dir)
            .join("apps")
            .join(format!("arc-appimage-{}.{}", stem, ext))
    }

    async fn install_icon_to_hicolor(&self, stem: &str, icon_src: &Path) -> Option<String> {
        let ext = icon_src.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let is_svg = ext == "svg" || ext == "svgz";
        let bytes = fs::read(icon_src).await.ok()?;
        let icon_name = format!("arc-appimage-{}", stem);
        libarc::icons::install_icon(&icon_name, &bytes, is_svg)?;
        Some(icon_name)
    }

    fn info_file(&self, stem: &str) -> PathBuf {
        self.data_dir.join(format!("{}.info", stem))
    }

    fn desktop_file(&self, stem: &str) -> PathBuf {
        self.desktop_dir
            .join(format!("arc-appimage-{}.desktop", stem))
    }

    fn icon_file(&self, stem: &str) -> PathBuf {
        self.data_dir.join("icons").join(format!("{}.png", stem))
    }

    fn appimage_path(&self, stem: &str) -> PathBuf {
        self.appimages_dir.join(format!("{}.AppImage", stem))
    }

    /// Returns the actual on-disk path for an installed AppImage.
    /// Reads the stored PATH= from the .info file so the extension case (.AppImage vs
    /// .appimage) matches whatever was originally placed in the watch directory.
    async fn resolve_appimage_path(&self, stem: &str) -> PathBuf {
        if let Ok(content) = fs::read_to_string(self.info_file(stem)).await {
            if let Some(p) = content
                .lines()
                .find_map(|l| l.strip_prefix("PATH=").map(|v| v.to_string()))
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
            {
                if p.exists() {
                    return p;
                }
            }
        }
        self.appimage_path(stem)
    }

    fn stem_from_path(path: &Path) -> Option<String> {
        let name = path.file_name()?.to_str()?;
        // case-insensitive: handles .AppImage, .appimage, .APPIMAGE, etc.
        if name.to_lowercase().ends_with(".appimage") {
            Some(name[..name.len() - ".appimage".len()].to_string())
        } else {
            None
        }
    }

    async fn extract_metadata(&self, path: &Path) -> AppImageMeta {
        // Read .upd_info ELF section first, this is the canonical source per the AppImage
        // spec and works without FUSE/extraction.
        let p = path.to_path_buf();
        let elf_update_info =
            spawn_blocking(move || read_upd_info_from_elf(&p).unwrap_or_default())
                .await
                .unwrap_or_default();

        let extract_dir =
            env::temp_dir().join(format!("arc-appimage-{}", Uuid::new_v4().simple()));

        if fs::create_dir_all(&extract_dir).await.is_err() {
            let mut meta = AppImageMeta::default_from_path(path);
            meta.update_info = elf_update_info;
            return meta;
        }

        let path_for_extract = path.to_path_buf();
        spawn_blocking(move || {
            set_executable_permissions(&path_for_extract, false);
        })
        .await
        .ok();

        let extract_ok = Command::new(path)
            .current_dir(&extract_dir)
            .arg("--appimage-extract")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !extract_ok {
            let _ = fs::remove_dir_all(&extract_dir).await;
            let mut meta = AppImageMeta::default_from_path(path);
            meta.update_info = elf_update_info;
            return meta;
        }

        let squashfs = extract_dir.join("squashfs-root");
        let mut meta = Self::read_squashfs_meta(&squashfs, path).await;

        // ELF section is canonical, override whatever the desktop file said
        if !elf_update_info.is_empty() {
            meta.update_info = elf_update_info;
        }

        // Copy icon out before the extraction dir is deleted
        if let Some(ref icon_src) = meta.icon_path.clone() {
            if icon_src.exists() {
                let ext = icon_src
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png");
                let icon_tmp = env::temp_dir().join(format!(
                    "arc-icon-{}.{}",
                    Uuid::new_v4().simple(),
                    ext
                ));
                if fs::copy(icon_src, &icon_tmp).await.is_ok() {
                    meta.icon_path = Some(icon_tmp);
                } else {
                    meta.icon_path = None;
                }
            } else {
                meta.icon_path = None;
            }
        }

        let _ = fs::remove_dir_all(&extract_dir).await;
        meta
    }

    async fn read_squashfs_meta(squashfs: &Path, appimage_path: &Path) -> AppImageMeta {
        let desktop_content = Self::find_desktop_content(squashfs).await;
        let mut meta = if let Some(ref content) = desktop_content {
            parse_desktop(content)
        } else {
            AppImageMeta::default_from_path(appimage_path)
        };

        if let Some(appstream) = Self::find_appstream(squashfs).await {
            if meta.description.is_empty() {
                meta.description = appstream;
            }
        }

        // Prefer the icon referenced by the desktop file's Icon= field so we get
        // the actual application icon, not a bundled library icon.
        let icon_name = desktop_content
            .as_deref()
            .and_then(|c| {
                c.lines()
                    .find_map(|l| l.strip_prefix("Icon=").map(|v| v.trim().to_string()))
            })
            .filter(|s| !s.is_empty() && !s.contains('/'));

        let sq = squashfs.to_path_buf();
        meta.icon_path = spawn_blocking(move || {
            if let Some(ref name) = icon_name {
                if let Some(path) = find_named_icon(&sq, name) {
                    return Some(path);
                }
            }
            let icons = find_icons_in_dir(&sq);
            select_best_icon(icons)
        })
        .await
        .unwrap_or(None);

        meta
    }

    async fn find_desktop_content(squashfs: &Path) -> Option<String> {
        // Collect all .desktop files at the squashfs root (AppImage convention).
        let mut candidates: Vec<String> = Vec::new();
        if let Ok(mut entries) = fs::read_dir(squashfs).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
                    if let Ok(content) = fs::read_to_string(&p).await {
                        candidates.push(content);
                    }
                }
            }
        }

        // Pick the best candidate: skip hidden/secondary entries (NoDisplay, "Quit …", etc.)
        let is_primary = |c: &str| {
            let hidden = c
                .lines()
                .any(|l| l == "NoDisplay=true" || l == "Hidden=true");
            if hidden {
                return false;
            }
            let name = c
                .lines()
                .find_map(|l| l.strip_prefix("Name="))
                .unwrap_or("")
                .to_lowercase();
            !name.starts_with("quit")
                && !name.ends_with(" quit")
                && !name.starts_with("tray")
                && !name.ends_with(" tray")
        };

        if let Some(primary) = candidates.iter().find(|c| is_primary(c)) {
            return Some(primary.clone());
        }
        if let Some(first) = candidates.into_iter().next() {
            return Some(first);
        }

        // Fallback: usr/share/applications/
        let apps_dir = squashfs.join("usr/share/applications");
        if let Ok(mut entries) = fs::read_dir(&apps_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("desktop") {
                    if let Ok(content) = fs::read_to_string(&p).await {
                        if is_primary(&content) {
                            return Some(content);
                        }
                    }
                }
            }
        }
        None
    }

    async fn find_appstream(squashfs: &Path) -> Option<String> {
        for dir in &["usr/share/metainfo", "usr/share/appdata"] {
            let d = squashfs.join(dir);
            if let Ok(mut entries) = fs::read_dir(&d).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let p = entry.path();
                    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext == "xml" || ext == "appdata.xml" || ext == "metainfo.xml" {
                        if let Ok(content) = fs::read_to_string(&p).await {
                            return extract_appstream_summary(&content);
                        }
                    }
                }
            }
        }
        None
    }

    async fn process_appimage(&self, path: &Path, stem: &str) -> Result<(), ArcError> {
        fs::create_dir_all(&self.appimages_dir)
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;
        fs::create_dir_all(&self.data_dir)
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;
        fs::create_dir_all(&self.desktop_dir)
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;
        fs::create_dir_all(self.data_dir.join("icons"))
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;

        // make executable using anvil-appimage
        let path_for_perms = path.to_path_buf();
        spawn_blocking(move || {
            set_executable_permissions(&path_for_perms, false);
        })
        .await
        .ok();

        let meta = self.extract_metadata(path).await;

        // copy icon to stable data location, preserving the source extension
        let icon_dest = if let Some(ref icon_src) = meta.icon_path {
            let ext = icon_src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png");
            let dest = self
                .data_dir
                .join("icons")
                .join(format!("{}.{}", stem, ext));
            let ok = fs::copy(icon_src, &dest).await.is_ok();
            let _ = fs::remove_file(icon_src).await; // remove the temp copy
            if ok {
                Some(dest)
            } else {
                None
            }
        } else {
            None
        };

        // install into hicolor so GNOME Shell / app launchers pick it up
        let hicolor_name = if let Some(ref src) = icon_dest {
            self.install_icon_to_hicolor(stem, src).await
        } else {
            None
        };

        // prefer hicolor theme name for .desktop Icon= (better integration); fall back to full path
        let icon_str = hicolor_name
            .clone()
            .or_else(|| icon_dest.as_ref().map(|p| p.to_string_lossy().to_string()))
            .unwrap_or_else(|| "application-x-executable".to_string());

        // write .desktop file
        let categories = if meta.categories.is_empty() {
            "Utility;".to_string()
        } else {
            meta.categories.clone()
        };
        let entry = DesktopEntry {
            name: meta.name.clone(),
            comment: meta.description.clone(),
            exec: quote_exec_arg(&path.display().to_string()),
            icon: icon_str,
            categories,
            version: meta.version.clone(),
            extra: vec![
                ("X-AppImage-Path".to_string(), path.display().to_string()),
                ("X-AppImage-Update-Information".to_string(), meta.update_info.clone()),
            ],
            ..Default::default()
        };
        entry
            .write(&self.desktop_file(stem))
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;

        // write .info file, ICON_PATH lets the frontend and cleanup find the icon
        let info = format!(
            "STEM={}\nNAME={}\nVERSION={}\nDESCRIPTION={}\nPATH={}\nUPDATE_INFO={}\nICON_PATH={}\n",
            stem,
            meta.name,
            meta.version,
            meta.description,
            path.display(),
            meta.update_info,
            icon_dest
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
        );
        let info_path = self.info_file(stem);
        let info = info + &preserved_info_lines(&info_path).await;
        fs::write(&info_path, &info)
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;

        // refresh desktop db
        let _ = Command::new("update-desktop-database")
            .arg(self.desktop_dir.to_str().unwrap_or(""))
            .status()
            .await;

        info!("AppImage processed: {} ({})", meta.name, stem);
        Ok(())
    }

    /// Called on daemon start to ensure all AppImages in ~/.appimages have desktop entries,
    /// and all orphaned .info files (whose AppImage was removed) are cleaned up.
    pub async fn scan_and_sync(&self) {
        // create appimages dir if missing
        let _ = fs::create_dir_all(&self.appimages_dir).await;

        // find all .AppImage files
        let mut found_stems: Vec<String> = Vec::new();
        if let Ok(mut entries) = fs::read_dir(&self.appimages_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if let Some(stem) = Self::stem_from_path(&path) {
                    found_stems.push(stem.clone());
                    if let Err(e) = self.process_appimage(&path, &stem).await {
                        warn!("Failed to process AppImage {}: {}", stem, e);
                    }
                }
            }
        }

        // cleanup orphaned .info files
        if let Ok(mut entries) = fs::read_dir(&self.data_dir).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("info") {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if !found_stems.contains(&stem.to_string()) {
                        info!("Orphaned AppImage info, cleaning up: {}", stem);
                        self.cleanup_stem(stem).await;
                    }
                }
            }
        }
    }

    /// Spawn inotify watcher on ~/.appimages. Returns the watcher (must be kept alive).
    pub fn start_watcher(provider: std::sync::Arc<Self>) -> anyhow::Result<RecommendedWatcher> {
        let appimages_dir = provider.appimages_dir.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<notify::Result<Event>>();

        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })?;
        watcher.watch(&appimages_dir, RecursiveMode::NonRecursive)?;

        spawn(async move {
            while let Some(res) = rx.recv().await {
                match res {
                    Ok(event) => {
                        handle_watch_event(&provider, event).await;
                    }
                    Err(e) => warn!("AppImage watch error: {}", e),
                }
            }
        });

        info!("Watching {:?} for AppImages", appimages_dir);
        Ok(watcher)
    }

    async fn cleanup_stem(&self, stem: &str) {
        // read icon path before deleting the .info file
        let icon_path = match fs::read_to_string(self.info_file(stem)).await {
            Ok(content) => content
                .lines()
                .find_map(|l| l.strip_prefix("ICON_PATH=").map(|v| v.to_string()))
                .filter(|s| !s.is_empty()),
            Err(_) => None,
        };

        let _ = fs::remove_file(self.desktop_file(stem)).await;
        if let Some(ref path) = icon_path {
            let _ = fs::remove_file(path).await;
        } else {
            // legacy fallback for info files written before ICON_PATH was added
            let _ = fs::remove_file(self.icon_file(stem)).await;
        }

        // remove hicolor icons (try all known extensions)
        for ext in ["svg", "svgz", "png"] {
            let p = self.hicolor_icon_path(stem, ext);
            if p.exists() {
                let _ = fs::remove_file(&p).await;
            }
        }

        let _ = fs::remove_file(self.info_file(stem)).await;
        let _ = Command::new("update-desktop-database")
            .arg(self.desktop_dir.to_str().unwrap_or(""))
            .status()
            .await;
        let hicolor_root = self.home.join(".local/share/icons/hicolor");
        let _ = Command::new("gtk-update-icon-cache")
            .arg("-f")
            .arg("-t")
            .arg(&hicolor_root)
            .status()
            .await;
    }

    async fn read_installed(&self) -> Result<Vec<Package>, ArcError> {
        let mut entries = match fs::read_dir(&self.data_dir).await {
            Ok(e) => e,
            Err(_) => return Ok(Vec::new()),
        };
        let mut packages = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("info") {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&path).await {
                if let Some(pkg) = parse_info(&content) {
                    packages.push(pkg);
                }
            }
        }
        Ok(packages)
    }

    pub async fn fetch_all(&self) -> Result<Vec<Package>, ArcError> {
        self.read_installed().await
    }
}

fn is_appimage_path(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_lowercase().ends_with(".appimage"))
        .unwrap_or(false)
}

async fn process_if_new(provider: &AppImageProvider, path: &std::path::Path) {
    if let Some(stem) = AppImageProvider::stem_from_path(path) {
        if path.exists() && !provider.info_file(&stem).exists() {
            info!("AppImage detected in watch dir: {}", stem);
            if let Err(e) = provider.process_appimage(path, &stem).await {
                warn!("Failed to process {}: {}", stem, e);
            }
        }
    }
}

async fn handle_watch_event(provider: &AppImageProvider, event: Event) {
    match event.kind {
        // IN_MOVED_TO (mv same-fs) arrives as Create, file is complete immediately
        EventKind::Create(_) => {
            for path in event.paths {
                if is_appimage_path(&path) {
                    process_if_new(provider, &path).await;
                }
            }
        }
        // IN_CLOSE_WRITE fires when a cp/download finishes writing, file is complete
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => {
            for path in event.paths {
                if is_appimage_path(&path) {
                    process_if_new(provider, &path).await;
                }
            }
        }
        EventKind::Remove(_) => {
            for path in event.paths {
                debug!("Remove event: {:?}", path);
                if let Some(stem) = AppImageProvider::stem_from_path(&path) {
                    info!("AppImage removed from watch dir: {}", stem);
                    provider.cleanup_stem(&stem).await;
                }
            }
        }
        _ => {}
    }
}

/// Look for an icon by name in the standard locations inside a squashfs root.
/// Returns the first match found, preferring larger sizes.
fn find_named_icon(squashfs: &Path, icon_name: &str) -> Option<PathBuf> {
    // Root level (e.g. myapp.png beside the .desktop file)
    for ext in ["svg", "svgz", "png", "xpm"] {
        let p = squashfs.join(format!("{}.{}", icon_name, ext));
        if p.exists() {
            return Some(p);
        }
    }
    // hicolor theme, largest sizes first
    let hicolor = squashfs.join("usr/share/icons/hicolor");
    for size in [
        "512x512", "256x256", "128x128", "64x64", "48x48", "scalable", "32x32",
    ] {
        for ext in ["png", "svg", "svgz", "xpm"] {
            let p = hicolor
                .join(size)
                .join("apps")
                .join(format!("{}.{}", icon_name, ext));
            if p.exists() {
                return Some(p);
            }
        }
    }
    // pixmaps fallback
    for ext in ["png", "svg", "svgz", "xpm"] {
        let p = squashfs
            .join("usr/share/pixmaps")
            .join(format!("{}.{}", icon_name, ext));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn parse_desktop(content: &str) -> AppImageMeta {
    let mut meta = AppImageMeta {
        name: String::new(),
        version: String::new(),
        description: String::new(),
        categories: String::new(),
        update_info: String::new(),
        icon_path: None,
    };
    // Only parse the [Desktop Entry] section.
    // Action sections like [Desktop Action quit] have their own
    // Name= lines that must be ignored.
    let mut in_entry_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_entry_section = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_entry_section {
            continue;
        }
        if let Some(v) = line.strip_prefix("Name=") {
            meta.name = v.to_string();
        } else if let Some(v) = line.strip_prefix("Version=") {
            meta.version = v.to_string();
        } else if let Some(v) = line.strip_prefix("Comment=") {
            meta.description = v.to_string();
        } else if let Some(v) = line.strip_prefix("Categories=") {
            meta.categories = v.to_string();
        } else if let Some(v) = line.strip_prefix("X-AppImage-Update-Information=") {
            meta.update_info = v.to_string();
        } else if let Some(v) = line.strip_prefix("X-AppImage-Version=") {
            if meta.version.is_empty() || meta.version == "1.0" {
                meta.version = v.to_string();
            }
        }
    }
    meta
}

fn extract_appstream_summary(xml: &str) -> Option<String> {
    // minimal XML scan: find first <summary> text
    let tag = "<summary>";
    let end_tag = "</summary>";
    let start = xml.find(tag)? + tag.len();
    let end = xml[start..].find(end_tag)?;
    let summary = xml[start..start + end].trim().to_string();
    if summary.is_empty() {
        None
    } else {
        Some(summary)
    }
}

impl AppImageMeta {
    fn default_from_path(path: &Path) -> Self {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown App")
            .to_string();
        // strip common version suffixes like "-1.0.0-x86_64" for display name
        let name = stem
            .split(|c: char| c == '-' || c == '_')
            .next()
            .unwrap_or(&stem)
            .to_string();
        Self {
            name,
            version: String::new(),
            description: String::new(),
            categories: String::new(),
            update_info: String::new(),
            icon_path: None,
        }
    }
}

fn parse_info(content: &str) -> Option<Package> {
    let mut stem = String::new();
    let mut name = String::new();
    let mut version = String::new();
    let mut description = String::new();
    let mut path = String::new();
    let mut icon_path = String::new();

    for line in content.lines() {
        if let Some(v) = line.strip_prefix("STEM=") {
            stem = v.to_string();
        } else if let Some(v) = line.strip_prefix("NAME=") {
            name = v.to_string();
        } else if let Some(v) = line.strip_prefix("VERSION=") {
            version = v.to_string();
        } else if let Some(v) = line.strip_prefix("DESCRIPTION=") {
            description = v.to_string();
        } else if let Some(v) = line.strip_prefix("PATH=") {
            path = v.to_string();
        } else if let Some(v) = line.strip_prefix("ICON_PATH=") {
            icon_path = v.to_string();
        }
    }

    if stem.is_empty() {
        return None;
    }

    let display_name = if name.is_empty() { stem.clone() } else { name };
    let desc = if description.is_empty() {
        "AppImage application".to_string()
    } else {
        description
    };

    Some(Package {
        id: format!("appimage:{}", stem),
        name: display_name,
        version,
        description: desc,
        provider: Provider::AppImage,
        installed: std::path::Path::new(&path).exists(),
        icon_url: if icon_path.is_empty() {
            None
        } else {
            Some(libarc::media::normalize_local_ref(&icon_path))
        },
        remote: None,
        screenshots: vec![],
            developer_name: None,
            homepage_url: None,
            content_rating: None,
            is_runtime: false,
            applet: false,
            categories: vec![],
    })
}

#[async_trait]
impl PackageProvider for AppImageProvider {
    async fn search(&self, query: &str) -> Result<Vec<Package>, ArcError> {
        let q = query.to_lowercase();
        let installed = self.read_installed().await?;
        Ok(installed
            .into_iter()
            .filter(|p| p.name.to_lowercase().contains(&q) || p.id.to_lowercase().contains(&q))
            .collect())
    }

    async fn search_category(&self, _category: &str) -> Result<Vec<Package>, ArcError> {
        Ok(Vec::new())
    }

    async fn get_app_info(&self, package_id: &str) -> Result<Option<Package>, ArcError> {
        let installed = self.read_installed().await?;
        Ok(installed.into_iter().find(|p| p.id == package_id))
    }

    async fn list_installed(&self) -> Result<Vec<Package>, ArcError> {
        self.read_installed().await
    }

    async fn install(&self, package_id: &str) -> Result<(), ArcError> {
        let src = PathBuf::from(package_id);
        let stem = Self::stem_from_path(&src).ok_or_else(|| {
            ArcError::ProviderError(format!("Not an AppImage path: {}", package_id))
        })?;

        fs::create_dir_all(&self.appimages_dir)
            .await
            .map_err(|e| ArcError::ProviderError(e.to_string()))?;

        let dest = self.appimage_path(&stem);

        // if file is already in ~/.appimages, just process it
        if src == dest {
            return self.process_appimage(&dest, &stem).await;
        }

        // use anvil-appimage for a cross-device-safe move (rename, fallback to copy+delete)
        // destination is the full target file path, not a directory
        let src_str = src.to_str().unwrap_or("").to_string();
        let dest_path = dest.clone();
        let file_name = dest.file_name().unwrap_or_default().to_os_string();
        let moved = spawn_blocking(move || {
            move_appimage(&src_str, &dest_path, &file_name, false)
        })
        .await
        .unwrap_or(false);

        if !moved {
            return Err(ArcError::ProviderError(
                "Failed to move AppImage to install directory".to_string(),
            ));
        }

        self.process_appimage(&dest, &stem).await
    }

    async fn remove(&self, package_id: &str) -> Result<(), ArcError> {
        let stem = package_id.strip_prefix("appimage:").ok_or_else(|| {
            ArcError::ProviderError(format!("Invalid AppImage id: {}", package_id))
        })?;

        let appimage = self.resolve_appimage_path(stem).await;
        let _ = fs::remove_file(&appimage).await;
        self.cleanup_stem(stem).await;
        Ok(())
    }

    async fn list_updates(&self) -> Result<Vec<Package>, ArcError> {
        let installed = self.read_installed().await?;

        let mut with_info: Vec<(Package, PathBuf, String, Option<String>)> = Vec::new();
        let mut no_info: Vec<(Package, PathBuf)> = Vec::new();

        for pkg in installed {
            let stem = pkg.id.strip_prefix("appimage:").unwrap_or("").to_string();

            let stored = fs::read_to_string(self.info_file(&stem)).await.unwrap_or_default();
            let stored_update_info = info_value(&stored, "UPDATE_INFO").unwrap_or_default();
            let stored_tag = info_value(&stored, "UPDATE_TAG");

            let appimage_path = self.resolve_appimage_path(&stem).await;
            if !appimage_path.exists() {
                continue;
            }

            let update_info = if !stored_update_info.is_empty() {
                stored_update_info
            } else {
                let p = appimage_path.clone();
                spawn_blocking(move || read_upd_info_from_elf(&p).unwrap_or_default())
                    .await
                    .unwrap_or_default()
            };

            if !update_info.is_empty() {
                with_info.push((pkg, appimage_path, update_info, stored_tag));
            } else {
                // No embedded update info, fall back to GitHub search based on filename
                no_info.push((pkg, appimage_path));
            }
        }

        let http = &self.http;

        let known_futures =
            with_info
                .iter()
                .map(|(pkg, appimage_path, update_info, stored_tag)| async move {
                    if let Some(gh) = parse_github_info(update_info) {
                        match github_latest_release(http, &gh.owner, &gh.repo, &gh.asset_glob).await
                        {
                            Some((remote_tag, _)) => {
                                let stem =
                                    pkg.id.strip_prefix("appimage:").unwrap_or_default();
                                let (_, stem_version) =
                                    parse_stem_name_version(stem).unwrap_or_default();
                                has_release_update(
                                    stored_tag.as_deref(),
                                    &stem_version,
                                    &pkg.version,
                                    &remote_tag,
                                )
                            }
                            None => false,
                        }
                    } else {
                        check_update_available(appimage_path).await
                    }
                });

        let guess_futures = no_info.iter().map(|(pkg, _)| {
            let stem = pkg.id.strip_prefix("appimage:").unwrap_or("").to_string();
            let info_path = self.info_file(&stem);
            let version = pkg.version.clone();
            async move { guess_github_update_available(http, &stem, &version, &info_path).await }
        });

        let (known_results, guess_results) = tokio::join!(
            join_all(known_futures),
            join_all(guess_futures),
        );

        let updates = with_info
            .into_iter()
            .zip(known_results)
            .filter_map(|((pkg, _, _, _), has_update)| if has_update { Some(pkg) } else { None })
            .chain(
                no_info
                    .into_iter()
                    .zip(guess_results)
                    .filter_map(|((pkg, _), has_update)| if has_update { Some(pkg) } else { None }),
            )
            .collect();

        Ok(updates)
    }

    async fn update(&self, package_id: &str) -> Result<(), ArcError> {
        let stem = package_id.strip_prefix("appimage:").ok_or_else(|| {
            ArcError::ProviderError(format!("Invalid AppImage id: {}", package_id))
        })?;

        let appimage_path = self.resolve_appimage_path(stem).await;
        if !appimage_path.exists() {
            return Err(ArcError::PackageNotFound(package_id.to_string()));
        }

        let stored_update_info = fs::read_to_string(self.info_file(stem))
            .await
            .ok()
            .and_then(|c| {
                c.lines()
                    .find_map(|l| l.strip_prefix("UPDATE_INFO=").map(|v| v.to_string()))
            })
            .unwrap_or_default();

        // Same ELF fallback as list_updates, handles .info files written before ELF reading
        let update_info = if !stored_update_info.is_empty() {
            stored_update_info
        } else {
            let p = appimage_path.clone();
            spawn_blocking(move || read_upd_info_from_elf(&p).unwrap_or_default())
                .await
                .unwrap_or_default()
        };

        let mut installed_tag: Option<String> = None;

        if let Some(gh) = parse_github_info(&update_info) {
            match github_latest_release(&self.http, &gh.owner, &gh.repo, &gh.asset_glob).await {
                Some((tag, download_url)) => {
                    info!(
                        "Downloading {} update from GitHub ({}) - {}",
                        stem, tag, download_url
                    );
                    download_github_update(&self.http, &download_url, &appimage_path).await?;
                    installed_tag = Some(tag);
                }
                None => warn!("GitHub release lookup failed for {}", stem),
            }
        }

        if installed_tag.is_none() {
            // For AppImages with no embedded update info, try GitHub repo search
            if update_info.is_empty() {
                let info_path = self.info_file(stem);
                if let Some((owner, repo)) =
                    get_github_repo_for_stem(&self.http, stem, &info_path).await
                {
                    if let Some((tag, dl_url)) =
                        github_latest_release(&self.http, &owner, &repo, "*.appimage").await
                    {
                        info!(
                            "Downloading {} update via GitHub search ({}) - {}",
                            stem, tag, dl_url
                        );
                        download_github_update(&self.http, &dl_url, &appimage_path).await?;
                        installed_tag = Some(tag);
                    }
                }
            }

            if installed_tag.is_none() {
                let status = Command::new("AppImageUpdate")
                    .arg(&appimage_path)
                    .status()
                    .await
                    .map_err(|_| {
                        ArcError::ProviderError(
                            "AppImageUpdate not found. Install it to enable AppImage updates."
                                .to_string(),
                        )
                    })?;
                if !status.success() {
                    return Err(ArcError::ProviderError("AppImageUpdate failed".to_string()));
                }
            }
        }

        // re-process metadata (version may have changed)
        self.process_appimage(&appimage_path, stem).await?;

        if let Some(tag) = installed_tag {
            set_info_value(&self.info_file(stem), "UPDATE_TAG", &tag).await;
        }

        Ok(())
    }

    async fn run(&self, package_id: &str) -> Result<(), ArcError> {
        let stem = package_id.strip_prefix("appimage:").ok_or_else(|| {
            ArcError::ProviderError(format!("Invalid AppImage id: {}", package_id))
        })?;

        let appimage_path = self.resolve_appimage_path(stem).await;
        if !appimage_path.exists() {
            return Err(ArcError::PackageNotFound(package_id.to_string()));
        }

        tokio::process::Command::new(&appimage_path)
            .spawn()
            .map_err(|e| ArcError::ProviderError(format!("Failed to launch AppImage: {}", e)))?;

        Ok(())
    }
}

// ELF integer readers -------------------------------------------------------

fn elf_u16(buf: &[u8], off: usize, le: bool) -> u64 {
    let b: [u8; 2] = buf[off..off + 2].try_into().unwrap_or([0; 2]);
    (if le {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    }) as u64
}
fn elf_u32(buf: &[u8], off: usize, le: bool) -> u64 {
    let b: [u8; 4] = buf[off..off + 4].try_into().unwrap_or([0; 4]);
    (if le {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    }) as u64
}
fn elf_u64(buf: &[u8], off: usize, le: bool) -> u64 {
    let b: [u8; 8] = buf[off..off + 8].try_into().unwrap_or([0; 8]);
    if le {
        u64::from_le_bytes(b)
    } else {
        u64::from_be_bytes(b)
    }
}

/// Read the `.upd_info` ELF section from an AppImage binary.
/// This is the canonical source of AppImage update information per the spec.
/// It works without FUSE or extracting the squashfs payload.
fn read_upd_info_from_elf(path: &Path) -> Option<String> {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};

    let mut f = File::open(path).ok()?;

    let mut ident = [0u8; 8];
    f.read_exact(&mut ident).ok()?;
    if &ident[..4] != b"\x7fELF" {
        return None;
    }

    let is64 = ident[4] == 2;
    let le = ident[5] == 1;
    let ehdr_size: usize = if is64 { 64 } else { 52 };

    f.seek(SeekFrom::Start(0)).ok()?;
    let mut ehdr = vec![0u8; ehdr_size];
    f.read_exact(&mut ehdr).ok()?;

    let (e_shoff, e_shentsize, e_shnum, e_shstrndx) = if is64 {
        (
            elf_u64(&ehdr, 40, le),
            elf_u16(&ehdr, 58, le),
            elf_u16(&ehdr, 60, le),
            elf_u16(&ehdr, 62, le),
        )
    } else {
        (
            elf_u32(&ehdr, 32, le),
            elf_u16(&ehdr, 46, le),
            elf_u16(&ehdr, 48, le),
            elf_u16(&ehdr, 50, le),
        )
    };

    if e_shoff == 0 || e_shnum == 0 || e_shstrndx >= e_shnum {
        return None;
    }

    let sh_entry_size: usize = if is64 { 64 } else { 40 };

    // Read section header string table
    let strtab_shdr = e_shoff + e_shstrndx * e_shentsize;
    f.seek(SeekFrom::Start(strtab_shdr)).ok()?;
    let mut sh = vec![0u8; sh_entry_size];
    f.read_exact(&mut sh).ok()?;
    let (strtab_off, strtab_size) = if is64 {
        (elf_u64(&sh, 24, le), elf_u64(&sh, 32, le))
    } else {
        (elf_u32(&sh, 16, le), elf_u32(&sh, 20, le))
    };

    f.seek(SeekFrom::Start(strtab_off)).ok()?;
    let mut strtab = vec![0u8; strtab_size.min(1 << 20) as usize];
    f.read_exact(&mut strtab).ok()?;

    // Scan all section headers for .upd_info
    for i in 0..e_shnum {
        f.seek(SeekFrom::Start(e_shoff + i * e_shentsize)).ok()?;
        sh.iter_mut().for_each(|b| *b = 0);
        f.read_exact(&mut sh).ok()?;

        let sh_name = elf_u32(&sh, 0, le) as usize;
        if sh_name >= strtab.len() {
            continue;
        }
        let name_end = strtab[sh_name..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| sh_name + p)
            .unwrap_or(strtab.len());

        if &strtab[sh_name..name_end] != b".upd_info" {
            continue;
        }

        let (sec_off, sec_size) = if is64 {
            (elf_u64(&sh, 24, le), elf_u64(&sh, 32, le))
        } else {
            (elf_u32(&sh, 16, le), elf_u32(&sh, 20, le))
        };

        f.seek(SeekFrom::Start(sec_off)).ok()?;
        let mut content = vec![0u8; sec_size.min(2048) as usize];
        f.read_exact(&mut content).ok()?;

        let end = content
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(content.len());
        let s = std::str::from_utf8(&content[..end])
            .ok()?
            .trim()
            .to_string();
        return if s.is_empty() { None } else { Some(s) };
    }

    None
}

// GitHub update helpers -----------------------------------------------------

struct GitHubInfo {
    owner: String,
    repo: String,
    asset_glob: String,
}

fn parse_github_info(update_info: &str) -> Option<GitHubInfo> {
    let parts: Vec<&str> = update_info.splitn(5, '|').collect();
    if parts.len() >= 5 && parts[0] == "gh-releases-zsync" {
        let glob = parts[4]
            .strip_suffix(".zsync")
            .unwrap_or(parts[4])
            .to_string();
        return Some(GitHubInfo {
            owner: parts[1].to_string(),
            repo: parts[2].to_string(),
            asset_glob: glob,
        });
    }
    if parts.len() >= 2 && parts[0] == "zsync" {
        let url = parts[1];
        if url.contains("github.com") {
            // https://github.com/{owner}/{repo}/releases/...
            let stripped = url
                .trim_start_matches("https://github.com/")
                .trim_start_matches("http://github.com/");
            let url_parts: Vec<&str> = stripped.splitn(3, '/').collect();
            if url_parts.len() >= 2 {
                let filename = url.rsplit('/').next().unwrap_or("*.AppImage");
                let glob = filename
                    .strip_suffix(".zsync")
                    .unwrap_or(filename)
                    .to_string();
                return Some(GitHubInfo {
                    owner: url_parts[0].to_string(),
                    repo: url_parts[1].to_string(),
                    asset_glob: glob,
                });
            }
        }
    }
    None
}

fn glob_matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !name.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            return name[pos..].ends_with(part);
        } else if let Some(found) = name[pos..].find(part) {
            pos += found + part.len();
        } else {
            return false;
        }
    }
    true
}

fn versions_differ(local: &str, remote_tag: &str) -> bool {
    let norm = |s: &str| s.trim_start_matches('v').to_lowercase();
    norm(local) != norm(remote_tag)
}

const RELEASE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(15 * 60);

type ReleaseCache =
    std::collections::HashMap<String, (std::time::Instant, (String, String))>;

fn release_cache() -> &'static std::sync::Mutex<ReleaseCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<ReleaseCache>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(ReleaseCache::new()))
}

fn cached_release(key: &str) -> Option<(String, String)> {
    let cache = release_cache().lock().ok()?;
    let (stored_at, value) = cache.get(key)?;
    (stored_at.elapsed() < RELEASE_CACHE_TTL).then(|| value.clone())
}

async fn github_latest_release(
    http: &Client,
    owner: &str,
    repo: &str,
    asset_glob: &str,
) -> Option<(String, String)> {
    let cache_key = format!("{owner}/{repo}/{asset_glob}");
    if let Some(hit) = cached_release(&cache_key) {
        return Some(hit);
    }
    let url = format!(
        "https://api.github.com/repos/{}/{}/releases/latest",
        owner, repo
    );
    let resp = http
        .get(&url)
        .header("User-Agent", "arc-daemon/1.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let tag = json.get("tag_name")?.as_str()?.to_string();
    let assets = json.get("assets")?.as_array()?;
    let glob_lower = asset_glob.to_lowercase();
    for asset in assets {
        let name = asset.get("name")?.as_str()?;
        if glob_matches(&glob_lower, &name.to_lowercase()) {
            let dl = asset.get("browser_download_url")?.as_str()?.to_string();
            let found = (tag, dl);
            if let Ok(mut cache) = release_cache().lock() {
                cache.insert(cache_key, (std::time::Instant::now(), found.clone()));
            }
            return Some(found);
        }
    }
    None
}

async fn download_github_update(http: &Client, url: &str, dest: &Path) -> Result<(), ArcError> {
    let resp = http
        .get(url)
        .header("User-Agent", "arc-daemon/1.0")
        .send()
        .await
        .map_err(|e| ArcError::ProviderError(format!("Download request failed: {}", e)))?;
    if !resp.status().is_success() {
        return Err(ArcError::ProviderError(format!(
            "Download HTTP {}",
            resp.status()
        )));
    }
    let tmp = dest.with_extension("download.tmp");
    let mut file = tokio::fs::File::create(&tmp)
        .await
        .map_err(|e| ArcError::ProviderError(format!("Failed to create temp file: {}", e)))?;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|e| ArcError::ProviderError(format!("Download stream error: {}", e)))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| ArcError::ProviderError(format!("Write error: {}", e)))?;
    }
    file.flush().await.ok();
    drop(file);
    tokio::fs::rename(&tmp, dest)
        .await
        .map_err(|e| ArcError::ProviderError(format!("Failed to place downloaded file: {}", e)))?;
    Ok(())
}

async fn check_update_available(appimage_path: &Path) -> bool {
    let Ok(output) = Command::new("AppImageUpdate")
        .arg("--check-for-update")
        .arg(appimage_path)
        .output()
        .await
    else {
        return false; // tool not installed
    };
    // exit code 1 = update available, 0 = up to date
    output.status.code() == Some(1)
}

// GitHub search fallback for AppImages without embedded update info

/// Parse an AppImage stem like `winboat-0.8.7-x86_64` into `("winboat", "0.8.7")`.
fn parse_stem_name_version(stem: &str) -> Option<(String, String)> {
    const ARCH: &[&str] = &[
        "x86_64", "x86-64", "aarch64", "arm64", "i386", "i686", "armhf", "armv7l", "armv7", "arm",
        "linux",
    ];
    let parts: Vec<&str> = stem.split('-').collect();
    let mut name_parts: Vec<&str> = Vec::new();
    let mut version = String::new();
    for &part in &parts {
        if version.is_empty() {
            let pl = part.to_lowercase();
            if ARCH.contains(&pl.as_str()) {
                continue;
            }
            if part.chars().next().map_or(false, |c| c.is_ascii_digit()) && part.contains('.') {
                version = part.to_string();
            } else {
                name_parts.push(part);
            }
        }
        // after finding version, ignore remaining parts (arch suffixes, build IDs)
    }
    if name_parts.is_empty() {
        return None;
    }
    Some((name_parts.join("-").to_lowercase(), version))
}

/// Search GitHub for a repository matching `name` that has AppImage release assets.
/// Returns `(owner, repo)` for the first match found.
async fn search_github_appimage_repo(http: &Client, name: &str) -> Option<(String, String)> {
    if name.len() < 3 {
        return None;
    }
    let resp = http
        .get("https://api.github.com/search/repositories")
        .query(&[
            ("q", name),
            ("sort", "stars"),
            ("order", "desc"),
            ("per_page", "5"),
        ])
        .header("User-Agent", "arc-daemon/1.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        debug!(
            "GitHub repo search for '{}' returned {}",
            name,
            resp.status()
        );
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    let items = json.get("items")?.as_array()?;

    for item in items {
        let repo_name = item.get("name")?.as_str()?;
        let owner = item.get("owner")?.get("login")?.as_str()?;
        // normalise both names (strip dashes/underscores) before comparing
        let rn = repo_name.to_lowercase().replace(['-', '_'], "");
        let nm = name.to_lowercase().replace(['-', '_'], "");
        if !rn.contains(&nm) && !nm.contains(&rn) {
            continue;
        }
        // verify the latest release actually has .AppImage assets
        let url = format!(
            "https://api.github.com/repos/{}/{}/releases/latest",
            owner, repo_name
        );
        let rr = http
            .get(&url)
            .header("User-Agent", "arc-daemon/1.0")
            .send()
            .await
            .ok()?;
        if !rr.status().is_success() {
            continue;
        }
        let rel: serde_json::Value = rr.json().await.ok()?;
        let has_appimage = rel.get("assets")?.as_array()?.iter().any(|a| {
            a.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.to_lowercase().ends_with(".appimage"))
                .unwrap_or(false)
        });
        if has_appimage {
            debug!(
                "GitHub search matched {}/{} for stem name '{}'",
                owner, repo_name, name
            );
            return Some((owner.to_string(), repo_name.to_string()));
        }
    }
    None
}

const PRESERVED_INFO_KEYS: &[&str] = &["GITHUB_REPO=", "UPDATE_TAG="];

async fn preserved_info_lines(path: &Path) -> String {
    let Ok(content) = fs::read_to_string(path).await else {
        return String::new();
    };
    content
        .lines()
        .filter(|l| PRESERVED_INFO_KEYS.iter().any(|k| l.starts_with(k)))
        .map(|l| format!("{l}\n"))
        .collect()
}

fn info_value(content: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    content
        .lines()
        .find_map(|l| l.strip_prefix(prefix.as_str()).map(|v| v.to_string()))
        .filter(|v| !v.is_empty())
}

async fn read_info_value(path: &Path, key: &str) -> Option<String> {
    info_value(&fs::read_to_string(path).await.ok()?, key)
}

async fn set_info_value(path: &Path, key: &str, value: &str) {
    let prefix = format!("{key}=");
    let mut lines: Vec<String> = fs::read_to_string(path)
        .await
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with(prefix.as_str()))
        .map(|l| l.to_string())
        .collect();
    lines.push(format!("{prefix}{value}"));
    let _ = fs::write(path, lines.join("\n") + "\n").await;
}

fn has_release_update(
    stored_tag: Option<&str>,
    stem_version: &str,
    pkg_version: &str,
    remote_tag: &str,
) -> bool {
    if let Some(tag) = stored_tag {
        return versions_differ(tag, remote_tag);
    }

    if !pkg_version.is_empty() && !versions_differ(pkg_version, remote_tag) {
        return false;
    }
    let local = if stem_version.is_empty() { pkg_version } else { stem_version };
    !local.is_empty() && versions_differ(local, remote_tag)
}

/// Returns `(owner, repo)` for an AppImage stem, reading a cached `GITHUB_REPO=`
/// line from its `.info` file or falling back to a GitHub API search.
async fn get_github_repo_for_stem(
    http: &Client,
    stem: &str,
    info_path: &Path,
) -> Option<(String, String)> {
    // Try cached value first to avoid burning rate-limit quota
    if let Ok(content) = fs::read_to_string(info_path).await {
        if let Some(v) = content
            .lines()
            .find_map(|l| l.strip_prefix("GITHUB_REPO=").map(|v| v.to_string()))
            .filter(|s| !s.is_empty())
        {
            let mut p = v.splitn(2, '/');
            let owner = p.next()?.to_string();
            let repo = p.next()?.to_string();
            if !owner.is_empty() && !repo.is_empty() {
                return Some((owner, repo));
            }
        }
    }
    let (name, _) = parse_stem_name_version(stem)?;
    let (owner, repo) = search_github_appimage_repo(http, &name).await?;
    // Persist so future calls skip the search
    if let Ok(mut content) = fs::read_to_string(info_path).await {
        if !content.contains("GITHUB_REPO=") {
            content.push_str(&format!("GITHUB_REPO={}/{}\n", owner, repo));
            let _ = fs::write(info_path, content).await;
        }
    }
    Some((owner, repo))
}

/// For AppImages without embedded update info: search GitHub for the repo and
/// compare the latest release tag with the version embedded in the filename stem.
async fn guess_github_update_available(
    http: &Client,
    stem: &str,
    pkg_version: &str,
    info_path: &Path,
) -> bool {
    let (_, stem_version) = parse_stem_name_version(stem).unwrap_or_default();
    let stored_tag = read_info_value(info_path, "UPDATE_TAG").await;

    if stored_tag.is_none() && stem_version.is_empty() && pkg_version.is_empty() {
        return false;
    }
    let (owner, repo) = match get_github_repo_for_stem(http, stem, info_path).await {
        Some(v) => v,
        None => return false,
    };
    match github_latest_release(http, &owner, &repo, "*.appimage").await {
        Some((tag, _)) => {
            has_release_update(stored_tag.as_deref(), &stem_version, pkg_version, &tag)
        }
        None => false,
    }
}
