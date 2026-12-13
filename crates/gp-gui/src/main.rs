//! GPUI desktop shell for gp-tui.
//!
//! This binary loads the real `gp-tui` config, drives the same backend as the
//! TUI from Home, edits the active profile in Settings and lists/activates saved
//! profiles in Servers.

mod assets;
mod config;
mod home;
mod servers;
mod settings;
mod theme;
mod ui;
mod worker;

use gpui::prelude::*;
use gpui::{
    px, size, App, Bounds, Entity, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

use crate::config::ConfigStore;
use crate::home::HomeView;
use crate::servers::ServersView;
use crate::settings::SettingsView;

const HOME_WIDTH: f32 = 360.0;
const HOME_HEIGHT: f32 = 500.0;
const SETTINGS_WIDTH: f32 = 1150.0;
const SETTINGS_HEIGHT: f32 = 860.0;
const SERVERS_WIDTH: f32 = 520.0;
const SERVERS_HEIGHT: f32 = 620.0;
const APP_ID: &str = "gp-tui";

fn window_options(
    cx: &App,
    width: f32,
    height: f32,
    title: &'static str,
    resizable: bool,
) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(width), px(height))),
        is_resizable: resizable,
        is_minimizable: true,
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(APP_ID.to_string()),
        ..Default::default()
    }
}

fn open_home(cx: &mut App, store: Entity<ConfigStore>) {
    let options = window_options(cx, HOME_WIDTH, HOME_HEIGHT, "gp-tui", false);
    cx.open_window(options, move |_, cx| cx.new(|cx| HomeView::new(store, cx)))
        .detach_and_log_err(cx);
}

pub(crate) fn open_settings(cx: &mut App, store: Entity<ConfigStore>) {
    let options = window_options(cx, SETTINGS_WIDTH, SETTINGS_HEIGHT, "gp-tui Settings", true);
    cx.open_window(options, move |_, cx| {
        cx.new(|cx| SettingsView::new(store, cx))
    })
    .detach_and_log_err(cx);
}

/// Open the saved-server list. It keeps a handle to Home only so the footer can
/// tell whether a live tunnel would ignore the new active profile until the
/// next connection.
pub(crate) fn open_servers(cx: &mut App, store: Entity<ConfigStore>, home: Entity<HomeView>) {
    let options = window_options(cx, SERVERS_WIDTH, SERVERS_HEIGHT, "gp-tui Servers", false);
    cx.open_window(options, move |_, cx| {
        cx.new(|cx| ServersView::new(store, home, cx))
    })
    .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let settings_only = args.iter().any(|arg| arg == "--settings");

    application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            assets::load_fonts(cx);
            let store = cx.new(|_| ConfigStore::load());

            if settings_only {
                open_settings(cx, store);
            } else {
                open_home(cx, store);
            }

            cx.activate(true);
        });
}
