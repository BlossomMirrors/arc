use crate::app::transactions::Msg as TxMsg;
use crate::app::detail::Hover;
use crate::app::{App, AppRef, Message, Seed, Task};
use crate::runtime;
use crate::services::forge;
use crate::services::home::ListData;
use crate::ui;
use crate::{tr, trn};
use cosmic::iced::{Alignment, Length};
use cosmic::widget;
use cosmic::Element;
use std::collections::HashSet;

pub struct Curated {
    pub data: ListData,
    pub loading: bool,
    pub selection: HashSet<String>,
}

impl Curated {
    pub fn set_installed(&mut self, pkg_id: &str, installed: bool) {
        for card in self.data.cards.iter_mut().filter(|c| c.id == pkg_id) {
            card.installed = installed;
        }
        if installed {
            self.selection.remove(pkg_id);
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Shown(String, ListData),
    Done(String),
    Toggle(String, String),
    SelectAll(String),
    SelectNone(String),
    InstallSelected(String),
}

fn wrap(m: Msg) -> Message {
    Message::Curated(m)
}

fn list_key(slug: &str) -> String {
    format!("{}:{slug}", forge::user_lang())
}

async fn resolved(mut data: ListData) -> ListData {
    let proxy = runtime::proxy().await;
    crate::services::images::resolve_cards(proxy.as_ref(), &mut data.cards).await;
    data
}

fn load(slug: String) -> Task {
    cosmic::task::stream(cosmic::iced::stream::channel(
        4,
        async move |mut out| {
            use cosmic::iced::futures::SinkExt;
            let key = list_key(&slug);
            let stored_key = key.clone();
            let stored =
                tokio::task::spawn_blocking(move || crate::cache::list_pages().get(&stored_key))
                    .await
                    .ok()
                    .flatten();
            if let Some(data) = &stored {
                let _ = out
                    .send(wrap(Msg::Shown(slug.clone(), resolved(data.clone()).await)))
                    .await;
            }
            let stored_json = stored
                .as_ref()
                .map(|d| serde_json::to_string(d).unwrap_or_default());
            match crate::services::home::load_list(&slug).await {
                Some(data) => {
                    let fresh_json = serde_json::to_string(&data).unwrap_or_default();
                    if stored_json.as_deref() != Some(fresh_json.as_str()) {
                        let _ = out
                            .send(wrap(Msg::Shown(slug.clone(), resolved(data.clone()).await)))
                            .await;
                        let _ = tokio::task::spawn_blocking(move || {
                            crate::cache::list_pages().insert(key, data)
                        })
                        .await;
                    }
                }
                None if stored_json.is_none() => {
                    let _ = out
                        .send(wrap(Msg::Shown(slug.clone(), ListData::default())))
                        .await;
                }
                None => {}
            }
            let _ = out.send(wrap(Msg::Done(slug))).await;
        },
    ))
}

pub fn label(slug: &str) -> String {
    match slug {
        "office" => tr!("Office"),
        "creative" => tr!("Creative"),
        "chat" => tr!("Chat"),
        "gaming" => tr!("Gaming"),
        "browser" => tr!("Browser"),
        "music" => tr!("Music"),
        "code" => tr!("Code"),
        other => other.to_string(),
    }
}

impl App {
    pub(crate) fn load_curated(&mut self, slug: &str) -> Task {
        if let Some(list) = self.curated.get(slug) {
            if !list.loading && !list.data.cards.is_empty() {
                return self.images.request(
                    list.data
                        .cards
                        .iter()
                        .map(|c| c.icon_url.clone())
                        .collect::<Vec<_>>(),
                );
            }
        }
        self.curated.insert(
            slug.to_string(),
            Curated {
                data: ListData::default(),
                loading: true,
                selection: HashSet::new(),
            },
        );
        load(slug.to_string())
    }

    pub(crate) fn update_curated(&mut self, m: Msg) -> Task {
        match m {
            Msg::Shown(slug, data) => {
                let Some(list) = self.curated.get_mut(&slug) else {
                    return Task::none();
                };
                let urls: Vec<String> = data.cards.iter().map(|c| c.icon_url.clone()).collect();
                let selectable: HashSet<&str> = data
                    .cards
                    .iter()
                    .filter(|c| !c.installed)
                    .map(|c| c.id.as_str())
                    .collect();
                list.selection.retain(|id| selectable.contains(id.as_str()));
                list.data = data;
                list.loading = false;
                self.images.request(urls)
            }
            Msg::Done(slug) => {
                if let Some(list) = self.curated.get_mut(&slug) {
                    list.loading = false;
                }
                Task::none()
            }
            Msg::Toggle(slug, id) => {
                if let Some(list) = self.curated.get_mut(&slug) {
                    if !list.selection.remove(&id) {
                        list.selection.insert(id);
                    }
                }
                Task::none()
            }
            Msg::SelectAll(slug) => {
                if let Some(list) = self.curated.get_mut(&slug) {
                    list.selection = list
                        .data
                        .cards
                        .iter()
                        .filter(|c| !c.installed)
                        .map(|c| c.id.clone())
                        .collect();
                }
                Task::none()
            }
            Msg::SelectNone(slug) => {
                if let Some(list) = self.curated.get_mut(&slug) {
                    list.selection.clear();
                }
                Task::none()
            }
            Msg::InstallSelected(slug) => {
                let Some(list) = self.curated.get_mut(&slug) else {
                    return Task::none();
                };
                let apps: Vec<AppRef> = list
                    .data
                    .cards
                    .iter()
                    .filter(|c| list.selection.contains(&c.id))
                    .map(|c| AppRef {
                        id: c.id.clone(),
                        name: c.name.clone(),
                        icon: c.icon_url.clone(),
                    })
                    .collect();
                list.selection.clear();
                Task::batch(
                    apps.into_iter()
                        .map(|app| self.update_tx(TxMsg::RequestInstall(app)))
                        .collect::<Vec<_>>(),
                )
            }
        }
    }

    pub(crate) fn view_curated(&self, slug: &str) -> Element<'_, Message> {
        let spacing = cosmic::theme::spacing();
        let Some(list) = self.curated.get(slug) else {
            return ui::conveyor_loader(self.anim_phase());
        };
        let def = forge::list_def(slug);
        let selectable = list.data.cards.iter().filter(|c| !c.installed).count();
        let all_selected = selectable > 0 && list.selection.len() == selectable;
        let toggle_all = if all_selected {
            widget::button::text(tr!("Select none"))
                .on_press(wrap(Msg::SelectNone(slug.to_string())))
        } else {
            widget::button::text(tr!("Select all")).on_press(wrap(Msg::SelectAll(slug.to_string())))
        };
        let mut install = widget::button::suggested(trn!(
            "Install %1 app",
            "Install %1 apps",
            list.selection.len()
        ))
        .leading_icon(widget::icon::from_name("install"));
        if !list.selection.is_empty() {
            install = install.on_press(wrap(Msg::InstallSelected(slug.to_string())));
        }
        let mut heading = widget::column::with_capacity(2)
            .spacing(spacing.space_xxs)
            .width(Length::Fill)
            .push(widget::text::title2(label(slug)));
        if !list.data.description.is_empty() {
            heading = heading.push(
                widget::text::body(&list.data.description)
                    .class(ui::muted_text())
                    .wrapping(ui::wrap_words()),
            );
        }
        let header = widget::row::with_capacity(4)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(ui::list_badge(
                def.map(|d| d.icon_name).unwrap_or(""),
                def.map(|d| d.color).unwrap_or(""),
            ))
            .push(heading)
            .push(toggle_all)
            .push(install);

        let inset = spacing.space_l - spacing.space_s;
        let mut column = widget::column::with_capacity(3)
            .spacing(spacing.space_m)
            .padding([spacing.space_m, inset, spacing.space_xl, inset])
            .max_width(ui::CONTENT_WIDTH + 2.0 * f32::from(spacing.space_s))
            .push(widget::container(header).padding([0, spacing.space_s]));
        if list.loading && list.data.cards.is_empty() {
            column = column.push(ui::conveyor_loader(self.anim_phase()));
        } else if list.data.cards.is_empty() {
            column = column.push(ui::placeholder(
                "view-list-symbolic",
                tr!("This list is empty"),
                None,
            ));
        } else {
            let cards: Vec<Element<'_, Message>> = list
                .data
                .cards
                .iter()
                .map(|card| {
                    let selected = list.selection.contains(&card.id);
                    self.prefetching(
                        ui::grid_card(
                            &self.images,
                            card,
                            self.tx.active_for(&card.id),
                            Some((
                                selected,
                                wrap(Msg::Toggle(slug.to_string(), card.id.clone())),
                            )),
                            false,
                            Message::OpenApp(Seed::card(card)),
                        ),
                        Hover::App(card.id.clone()),
                    )
                })
                .collect();
            column = column.push(ui::grid_columns(
                cards,
                self.columns(ui::GRID_CARD_MIN_WIDTH),
                spacing.space_s,
            ));
        }
        ui::page(column.into())
    }
}
