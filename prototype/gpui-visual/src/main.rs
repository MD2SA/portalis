//! Static GPUI visual prototype for the gp-tui desktop frontend.
//!
//! This binary is deliberately self-contained: no config loading, no backend,
//! no VPN calls. It exists to validate the visual language and GPUI layout
//! patterns before the production `gp-gui` crate is written.

mod assets;
mod home;
mod settings;
mod theme;
mod ui;

use gpui::prelude::*;
use gpui::{
    App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, px, size,
};
use gpui_platform::application;

use crate::home::HomeView;
use crate::settings::SettingsView;

const HOME_WIDTH: f32 = 360.0;
const HOME_HEIGHT: f32 = 500.0;
const SETTINGS_WIDTH: f32 = 1150.0;
const SETTINGS_HEIGHT: f32 = 860.0;
const APP_ID: &str = "dev.gpui.gp-tui.visual-prototype";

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

pub(crate) fn open_home(cx: &mut App, connected: bool) {
    let options = window_options(cx, HOME_WIDTH, HOME_HEIGHT, "gp-tui", false);
    cx.open_window(options, move |_, cx| cx.new(|_| HomeView::new(connected)))
        .detach_and_log_err(cx);
}

pub(crate) fn open_settings(cx: &mut App) {
    let options = window_options(cx, SETTINGS_WIDTH, SETTINGS_HEIGHT, "gp-tui Settings", true);
    cx.open_window(options, |_, cx| cx.new(|_| SettingsView::new()))
        .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let settings_only = args.iter().any(|arg| arg == "--settings");
    let connected = args.iter().any(|arg| arg == "--connected");

    application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            assets::load_fonts(cx);

            if settings_only {
                open_settings(cx);
            } else {
                open_home(cx, connected);
            }

            cx.activate(true);
        });
}
