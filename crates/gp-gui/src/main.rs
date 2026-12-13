//! GPUI desktop shell for gp-tui.
//!
//! This binary promotes the static visual prototype into the production shell.
//! It loads the real `gp-tui` config and displays it read-only; connection
//! actions and live status stay in the TUI until the next wave.

mod assets;
mod config;
mod home;
mod settings;
mod theme;
mod ui;

use gpui::prelude::*;
use gpui::{
    px, size, App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_platform::application;

use crate::config::ConfigView;
use crate::home::HomeView;
use crate::settings::SettingsView;

const HOME_WIDTH: f32 = 360.0;
const HOME_HEIGHT: f32 = 500.0;
const SETTINGS_WIDTH: f32 = 1150.0;
const SETTINGS_HEIGHT: f32 = 860.0;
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

fn open_home(cx: &mut App, config: ConfigView, preview_connected: bool) {
    let options = window_options(cx, HOME_WIDTH, HOME_HEIGHT, "gp-tui", false);
    cx.open_window(options, move |_, cx| {
        cx.new(|_| HomeView::new(config, preview_connected))
    })
    .detach_and_log_err(cx);
}

pub(crate) fn open_settings(cx: &mut App, config: ConfigView) {
    let options = window_options(cx, SETTINGS_WIDTH, SETTINGS_HEIGHT, "gp-tui Settings", true);
    cx.open_window(options, move |_, cx| cx.new(|_| SettingsView::new(config)))
        .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let settings_only = args.iter().any(|arg| arg == "--settings");
    // Debug-only design review path. It never reports a real VPN session.
    let preview_connected = args.iter().any(|arg| arg == "--preview-connected");
    let config = ConfigView::load();

    application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            assets::load_fonts(cx);

            if settings_only {
                open_settings(cx, config);
            } else {
                open_home(cx, config, preview_connected);
            }

            cx.activate(true);
        });
}
