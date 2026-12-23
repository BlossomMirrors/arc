use crate::app::{App, Message, Task};
use crate::runtime;
use crate::services::blocks::{self, DescBlock};
use crate::ui;
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmic::Element;

pub struct Story {
    pub title: String,
    pub banner: String,
    pub blocks: Vec<DescBlock>,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Header { id: String, title: String, banner: String },
    Blocks { id: String, blocks: Vec<DescBlock> },
    Missing(String),
}

fn wrap(m: Msg) -> Message {
    Message::Story(m)
}

async fn display_blocks(
    proxy: Option<&libarc::ArcDaemonProxy<'static>>,
    mut blocks: Vec<DescBlock>,
) -> Vec<DescBlock> {
    let urls = blocks
        .iter_mut()
        .flat_map(|b| [&mut b.image_url, &mut b.app_icon_url])
        .collect();
    crate::services::images::resolve_urls(proxy, urls, libarc::ImageKind::Image, 0).await;
    blocks
}

fn load(id: String) -> Task {
    cosmic::task::stream(cosmic::iced::stream::channel(4, async move |mut out| {
        use cosmic::iced::futures::SinkExt;
        let lookup = id.clone();
        let story = tokio::task::spawn_blocking(move || crate::services::stories::get(&lookup))
            .await
            .ok()
            .flatten();
        let Some(story) = story else {
            let _ = out.send(wrap(Msg::Missing(id))).await;
            return;
        };
        let cached = story.blocks.clone().filter(|b| blocks::blocks_worth_caching(b));
        let proxy = runtime::proxy().await;
        let mut banner = story.banner_url.clone();
        crate::services::images::resolve_urls(proxy.as_ref(), vec![&mut banner], libarc::ImageKind::Image, 0)
            .await;
        let _ = out
            .send(wrap(Msg::Header { id: id.clone(), title: story.title.clone(), banner }))
            .await;
        if let Some(cached) = cached {
            let blocks = display_blocks(proxy.as_ref(), cached).await;
            let _ = out.send(wrap(Msg::Blocks { id, blocks })).await;
            return;
        }
        let mut blocks = blocks::html_to_blocks(&story.body_html);
        blocks::resolve_app_blocks(&mut blocks, proxy.as_ref()).await;
        let worth_caching = blocks::blocks_worth_caching(&blocks);
        blocks.retain(|b| !b.is_app || !b.app_name.is_empty());
        if worth_caching {
            let store_id = id.clone();
            let store = blocks.clone();
            let _ = tokio::task::spawn_blocking(move || crate::services::stories::store_blocks(&store_id, store)).await;
        }
        let blocks = display_blocks(proxy.as_ref(), blocks).await;
        let _ = out.send(wrap(Msg::Blocks { id, blocks })).await;
    }))
}

impl App {
    pub(crate) fn load_story(&mut self, id: &str) -> Task {
        if let Some(story) = self.stories.get(id) {
            if !story.loading {
                let urls: Vec<String> = std::iter::once(story.banner.clone())
                    .chain(story.blocks.iter().flat_map(|b| [b.image_url.clone(), b.app_icon_url.clone()]))
                    .collect();
                return self.images.request(urls);
            }
        }
        self.stories.insert(
            id.to_string(),
            Story { title: String::new(), banner: String::new(), blocks: Vec::new(), loading: true },
        );
        load(id.to_string())
    }

    pub(crate) fn update_story(&mut self, m: Msg) -> Task {
        match m {
            Msg::Header { id, title, banner } => {
                let Some(story) = self.stories.get_mut(&id) else {
                    return Task::none();
                };
                story.title = title;
                story.banner = banner.clone();
                self.images.request([banner])
            }
            Msg::Blocks { id, blocks } => {
                let Some(story) = self.stories.get_mut(&id) else {
                    return Task::none();
                };
                let urls: Vec<String> = blocks
                    .iter()
                    .flat_map(|b| [b.image_url.clone(), b.app_icon_url.clone()])
                    .collect();
                story.blocks = blocks;
                story.loading = false;
                self.images.request(urls)
            }
            Msg::Missing(id) => {
                if let Some(story) = self.stories.get_mut(&id) {
                    story.loading = false;
                }
                Task::none()
            }
        }
    }

    pub(crate) fn view_story(&self, id: &str) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let Some(story) = self.stories.get(id) else {
            return ui::conveyor_loader(self.anim_phase());
        };
        let mut column = widget::column::with_capacity(story.blocks.len() + 2)
            .spacing(spacing.space_s)
            .padding([spacing.space_s, spacing.space_l, spacing.space_xl, spacing.space_l])
            .max_width(ui::STORY_WIDTH);
        column = column.push(widget::text::title1(&story.title).wrapping(ui::wrap_words()));
        if story.loading {
            column = column.push(ui::text_skeleton());
        }
        for block in &story.blocks {
            column = column.push(self.desc_block(block));
        }
        let mut page = widget::column::with_capacity(2).width(Length::Fill).align_x(Alignment::Center);
        if !story.banner.is_empty() {
            page = page.push(ui::story_banner(&self.images, &story.banner));
        }
        ui::page(page.push(column).into())
    }
}
