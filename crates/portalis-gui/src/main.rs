mod components;
mod config_store;
mod desktop;
mod windows;
mod worker;

use gpui::prelude::*;
use gpui::{
    px, size, App, Bounds, Entity, Global, QuitMode, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowHandle, WindowOptions,
};
use gpui_platform::application;

use crate::config_store::ConfigStore;
use crate::windows::home::layout::{HOME_HEIGHT, HOME_MIN_HEIGHT, HOME_MIN_WIDTH, HOME_WIDTH};
use crate::windows::home::HomeView;
use crate::windows::logs::{LogStore, LogsView};
use crate::windows::settings::{SettingsSection, SettingsView};

const SETTINGS_WIDTH: f32 = 1150.0;
const SETTINGS_HEIGHT: f32 = 860.0;
const LOGS_WIDTH: f32 = 900.0;
const LOGS_HEIGHT: f32 = 600.0;
const LOGS_MIN_WIDTH: f32 = 680.0;
const LOGS_MIN_HEIGHT: f32 = 420.0;
const SETTINGS_MIN_WIDTH: f32 = 820.0;
const SETTINGS_MIN_HEIGHT: f32 = 560.0;
const APP_ID: &str = "portalis";

/// Shared Home entity so Settings can observe tunnel state.
#[derive(Clone)]
pub(crate) struct HomeHandle(pub(crate) Entity<HomeView>);

impl Global for HomeHandle {}

#[derive(Default)]
struct SettingsWindow {
    handle: Option<WindowHandle<SettingsView>>,
    opening: bool,
}

impl Global for SettingsWindow {}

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
    cx.set_global(HomeHandle(home.clone()));
    let options = window_options(
        cx,
        HOME_WIDTH,
        HOME_HEIGHT,
        HOME_MIN_WIDTH,
        HOME_MIN_HEIGHT,
        "portalis",
        true,
    );
    let task = cx.open_window(options, move |window, cx| {
        let close_view = home.downgrade();
        // Register once here instead of during render: gpui_platform_linux holds
        // its callback RefCell across frame rendering, so registering a platform
        // callback inside render panics with "RefCell already borrowed".
        window.on_window_should_close(cx, move |window, cx| {
            close_view
                .update(cx, |this, cx| this.allow_close(window, cx))
                .unwrap_or(true)
        });
        home.update(cx, |this, cx| window.focus(&this.root_focus(), cx));
        home
    });
    cx.spawn(async move |cx| {
        let handle = match task.await {
            Ok(handle) => Some(handle),
            Err(error) => {
                eprintln!("portalis: could not open window: {error:#}");
                None
            }
        };
        cx.update(|cx| desktop::home_window_opened(cx, handle));
    })
    .detach();
}

pub(crate) fn open_settings(cx: &mut App, store: Entity<ConfigStore>) {
    open_settings_at(cx, store, SettingsSection::General);
}

pub(crate) fn open_settings_at(cx: &mut App, store: Entity<ConfigStore>, section: SettingsSection) {
    open_settings_window(cx, store, section, false);
}

pub(crate) fn open_settings_servers_add(cx: &mut App, store: Entity<ConfigStore>) {
    open_settings_window(cx, store, SettingsSection::Servers, true);
}

fn open_settings_window(
    cx: &mut App,
    store: Entity<ConfigStore>,
    section: SettingsSection,
    add_server: bool,
) {
    if let Some(handle) = cx
        .try_global::<SettingsWindow>()
        .and_then(|window| window.handle)
    {
        if handle
            .update(cx, |view, window, cx| {
                view.show_section(section, cx);
                if add_server {
                    view.open_add_server(window, cx);
                }
                window.activate_window();
            })
            .is_ok()
        {
            cx.activate(true);
            return;
        }
    }
    if cx
        .try_global::<SettingsWindow>()
        .is_some_and(|window| window.opening)
    {
        return;
    }
    cx.set_global(SettingsWindow {
        handle: None,
        opening: true,
    });

    let options = window_options(
        cx,
        SETTINGS_WIDTH,
        SETTINGS_HEIGHT,
        SETTINGS_MIN_WIDTH,
        SETTINGS_MIN_HEIGHT,
        "portalis Settings",
        true,
    );
    let task = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| SettingsView::new(store, section, cx));
        view.update(cx, |view, cx| window.focus(&view.root_focus(), cx));
        if add_server {
            view.update(cx, |view, cx| view.open_add_server(window, cx));
        }
        let close_view = view.downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            close_view
                .update(cx, |this, cx| this.allow_close(cx))
                .unwrap_or(true)
        });
        view
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(handle) => {
                cx.set_global(SettingsWindow {
                    handle: Some(handle),
                    opening: false,
                });
            }
            Err(error) => {
                eprintln!("portalis: could not open settings window: {error:#}");
                cx.set_global(SettingsWindow {
                    handle: None,
                    opening: false,
                });
            }
        });
    })
    .detach();
}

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
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| LogsView::new(logs, cx));
        view.update(cx, |view, cx| window.focus(&view.root_focus(), cx));
        view
    })
    .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let settings_only = args.iter().any(|arg| arg == "--settings");

    application()
        .with_assets(components::assets::Assets)
        // GPUI 0.3 quits on Linux when the last window closes. Quitting is decided below
        // instead, so closing the window can leave the app running in the tray.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            components::assets::load_fonts(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() && !desktop::keep_in_tray(cx) {
                    if desktop::block_quit_for_update(cx) {
                        desktop::show_home(cx);
                        return;
                    }
                    cx.quit();
                }
            })
            .detach();

            let store = cx.new(|_| ConfigStore::load());
            let logs = cx.new(|_| LogStore::new());
            // Follow the backend log files from launch so a failed attempt is
            // still in the history when Logs is opened later.
            logs.update(cx, |logs, cx| logs.start_tailing(cx));
            desktop::init(cx, store, logs, settings_only);
            cx.activate(true);
        });
}
