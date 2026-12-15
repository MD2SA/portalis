//! Home's side of the desktop integration: tray model, tray commands, launch
//! behaviour and notification hand-off. Kept out of `home.rs` on purpose.

use gp_tui::engine::EngineEvent;
use gp_tui::model::VpnState;
use gpui::Context;

use super::{displayed_address, HomeView, PrimaryCommand};
use crate::desktop::tray::TrayModel;
use crate::desktop::{self, notify::Notice};

impl HomeView {
    /// Everything the tray needs to render.
    pub(crate) fn tray_model(&self, cx: &gpui::App) -> TrayModel {
        let store = self.store.read(cx);
        let config = store.config();
        let action = self.primary_action();
        TrayModel {
            state: self.state(),
            primary_label: action.label,
            primary_enabled: action.enabled,
            profiles: config.profiles.iter().map(|p| p.name.clone()).collect(),
            active_profile: (!store.is_no_profile()).then(|| config.active.clone()),
            profiles_enabled: self.editing_enabled(),
            target: displayed_address(&store.connection()),
        }
    }

    /// Same action as Home's main button. Returns true when the window should
    /// be shown (nothing could be done without the user).
    pub(crate) fn tray_primary(&mut self, cx: &mut Context<Self>) -> bool {
        let action = self.primary_action();
        if !action.enabled {
            return false;
        }
        match action.command {
            Some(PrimaryCommand::Connect) => {
                if !self.commit_address(cx) || !self.validate_connect_address(cx) {
                    return true;
                }
                self.user_stop = false;
                self.notices.reset_failure();
                self.worker.connect();
            }
            Some(PrimaryCommand::Disconnect) => {
                self.user_stop = true;
                self.worker.disconnect();
            }
            Some(PrimaryCommand::CancelAuth) => {
                self.user_stop = true;
                self.worker.cancel_auth();
            }
            None => return false,
        }
        cx.notify();
        false
    }

    /// Switch profile from the tray. Returns true on failure so the window can
    /// show why.
    pub(crate) fn tray_select_profile(
        &mut self,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editing_enabled() {
            return false;
        }
        let result = self.store.update(cx, |store, cx| {
            let result = match name.as_deref() {
                None => store.select_no_profile(),
                Some(name) => store.select_profile(name),
            };
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.sync_address_from_store(cx);
                self.address.error = None;
                cx.notify();
                false
            }
            Err(error) => {
                self.profile_popover_error = Some(error);
                true
            }
        }
    }

    pub(crate) fn tray_quit(&mut self, cx: &mut Context<Self>) {
        self.request_quit(cx);
    }

    /// "Connect on launch": returns true once handled (connected, attempted,
    /// or impossible), false while the first backend poll is still pending.
    pub(crate) fn launch_connect(&mut self, cx: &mut Context<Self>) -> bool {
        if self.state() == VpnState::Unknown {
            return false;
        }
        if matches!(self.primary_action().command, Some(PrimaryCommand::Connect)) {
            self.tray_primary(cx);
        }
        true
    }

    /// Called at the end of each engine update.
    pub(super) fn publish_desktop(&mut self, events: &[EngineEvent], cx: &mut Context<Self>) {
        let target = displayed_address(&self.store.read(cx).connection());
        let notices: Vec<Notice> =
            self.notices
                .observe(self.snapshot.state, events, self.user_stop, &target);
        self.user_stop = desktop::notify::user_stop_after(self.user_stop, self.snapshot.state);
        let model = self.tray_model(cx);
        let prompt = self.events.prompt.is_some();
        desktop::publish(model, notices, cx);
        if prompt {
            // Needs the sudo prompt: bring the window back. Deferred because
            // Home is mid-update here.
            cx.spawn(async move |_, cx| {
                cx.update(desktop::show_home);
            })
            .detach();
        }
    }
}
