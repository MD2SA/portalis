use super::*;

pub(crate) fn update_snapshot(cx: &App) -> update_check::Snapshot {
    cx.try_global::<Desktop>()
        .map(|desktop| desktop.update.snapshot())
        .unwrap_or_default()
}

pub(crate) fn update_install_state(cx: &App) -> update_install::State {
    cx.try_global::<Desktop>()
        .map(|desktop| desktop.update_install.snapshot())
        .unwrap_or_default()
}

pub(crate) fn start_update(cx: &mut App, release: update_check::ReleaseInfo) {
    with_home(cx, move |home, cx| start_update_with(home, cx, release));
}

fn start_update_with(home: Entity<HomeView>, cx: &mut App, release: update_check::ReleaseInfo) {
    let vpn_active = cx.global::<Desktop>().launch_connect.is_some() || home.read(cx).vpn_active();
    let version = release.version;
    let result = if vpn_active {
        Err("Disconnect the VPN before updating.".to_string())
    } else {
        cx.global_mut::<Desktop>().update_install.start(version)
    };
    if result.is_ok() {
        cx.global_mut::<Desktop>().update_quit_notice = false;
    }
    if let Err(error) = result {
        cx.global_mut::<Desktop>()
            .update_install
            .fail(version, error);
    }
    notify_update_changed(cx);
}

pub(crate) fn update_quit_notice(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.update_quit_notice)
}

pub(crate) fn set_update_quit_notice(cx: &mut App, visible: bool) {
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().update_quit_notice = visible;
    }
}

fn set_backend_install_quit_notice(cx: &mut App, visible: bool) {
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().backend_install_quit_notice = visible;
    }
}

pub(crate) fn block_quit_for_update(cx: &mut App) -> bool {
    let mut blocked = false;
    if update_install::quit_blocked_by_update(&update_install_state(cx)) {
        set_update_quit_notice(cx, true);
        blocked = true;
    }
    if backend_install::quit_blocked_by_install(&backend_install_state(cx)) {
        set_backend_install_quit_notice(cx, true);
        blocked = true;
    }
    blocked
}

pub(crate) fn available_update(cx: &App) -> Option<update_check::ReleaseInfo> {
    let prefs = prefs(cx);
    if !prefs.check_for_updates {
        return None;
    }
    if matches!(
        update_install_state(cx),
        update_install::State::Installed { .. }
    ) {
        return None;
    }
    let snapshot = update_snapshot(cx);
    match snapshot.result {
        Some(update_check::CheckResult::Available(release)) => {
            let version = release.version.to_string();
            if prefs.dismissed_update.as_deref() == Some(version.as_str()) {
                None
            } else {
                Some(release)
            }
        }
        _ => None,
    }
}

pub(crate) fn dismiss_update(cx: &mut App, version: &str) {
    let mut next = prefs(cx);
    if next.dismissed_update.as_deref() == Some(version) {
        return;
    }
    next.dismissed_update = Some(version.to_string());
    let save = next.save();
    if cx.has_global::<Desktop>() {
        cx.global_mut::<Desktop>().prefs = next;
    }
    if let Err(error) = save {
        app_log(
            cx,
            LogLevel::Warn,
            format!("Could not save dismissed update: {error}"),
        );
    }
    notify_update_changed(cx);
}

fn notify_update_changed(cx: &mut App) {
    notify_views_changed(cx);
}

pub(super) fn poll_update_check(cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let result = cx.global_mut::<Desktop>().update.poll();
    if let Some(result) = result {
        if let Err(error) = &result {
            app_log(cx, LogLevel::Warn, format!("Update check failed: {error}"));
        }
        notify_update_changed(cx);
    }
}

pub(super) fn poll_update_install(cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let poll = cx.global_mut::<Desktop>().update_install.poll();
    match poll {
        update_install::Poll::Unchanged => {}
        update_install::Poll::Progress => notify_update_changed(cx),
        update_install::Poll::Installed(version) => {
            app_log(
                cx,
                LogLevel::Info,
                format!("Installed portalis {version}. Restart to finish."),
            );
            notify_update_changed(cx);
        }
        update_install::Poll::Failed { version, message } => {
            app_log(
                cx,
                LogLevel::Warn,
                format!("Update to {version} failed: {message}"),
            );
            notify_update_changed(cx);
        }
    }
}

pub(super) fn maybe_start_update_check(cx: &mut App) {
    let (enabled, persisted_last, vpn_active) = {
        let Some(desktop) = cx.try_global::<Desktop>() else {
            return;
        };
        let home = desktop.home.clone();
        let vpn_active = desktop.launch_connect.is_some() || home.read(cx).vpn_active();
        (
            desktop.prefs.check_for_updates,
            desktop.prefs.last_update_check,
            vpn_active,
        )
    };
    let now = update_check::unix_now();
    let should_start =
        cx.global::<Desktop>()
            .update
            .should_start(enabled, persisted_last, now, vpn_active);
    if !should_start {
        return;
    }

    let save = {
        let desktop = cx.global_mut::<Desktop>();
        desktop.update.mark_attempt(now);
        desktop.prefs.last_update_check = Some(now);
        desktop.prefs.save()
    };
    if let Err(error) = save {
        app_log(
            cx,
            LogLevel::Warn,
            format!("Could not save update check time: {error}"),
        );
    }
    let start = cx
        .global_mut::<Desktop>()
        .update
        .start(portalis_core::VERSION);
    match start {
        Ok(()) => notify_update_changed(cx),
        Err(error) => app_log(cx, LogLevel::Warn, error),
    }
}
