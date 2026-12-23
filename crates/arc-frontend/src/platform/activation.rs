use cosmic::iced::futures::{SinkExt, Stream};
use std::collections::HashMap;
use tokio::sync::mpsc;
use zbus::zvariant::Value;

const BUS_NAME: &str = "org.blossomos.Arc";
const PATH: &str = "/org/blossomos/Arc";
const HANDLER_BUS_NAME: &str = "org.blossomos.Arc.Handler";
const HANDLER_PATH: &str = "/org/blossomos/Arc/Handler";
const INTERFACE: &str = "org.freedesktop.Application";
const PROGRAM: &str = "arc-frontend";

#[derive(Debug, Clone)]
pub struct Request {
    pub args: Vec<String>,
    pub token: Option<String>,
}

struct Application(mpsc::UnboundedSender<Request>);

fn token(platform_data: &HashMap<&str, Value<'_>>) -> Option<String> {
    match platform_data.get("activation-token") {
        Some(Value::Str(token)) => Some(token.to_string()),
        _ => None,
    }
}

impl Application {
    fn send(&self, args: Vec<String>, platform_data: &HashMap<&str, Value<'_>>) {
        let _ = self.0.send(Request { args, token: token(platform_data) });
    }
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    async fn activate(&self, platform_data: HashMap<&str, Value<'_>>) {
        self.send(vec![PROGRAM.to_string()], &platform_data);
    }

    async fn open(&self, uris: Vec<&str>, platform_data: HashMap<&str, Value<'_>>) {
        let args = std::iter::once(PROGRAM.to_string())
            .chain(uris.into_iter().map(str::to_string))
            .collect();
        self.send(args, &platform_data);
    }

    async fn activate_action(
        &self,
        _action_name: &str,
        _parameter: Vec<Value<'_>>,
        platform_data: HashMap<&str, Value<'_>>,
    ) {
        self.send(vec![PROGRAM.to_string()], &platform_data);
    }
}

async fn serve(tx: mpsc::UnboundedSender<Request>) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .serve_at(PATH, Application(tx.clone()))?
        .serve_at(HANDLER_PATH, Application(tx))?
        .name(BUS_NAME)?
        .name(HANDLER_BUS_NAME)?
        .build()
        .await
}

pub fn requests() -> impl Stream<Item = Request> {
    cosmic::iced::stream::channel(8, async move |mut output| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        match serve(tx).await {
            Ok(_connection) => {
                while let Some(request) = rx.recv().await {
                    let _ = output.send(request).await;
                }
            }
            Err(e) => tracing::warn!("could not own {BUS_NAME}, a second window may open: {e}"),
        }
        std::future::pending::<()>().await;
    })
}

fn to_uri(arg: &str) -> String {
    if url::Url::parse(arg).is_ok_and(|u| u.scheme().len() > 1) {
        return arg.to_string();
    }
    std::path::absolute(arg)
        .ok()
        .and_then(|p| url::Url::from_file_path(p).ok())
        .map(|u| u.to_string())
        .unwrap_or_else(|| arg.to_string())
}

pub fn forward_to_running_instance(args: &[String]) -> bool {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    // calling the name while nobody owns it would make dbus start another arc through the service file
    let running = zbus::blocking::fdo::DBusProxy::new(&connection)
        .ok()
        .and_then(|dbus| {
            dbus.name_has_owner(zbus::names::BusName::from_static_str(BUS_NAME).ok()?)
                .ok()
        })
        .unwrap_or(false);
    if !running {
        return false;
    }
    let mut platform_data: HashMap<&str, Value> = HashMap::new();
    if let Ok(token) = std::env::var("XDG_ACTIVATION_TOKEN") {
        platform_data.insert("activation-token", token.into());
    }
    if let Ok(id) = std::env::var("DESKTOP_STARTUP_ID") {
        platform_data.insert("desktop-startup-id", id.into());
    }
    let uris: Vec<String> = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .map(|a| to_uri(a))
        .collect();
    let result = if uris.is_empty() {
        connection.call_method(Some(BUS_NAME), PATH, Some(INTERFACE), "Activate", &(platform_data,))
    } else {
        connection.call_method(Some(BUS_NAME), PATH, Some(INTERFACE), "Open", &(uris, platform_data))
    };
    result.is_ok()
}
