mod app;
mod platform;
mod services;
mod ui;

use platform::{activation, cache, i18n, portal, runtime};

use std::env;

pub const STANDBY_ARG: &str = "--standby";

// glibc gives every thread its own heap arena that keeps freed memory so this has to happen before any thread starts
fn tune_allocator() {
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

fn main() -> cosmic::iced::Result {
    tune_allocator();
    let args: Vec<String> = env::args().collect();
    let standby = args.iter().any(|a| a == STANDBY_ARG);
    if !standby && activation::forward_to_running_instance(&args) {
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    i18n::init();
    runtime::init();
    services::home_cache::preload();

    let intent = services::deeplink::parse_args(&args);
    let settings = cosmic::app::Settings::default()
        .no_main_window(true)
        .exit_on_close(false)
        .default_icon_theme(libarc::icons::system_theme_name().unwrap_or_default());
    let result = cosmic::app::run::<app::App>(settings, app::Flags { standby, intent });
    libarc::launcher::clear_blocking();
    result
}
