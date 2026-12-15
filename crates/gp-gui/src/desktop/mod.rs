//! Desktop integration: tray icon, notifications, theme following and launch
//! behaviour.
//!
//! [`Desktop`] is a GPUI global that owns the long-lived Home entity, so Home
//! (and its engine worker) survives its window being closed to the tray. All
//! D-Bus work runs on background threads; this module only drains their
//! channels on a short UI timer.

pub mod autostart;
pub mod notify;
pub mod portal;
pub mod prefs;
pub mod settings_ui;
pub mod tray;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{App, AppContext, Entity, Global, WindowHandle};

use crate::config::ConfigStore;
use crate::home::HomeView;
use crate::logs::LogStore;
use crate::theme::{self, PortalScheme, ThemeMode};

use self::notify::{Notice, Notifier};
use self::prefs::DesktopPrefs;
use self::tray::{TrayCommand, TrayLink, TrayModel, TraySpawn};

/// How often tray commands and portal changes are moved onto the UI thread.
const PUMP_INTERVAL: Duration = Duration::from_millis(100);
/// Startup wait for the first portal answer, to avoid a dark-to-light flash.
const PORTAL_STARTUP_WAIT: Duration = Duration::from_millis(300);
/// Give up on "connect on launch" if the backend never reports a state.
const LAUNCH_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub struct Desktop {
    prefs: DesktopPrefs,
    portal: Option<PortalScheme>,
    portal_rx: Receiver<PortalScheme>,
    tray: Option<TrayLink>,
    tray_pending: Option<Receiver<TraySpawn>>,
    notifier: Notifier,
    home: Entity<HomeView>,
    home_window: Option<WindowHandle<HomeView>>,
    /// A window is being created; avoids duplicates while the open is pending.
    home_opening: bool,
    last_model: Option<TrayModel>,
    launch_connect: Option<std::time::Instant>,
}

impl Global for Desktop {}

/// Build Home, start the tray/portal/notification threads and open the first
/// window(s). `settings_only` mirrors the `--settings` flag.
pub fn init(cx: &mut App, store: Entity<ConfigStore>, logs: Entity<LogStore>, settings_only: bool) {
    let prefs = DesktopPrefs::load();

    let (portal_tx, portal_rx) = mpsc::channel();
    portal::spawn(portal_tx);
    let tray_rx = tray::spawn();

    let portal = if prefs.theme == ThemeMode::System {
        portal_rx.recv_timeout(PORTAL_STARTUP_WAIT).ok()
    } else {
        None
    };
    theme::set_scheme(theme::resolve(prefs.theme, portal));

    let (tray, tray_pending) = match tray_rx.recv_timeout(tray::STARTUP_WAIT) {
        Ok(Ok(link)) => (Some(link), None),
        Ok(Err(error)) => {
            eprintln!("gp-gui: tray unavailable, closing the window quits: {error}");
            (None, None)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => (None, Some(tray_rx)),
        Err(mpsc::RecvTimeoutError::Disconnected) => (None, None),
    };
    let start_hidden = !settings_only && prefs.start_hidden(tray.is_some());
    let launch_connect = prefs.connect_on_launch.then(std::time::Instant::now);

    let home = cx.new(|cx| HomeView::new(store.clone(), logs, cx));
    cx.set_global(Desktop {
        prefs,
        portal,
        portal_rx,
        tray,
        tray_pending,
        notifier: Notifier::spawn(),
        home,
        home_window: None,
        home_opening: false,
        last_model: None,
        launch_connect,
    });

    // Profile renames/additions change the tray's profile submenu.
    cx.observe(&store, |_, cx| publish_from_home(cx)).detach();
    publish_from_home(cx);

    if !start_hidden {
        show_home(cx);
    }
    if settings_only {
        crate::open_settings(cx, store);
    }

    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(PUMP_INTERVAL).await;
        cx.update(pump);
    })
    .detach();
}

