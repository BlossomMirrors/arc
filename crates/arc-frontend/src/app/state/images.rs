use crate::app::{Message, Task};
use cosmic::widget::{image, svg};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

const MAX_WIDTH: u32 = 1920;
const PARALLEL: usize = 8;
const BUDGET: usize = 160 * 1024 * 1024;
const BLUR_WIDTH: u32 = 400;
const BLUR_SIGMA: f32 = 8.0;

#[derive(Debug, Clone)]
pub enum Loaded {
    Raster { handle: image::Handle, luma: f32 },
    Vector(svg::Handle),
    Failed,
}

#[derive(Debug, Clone)]
enum Entry {
    Loading,
    Ready(Loaded),
}

#[derive(Default)]
pub struct Images {
    entries: HashMap<String, Entry>,
    order: VecDeque<(String, usize)>,
    bytes: usize,
    wants_blur: HashSet<String>,
    blurred: HashMap<String, image::Handle>,
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_default()
    })
}

fn permits() -> &'static Arc<Semaphore> {
    static PERMITS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    PERMITS.get_or_init(|| Arc::new(Semaphore::new(PARALLEL)))
}

fn is_svg(url: &str, bytes: &[u8]) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.ends_with(".svg")
        || path.ends_with(".svgz")
        || bytes.starts_with(b"<svg")
        || bytes.starts_with(b"<?xml")
}

async fn fetch(url: &str) -> Option<Vec<u8>> {
    if let Some(path) = url.strip_prefix("file://") {
        let path = url::Url::parse(url)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .unwrap_or_else(|| path.into());
        return tokio::fs::read(path).await.ok();
    }
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let Ok(response) = client().get(url).send().await else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        if let Ok(bytes) = response.bytes().await {
            return Some(bytes.to_vec());
        }
    }
    None
}

fn decode(bytes: Vec<u8>) -> Option<(u32, u32, Vec<u8>, f32)> {
    let mut img = ::image::load_from_memory(&bytes).ok()?;
    if img.width() > MAX_WIDTH {
        img = img.resize(MAX_WIDTH, u32::MAX, ::image::imageops::FilterType::Triangle);
    }
    let thumb = img.thumbnail(8, 8).to_rgba8();
    let (sum, count) = thumb.pixels().fold((0.0f32, 0u32), |(sum, count), p| {
        let [r, g, b, _] = p.0;
        (sum + 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32, count + 1)
    });
    let luma = if count > 0 { sum / count as f32 } else { 0.0 };
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw(), luma))
}

fn blur(handle: image::Handle) -> Option<image::Handle> {
    let image::Handle::Rgba { width, height, pixels, .. } = handle else {
        return None;
    };
    let source = ::image::RgbaImage::from_raw(width, height, pixels.to_vec())?;
    let small_height = (BLUR_WIDTH as f32 * height as f32 / width.max(1) as f32).round().max(1.0) as u32;
    let small = ::image::imageops::resize(&source, BLUR_WIDTH, small_height, ::image::imageops::FilterType::Triangle);
    let blurred = ::image::imageops::fast_blur(&small, BLUR_SIGMA);
    Some(image::Handle::from_rgba(blurred.width(), blurred.height(), blurred.into_raw()))
}

fn blur_task(url: String, handle: image::Handle) -> Task {
    cosmic::task::future(async move {
        match tokio::task::spawn_blocking(move || blur(handle)).await.ok().flatten() {
            Some(blurred) => Message::ImageBlurred(url, blurred),
            None => Message::None,
        }
    })
}

async fn load(url: String) -> Loaded {
    let _permit = permits().clone().acquire_owned().await;
    let Some(bytes) = fetch(&url).await else {
        return Loaded::Failed;
    };
    if is_svg(&url, &bytes) {
        return Loaded::Vector(svg::Handle::from_memory(bytes));
    }
    match tokio::task::spawn_blocking(move || decode(bytes)).await.ok().flatten() {
        Some((width, height, pixels, luma)) => Loaded::Raster {
            handle: image::Handle::from_rgba(width, height, pixels),
            luma,
        },
        None => Loaded::Failed,
    }
}

impl Images {
    pub fn request<I, S>(&mut self, urls: I) -> Task
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut tasks = Vec::new();
        for url in urls {
            let url = url.as_ref();
            if url.is_empty() || self.entries.contains_key(url) {
                continue;
            }
            let wanted = url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("file://");
            if !wanted {
                continue;
            }
            self.entries.insert(url.to_string(), Entry::Loading);
            let url = url.to_string();
            tasks.push(cosmic::task::future(async move {
                let loaded = load(url.clone()).await;
                Message::ImageLoaded(url, loaded)
            }));
        }
        Task::batch(tasks)
    }

    pub fn request_blurred(&mut self, urls: Vec<String>) -> Task {
        let mut tasks = Vec::new();
        for url in urls {
            if url.is_empty() || !self.wants_blur.insert(url.clone()) {
                continue;
            }
            match self.get(&url) {
                Some(Loaded::Raster { handle, .. }) => tasks.push(blur_task(url, handle.clone())),
                Some(_) => {}
                None => tasks.push(self.request([url])),
            }
        }
        Task::batch(tasks)
    }

    pub fn blurred(&self, url: &str) -> Option<&image::Handle> {
        self.blurred.get(url)
    }

    pub fn store_blurred(&mut self, url: String, handle: image::Handle) {
        if self.entries.contains_key(&url) {
            self.blurred.insert(url, handle);
        }
    }

    pub fn loaded(&mut self, url: String, loaded: Loaded) -> Task {
        if !self.entries.contains_key(&url) {
            return Task::none();
        }
        let blur = match &loaded {
            Loaded::Raster { handle, .. } if self.wants_blur.contains(&url) => blur_task(url.clone(), handle.clone()),
            _ => Task::none(),
        };
        let size = match &loaded {
            Loaded::Raster { handle: image::Handle::Rgba { pixels, .. }, .. } => pixels.len(),
            _ => 0,
        };
        self.bytes += size;
        self.order.push_back((url.clone(), size));
        self.entries.insert(url, Entry::Ready(loaded));
        while self.bytes > BUDGET {
            let Some((old, size)) = self.order.pop_front() else {
                break;
            };
            self.bytes -= size;
            self.blurred.remove(&old);
            self.wants_blur.remove(&old);
            self.entries.remove(&old);
        }
        blur
    }

    pub fn get(&self, url: &str) -> Option<&Loaded> {
        match self.entries.get(url)? {
            Entry::Ready(loaded) => Some(loaded),
            Entry::Loading => None,
        }
    }

    pub fn luma(&self, url: &str) -> Option<f32> {
        match self.get(url)? {
            Loaded::Raster { luma, .. } => Some(*luma),
            _ => None,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.blurred.clear();
        self.wants_blur.clear();
        self.order.clear();
        self.bytes = 0;
    }
}
