pub(crate) mod autostart;
pub(crate) mod backend_install;
pub(crate) mod notify;
pub(crate) mod passwordless;
pub(crate) mod portal;
pub(crate) mod prefs;
pub(crate) mod tray;
pub(crate) mod update_check;
pub(crate) mod update_install;
mod updates;

pub(crate) use self::updates::{
    available_update, block_quit_for_update, dismiss_update, start_update, update_install_state,
    update_quit_notice, update_snapshot,
};
use self::updates::{maybe_start_update_check, poll_update_check, poll_update_install};

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{App, AppContext, Entity, Global, WindowHandle};

use crate::components::theme::{self, PortalScheme, ThemeMode};
use crate::config_store::ConfigStore;
use crate::windows::home::HomeView;
use crate::windows::logs::{LogLevel, LogStore};

use self::backend_install::app::poll_backend_install;
use self::notify::{Notice, Notifier};
use self::prefs::DesktopPrefs;
use self::tray::{TrayCommand, TrayLink, TrayModel, TraySpawn};
use self::update_check::Checker;

pub(crate) use self::backend_install::app::{
    backend_install_available, backend_install_quit_notice, backend_install_state,
    cancel_backend_install, confirm_backend_install, request_backend_install,
};

const PUMP_INTERVAL: Duration = Duration::from_millis(100);
// Avoids a dark-to-light flash.
const PORTAL_STARTUP_WAIT: Duration = Duration::from_millis(300);
const LAUNCH_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

struct Desktop {
    prefs: DesktopPrefs,
    portal: Option<PortalScheme>,
    portal_rx: Receiver<PortalScheme>,
    tray: Option<TrayLink>,
    tray_pending: Option<Receiver<TraySpawn>>,
    notifier: Notifier,
    home: Entity<HomeView>,
    home_window: Option<WindowHandle<HomeView>>,
    home_opening: bool,
    last_model: Option<TrayModel>,
    launch_connect: Option<std::time::Instant>,
    update: Checker,
    update_install: update_install::Updater,
    update_quit_notice: bool,
    backend_install: backend_install::Installer,
    backend_install_quit_notice: bool,
}

impl Global for Desktop {}

pub(crate) fn init(
    cx: &mut App,
    store: Entity<ConfigStore>,
    logs: Entity<LogStore>,
    settings_only: bool,
) {
    autostart::repair_if_stale();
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
            eprintln!("portalis: tray unavailable, closing the window quits: {error}");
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
        update: Checker::new(),
        update_install: update_install::Updater::new(),
        update_quit_notice: false,
        backend_install: backend_install::Installer::new(),
        backend_install_quit_notice: false,
    });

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
                    eprintln!("portalis: tray unavailable, closing the window quits: {error}");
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

    poll_update_check(cx);
    poll_update_install(cx);
    poll_backend_install(cx);
    maybe_start_update_check(cx);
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

pub(crate) fn open_logs(cx: &mut App) -> bool {
    let logs = cx
        .try_global::<Desktop>()
        .map(|desktop| desktop.home.read(cx).logs());
    if let Some(logs) = logs {
        crate::open_logs(cx, logs);
        true
    } else {
        false
    }
}

pub(crate) fn show_home(cx: &mut App) {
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

pub(crate) fn home_window_opened(cx: &mut App, handle: Option<WindowHandle<HomeView>>) {
    let desktop = cx.global_mut::<Desktop>();
    desktop.home_opening = false;
    desktop.home_window = handle;
}

pub(crate) fn keep_in_tray(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.prefs.keep_in_tray(desktop.tray.is_some()))
}

pub(crate) fn tray_available(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.tray.is_some())
}

pub(crate) fn prefs(cx: &App) -> DesktopPrefs {
    cx.try_global::<Desktop>()
        .map(|desktop| desktop.prefs.clone())
        .unwrap_or_default()
}

fn app_log(cx: &mut App, level: LogLevel, message: String) {
    with_home(cx, move |home, cx| {
        let logs = home.read(cx).logs();
        logs.update(cx, |store, cx| {
            store.mutate(cx, |buffer| buffer.push_engine_now(level, message));
        });
    });
}

fn notify_views_changed(cx: &mut App) {
    with_home(cx, |home, cx| home.update(cx, |_, cx| cx.notify()));
    cx.refresh_windows();
}

// GPUI panics when a view is read or updated during its own update, as in a Home click handler.
fn with_home(cx: &mut App, run: impl FnOnce(Entity<HomeView>, &mut App) + 'static) {
    cx.defer(move |cx| {
        let home = cx
            .try_global::<Desktop>()
            .map(|desktop| desktop.home.clone());
        if let Some(home) = home {
            run(home, cx);
        }
    });
}

pub(crate) fn update_prefs(
    cx: &mut App,
    change: impl FnOnce(&mut DesktopPrefs),
) -> Result<(), String> {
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

pub(crate) fn publish(model: TrayModel, notices: Vec<Notice>, cx: &mut App) {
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