fn pump(cx: &mut App) {
    // Theme changes from the portal.
    let mut portal_changed = false;
    {
        let desktop = cx.global_mut::<Desktop>();
        while let Ok(scheme) = desktop.portal_rx.try_recv() {
            portal_changed |= desktop.portal != Some(scheme);
            desktop.portal = Some(scheme);
        }
    }
    if portal_changed {
        apply_theme(cx);
    }

    // Late tray registration (slow session start).
    let mut tray_arrived = false;
    {
        let desktop = cx.global_mut::<Desktop>();
        if let Some(pending) = desktop.tray_pending.as_ref() {
            match pending.try_recv() {
                Ok(Ok(link)) => {
                    desktop.tray = Some(link);
                    desktop.tray_pending = None;
                    desktop.last_model = None;
                    tray_arrived = true;
                }
                Ok(Err(error)) => {
                    eprintln!("gp-gui: tray unavailable, closing the window quits: {error}");
                    desktop.tray_pending = None;
                }
                Err(TryRecvError::Disconnected) => desktop.tray_pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
    }
    if tray_arrived {
        publish_from_home(cx);
    }

    let commands: Vec<TrayCommand> = cx
        .global::<Desktop>()
        .tray
        .as_ref()
        .map(|tray| tray.commands.try_iter().collect())
        .unwrap_or_default();
    for command in commands {
        handle_tray_command(command, cx);
    }

    if let Some(started) = cx.global::<Desktop>().launch_connect {
        let home = home(cx);
        let done = home.update(cx, |home, cx| home.launch_connect(cx));
        if done || started.elapsed() >= LAUNCH_CONNECT_TIMEOUT {
            cx.global_mut::<Desktop>().launch_connect = None;
        }
    }
}

fn handle_tray_command(command: TrayCommand, cx: &mut App) {
    let home = home(cx);
    match command {
        TrayCommand::Primary => {
            if home.update(cx, |home, cx| home.tray_primary(cx)) {
                show_home(cx);
            }
        }
        TrayCommand::SelectProfile(name) => {
            if home.update(cx, |home, cx| home.tray_select_profile(name, cx)) {
                show_home(cx);
            }
        }
        TrayCommand::ShowWindow => show_home(cx),
        TrayCommand::Quit => {
            // Quit goes through Home's guard so an active tunnel is never
            // dropped silently; the window shows the confirmation if needed.
            show_home(cx);
            home.update(cx, |home, cx| home.tray_quit(cx));
        }
    }
}

fn home(cx: &App) -> Entity<HomeView> {
    cx.global::<Desktop>().home.clone()
}

/// Open Home, or raise it if it is already open.
pub fn show_home(cx: &mut App) {
    let (home, window) = {
        let desktop = cx.global::<Desktop>();
        if desktop.home_opening {
            return;
        }
        (desktop.home.clone(), desktop.home_window)
    };
    if let Some(window) = window {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
    }
    cx.global_mut::<Desktop>().home_opening = true;
    crate::open_home(cx, home);
    cx.activate(true);
}

/// Called once the asynchronous window open finished.
pub fn home_window_opened(cx: &mut App, handle: Option<WindowHandle<HomeView>>) {
    let desktop = cx.global_mut::<Desktop>();
    desktop.home_opening = false;
    desktop.home_window = handle;
}

/// Whether closing Home should hide it instead of quitting.
pub fn keep_in_tray(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.prefs.keep_in_tray(desktop.tray.is_some()))
}

pub fn tray_available(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.tray.is_some())
}

pub fn prefs(cx: &App) -> DesktopPrefs {
    cx.try_global::<Desktop>()
        .map(|desktop| desktop.prefs.clone())
        .unwrap_or_default()
}

/// Change and persist the desktop preferences, then apply the theme.
pub fn update_prefs(cx: &mut App, change: impl FnOnce(&mut DesktopPrefs)) -> Result<(), String> {
    let mut next = prefs(cx);
    change(&mut next);
    next.save()?;
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().prefs = next;
    }
    apply_theme(cx);
    Ok(())
}

fn apply_theme(cx: &mut App) {
    let Some(desktop) = cx.try_global::<Desktop>() else {
        return;
    };
    if theme::set_scheme(theme::resolve(desktop.prefs.theme, desktop.portal)) {
        cx.refresh_windows();
    }
}

/// Called by Home after each engine update.
pub fn publish(model: TrayModel, notices: Vec<Notice>, cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let desktop = cx.global_mut::<Desktop>();
    if desktop.prefs.notifications {
        for notice in notices {
            desktop.notifier.send(notice);
        }
    }
    if desktop.last_model.as_ref() != Some(&model) {
        if let Some(tray) = desktop.tray.as_ref() {
            tray.update(model.clone());
        }
        desktop.last_model = Some(model);
    }
}

fn publish_from_home(cx: &mut App) {
    let Some(home) = cx
        .try_global::<Desktop>()
        .map(|desktop| desktop.home.clone())
    else {
        return;
    };
    let model = home.read(cx).tray_model(cx);
    publish(model, Vec::new(), cx);
}
