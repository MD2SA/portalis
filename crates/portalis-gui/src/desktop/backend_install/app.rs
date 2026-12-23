use gpui::App;
use portalis_core::platform::InstallMethod;

use crate::windows::logs::LogLevel;

use super::super::{app_log, home, notify_views_changed, Desktop};
use super::{pkexec_available, Poll, State};

pub(crate) fn backend_install_state(cx: &App) -> State {
    cx.try_global::<Desktop>()
        .map(|desktop| desktop.backend_install.snapshot())
        .unwrap_or_default()
}

pub(crate) fn backend_install_available(cx: &App) -> bool {
    cx.has_global::<Desktop>() && pkexec_available()
}

pub(crate) fn backend_install_quit_notice(cx: &App) -> bool {
    cx.try_global::<Desktop>()
        .is_some_and(|desktop| desktop.backend_install_quit_notice)
}

pub(crate) fn request_backend_install(cx: &mut App, method: InstallMethod) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    cx.global_mut::<Desktop>().backend_install.request(method);
    cx.global_mut::<Desktop>().backend_install_quit_notice = false;
    notify_views_changed(cx);
}

pub(crate) fn cancel_backend_install(cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    cx.global_mut::<Desktop>().backend_install.cancel();
    notify_views_changed(cx);
}

pub(crate) fn confirm_backend_install(cx: &mut App, method: InstallMethod) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let result = cx.global_mut::<Desktop>().backend_install.start(method);
    if let Err(error) = result {
        cx.global_mut::<Desktop>().backend_install.fail(error);
    }
    cx.global_mut::<Desktop>().backend_install_quit_notice = false;
    notify_views_changed(cx);
}

pub(crate) fn poll_backend_install(cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let poll = cx.global_mut::<Desktop>().backend_install.poll();
    match poll {
        Poll::Unchanged => {}
        Poll::Done => {
            cx.global_mut::<Desktop>().backend_install_quit_notice = false;
            app_log(
                cx,
                LogLevel::Info,
                "Installed globalprotect-openconnect".to_string(),
            );
            let home = home(cx);
            home.update(cx, |home, cx| home.check_backend_again(cx));
            notify_views_changed(cx);
        }
        Poll::Cancelled => {
            cx.global_mut::<Desktop>().backend_install_quit_notice = false;
            notify_views_changed(cx);
        }
        Poll::Failed { message } => {
            cx.global_mut::<Desktop>().backend_install_quit_notice = false;
            app_log(
                cx,
                LogLevel::Warn,
                format!("Backend install failed: {message}"),
            );
            notify_views_changed(cx);
        }
    }
}
