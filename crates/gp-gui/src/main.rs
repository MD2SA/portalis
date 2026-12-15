//! GPUI desktop shell for gp-tui.
//!
//! This binary loads the real `gp-tui` config and drives the same backend as the
//! TUI. Home owns connect, disconnect, cancel sign-in and the sudo prompt, shows
//! connection details with the shared buffered log, and guards quitting while a
//! tunnel is active. Settings edits the active profile; Servers lists and
//! activates saved profiles; Logs renders the same buffer interleaved with a
//! live tail of the backend's own log files.

mod assets;
mod config;
mod desktop;
mod home;
mod logs;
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
use crate::logs::{LogStore, LogsView};
use crate::servers::ServersView;
use crate::settings::SettingsView;

const HOME_WIDTH: f32 = 360.0;
const HOME_HEIGHT: f32 = 500.0;
const SETTINGS_WIDTH: f32 = 1150.0;
const SETTINGS_HEIGHT: f32 = 860.0;
const LOGS_WIDTH: f32 = 900.0;
const LOGS_HEIGHT: f32 = 600.0;
const LOGS_MIN_WIDTH: f32 = 680.0;
const LOGS_MIN_HEIGHT: f32 = 420.0;
/// Minimum Settings size that still fits a 1366x768 display. The layout is
/// already responsive down to this width.
const SETTINGS_MIN_WIDTH: f32 = 1000.0;
const SETTINGS_MIN_HEIGHT: f32 = 700.0;
const SERVERS_WIDTH: f32 = 520.0;
const SERVERS_HEIGHT: f32 = 620.0;
const APP_ID: &str = "gp-tui";

fn window_options(
    cx: &App,
    width: f32,
    height: f32,
    min_width: f32,
    min_height: f32,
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
        window_min_size: Some(size(px(min_width), px(min_height))),
        is_resizable: resizable,
        is_minimizable: true,
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(APP_ID.to_string()),
        ..Default::default()
    }
}

pub(crate) fn open_home(cx: &mut App, home: Entity<HomeView>) {
    let options = window_options(
        cx,
        HOME_WIDTH,
        HOME_HEIGHT,
        HOME_WIDTH,
        HOME_HEIGHT,
        "gp-tui",
        false,
    );
    let task = cx.open_window(options, move |window, cx| {
        let close_view = home.downgrade();
        // Register once here instead of during render: gpui_platform_linux holds
        // its callback RefCell across frame rendering, so registering a platform
        // callback inside render panics with "RefCell already borrowed".
        window.on_window_should_close(cx, move |_window, cx| {
            close_view
                .update(cx, |this, cx| this.allow_close(cx))
                .unwrap_or(true)
        });
        home
    });
    cx.spawn(async move |cx| {
        let handle = match task.await {
            Ok(handle) => Some(handle),
            Err(error) => {
                eprintln!("gp-gui: could not open window: {error:#}");
                None
            }
        };
        cx.update(|cx| desktop::home_window_opened(cx, handle));
    })
    .detach();
}

pub(crate) fn open_settings(cx: &mut App, store: Entity<ConfigStore>) {
    let options = window_options(
        cx,
        SETTINGS_WIDTH,
        SETTINGS_HEIGHT,
        SETTINGS_MIN_WIDTH,
        SETTINGS_MIN_HEIGHT,
        "gp-tui Settings",
        true,
    );
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| SettingsView::new(store, cx));
        let close_view = view.downgrade();
        // The titlebar close button follows the same dirty-state guard as Back.
        window.on_window_should_close(cx, move |_window, cx| {
            close_view
                .update(cx, |this, cx| this.allow_close(cx))
                .unwrap_or(true)
        });
        view
    })
    .detach_and_log_err(cx);
}

/// Open the saved-server list. It keeps a handle to Home only so the footer can
/// tell whether a live tunnel would ignore the new active profile until the
/// next connection.
pub(crate) fn open_servers(cx: &mut App, store: Entity<ConfigStore>, home: Entity<HomeView>) {
    let options = window_options(
        cx,
        SERVERS_WIDTH,
        SERVERS_HEIGHT,
        SERVERS_WIDTH,
        SERVERS_HEIGHT,
        "gp-tui Servers",
        false,
    );
    cx.open_window(options, move |_, cx| {
        cx.new(|cx| ServersView::new(store, home, cx))
    })
    .detach_and_log_err(cx);
}

/// Open the standalone log viewer. It shares Home's log entity, so every engine
/// event is visible without a second buffer. The transparent window background
/// lets the rounded content corners define the window edge.
pub(crate) fn open_logs(cx: &mut App, logs: Entity<LogStore>) {
    let mut options = window_options(
        cx,
        LOGS_WIDTH,
        LOGS_HEIGHT,
        LOGS_MIN_WIDTH,
        LOGS_MIN_HEIGHT,
        "Logs",
        true,
    );
    options.window_background = WindowBackgroundAppearance::Transparent;
    cx.open_window(options, move |_, cx| cx.new(|cx| LogsView::new(logs, cx)))
        .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let settings_only = args.iter().any(|arg| arg == "--settings");

    application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            assets::load_fonts(cx);
            // Match the GPUI example: closing the last window quits the app
            // instead of leaving a windowless process behind. Home registers
            // its own close guard so an active tunnel is never dropped silently.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() && !desktop::keep_in_tray(cx) {
                    cx.quit();
                }
            })
            .detach();

            let store = cx.new(|_| ConfigStore::load());
            // One bounded in-memory log history shared by Home Details and the
            // Logs window.
            let logs = cx.new(|_| LogStore::new());
            // Follow the backend log files from launch so a failed attempt is
            // still in the history when Logs is opened later.
            logs.update(cx, |logs, cx| logs.start_tailing(cx));
            desktop::init(cx, store, logs, settings_only);
            cx.activate(true);
        });
}
