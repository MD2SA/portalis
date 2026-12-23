use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    accesskit, div, px, BoxShadow, ClickEvent, ClipboardItem, Context, CursorStyle, Div, Entity,
    FocusHandle, Hsla, KeyDownEvent, MouseButton, Render, Role, ScrollHandle, Stateful,
    Subscription, Task, Window,
};
use portalis_core::backend_api::BackendPreference;
use portalis_core::config::{normalize_server, ConnectMode, KnownGateway};
use portalis_core::engine::{Engine, EngineEvent, EngineSnapshot, QuitStop, SudoPurpose};
use portalis_core::failure::{Failure, FailureAction};
use portalis_core::vpn_state::VpnState;

use crate::components::a11y::{self, A11yExt};
use crate::components::focus_scroll::follow_focus;
use crate::components::theme;
use crate::components::ui;
use crate::config_store::{gateway_to_switch_to, ConfigStore, ConnectionDraft, GatewaySelection};
use crate::windows::logs::{LogBuffer, LogLevel, LogStore};
use crate::worker::{WorkerHandle, WorkerMessage, WorkerUpdate};

const WORKER_PUMP_INTERVAL: Duration = Duration::from_millis(100);

mod address;
mod desktop_glue;
mod details;
mod details_actions;
mod events;
pub(crate) mod layout;
mod menu;
mod mode;
mod notification_view;
mod presentation;
mod profile;
mod quit;
mod status;
mod sudo;
mod view;

use address::*;
use events::*;
use layout::*;
use menu::*;
use notification_view::*;
pub(crate) use presentation::format_report_context;
use presentation::*;

pub(crate) struct HomeView {
    notices: crate::desktop::notify::NoticeTracker,
    store: Entity<ConfigStore>,
    logs: Entity<LogStore>,
    config_revision: u64,
    gateway_selection: GatewaySelection,
    credential_clears: u64,
    worker: WorkerHandle,
    snapshot: EngineSnapshot,
    events: HomeEvents,
    root_focus: FocusHandle,
    sudo_focus: FocusHandle,
    sudo_modal_focus: FocusHandle,
    address: AddressField,
    mode_pill_focus: FocusHandle,
    mode_modal_focus: FocusHandle,
    mode_portal_focus: FocusHandle,
    mode_gateway_focus: FocusHandle,
    profile_pill_focus: FocusHandle,
    profile_popover_focus: FocusHandle,
    profile_selected_focus: FocusHandle,
    details_button_focus: FocusHandle,
    details_focus: FocusHandle,
    details_scroll: ScrollHandle,
    profile_list_scroll: ScrollHandle,
    backend_scroll: ScrollHandle,
    quit_focus: FocusHandle,
    quit_stay_focus: FocusHandle,
    quit_focus_pending: bool,
    quit_return_focus: Option<FocusHandle>,
    details_open: bool,
    details_feedback: Option<String>,
    mode_modal_open: bool,
    mode_modal_error: Option<String>,
    profile_popover_open: bool,
    profile_popover_error: Option<String>,
    notification: Option<HomeNotification>,
    notification_copied: bool,
    notification_details_open: bool,
    backend_command_copied: bool,
    clear_confirm: bool,
    // Avoids reopening a dismissed notice on every poll of the same persistent error.
    last_engine_error: Option<Failure>,
    quit_prompt: bool,
    stop_on_quit: QuitStop,
    _config_subscription: Subscription,
    _logs_subscription: Subscription,
    _worker_task: Task<()>,
}

impl HomeView {
    pub(crate) fn new(
        store: Entity<ConfigStore>,
        logs: Entity<LogStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (config, config_revision, initial_address) = {
            let store = store.read(cx);
            (
                store.config().clone(),
                store.revision(),
                displayed_address(&store.connection()),
            )
        };
        let engine = Engine::new(config);
        let stop_on_quit = engine.quit_stop_handle();
        let snapshot = engine.snapshot().clone();
        let worker = WorkerHandle::spawn(engine);
        let credential_clears = store.read(cx).credential_clears();
        let gateway_selection = store.read(cx).gateway_selection();
        let root_focus = cx.focus_handle();
        let sudo_focus = cx.focus_handle().tab_stop(true);
        let sudo_modal_focus = cx.focus_handle();
        let address_focus = cx.focus_handle().tab_stop(true);
        let mode_pill_focus = cx.focus_handle().tab_stop(true);
        let mode_modal_focus = cx.focus_handle();
        let mode_portal_focus = cx.focus_handle().tab_stop(true);
        let mode_gateway_focus = cx.focus_handle().tab_stop(true);
        let profile_pill_focus = cx.focus_handle().tab_stop(true);
        let profile_popover_focus = cx.focus_handle();
        let profile_selected_focus = cx.focus_handle().tab_stop(true);
        let details_button_focus = cx.focus_handle().tab_stop(true);
        let details_focus = cx.focus_handle();
        let quit_focus = cx.focus_handle();
        let quit_stay_focus = cx.focus_handle().tab_stop(true);

        // Settings writes notify this entity. Only a new revision touches the
        // worker, so unrelated repaints cannot reset a live connection.
        let config_subscription = cx.observe(&store, |this, store, cx| {
            let clears = store.read(cx).credential_clears();
            if clears != this.credential_clears {
                this.credential_clears = clears;
                this.worker.clear_credentials(false);
            }
            this.apply_config(&store, cx);
        });
        let logs_subscription = cx.observe(&logs, |_, _, cx| cx.notify());

        let worker_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(WORKER_PUMP_INTERVAL).await;

            let updated = this.update_in(cx, |this, window, cx| {
                let mut changed = false;
                let mut prompt_opened = false;
                let mut prompt_closed = false;

                while let Some(message) = this.worker.try_recv() {
                    changed = true;
                    match message {
                        WorkerMessage::Update(update) => match this.apply_update(*update, cx) {
                            PromptChange::Opened => prompt_opened = true,
                            PromptChange::Closed => prompt_closed = true,
                            PromptChange::None => {}
                        },
                        WorkerMessage::Notice(text) => {
                            this.logs.update(cx, |store, cx| {
                                store.mutate(cx, |logs| logs.push_now(text.clone()))
                            });
                            this.details_feedback = Some(text);
                        }
                        WorkerMessage::CommandFailed(error) => {
                            if let Some(prompt) = this.events.prompt.as_mut() {
                                prompt.busy = false;
                                prompt.error = Some(error);
                            }
                        }
                    }
                }

                if prompt_opened && this.events.prompt.is_some() {
                    this.close_overlays();
                    window.focus(&this.sudo_focus, cx);
                } else if (prompt_closed && this.events.prompt.is_none())
                    || (!this.editing_enabled() && this.address.focus.is_focused(window))
                {
                    window.focus(&this.root_focus, cx);
                }
                if this.quit_focus_pending && this.quit_prompt {
                    this.quit_return_focus = window.focused(cx);
                    window.focus(&this.quit_stay_focus, cx);
                    this.quit_focus_pending = false;
                }
                if changed {
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        });

        Self {
            notices: Default::default(),
            store,
            logs,
            config_revision,
            gateway_selection,
            credential_clears,
            worker,
            snapshot,
            events: HomeEvents::default(),
            root_focus,
            sudo_focus,
            sudo_modal_focus,
            address: AddressField::new(initial_address, address_focus),
            mode_pill_focus,
            mode_modal_focus,
            mode_portal_focus,
            mode_gateway_focus,
            profile_pill_focus,
            profile_popover_focus,
            profile_selected_focus,
            details_button_focus,
            details_focus,
            details_scroll: ScrollHandle::new(),
            profile_list_scroll: ScrollHandle::new(),
            backend_scroll: ScrollHandle::new(),
            quit_focus,
            quit_stay_focus,
            quit_focus_pending: false,
            quit_return_focus: None,
            details_open: false,
            details_feedback: None,
            mode_modal_open: false,
            mode_modal_error: None,
            profile_popover_open: false,
            profile_popover_error: None,
            notification: None,
            notification_copied: false,
            notification_details_open: false,
            backend_command_copied: false,
            clear_confirm: false,
            last_engine_error: None,
            quit_prompt: false,
            stop_on_quit,
            _config_subscription: config_subscription,
            _logs_subscription: logs_subscription,
            _worker_task: worker_task,
        }
    }

    fn apply_config(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        let (revision, config, draft, selection) = {
            let store = store.read(cx);
            (
                store.revision(),
                store.config().clone(),
                store.connection(),
                store.gateway_selection(),
            )
        };
        if revision == self.config_revision {
            return;
        }
        self.config_revision = revision;
        self.address.sync(displayed_address(&draft));
        self.worker.replace_config(config);
        let previous = std::mem::replace(&mut self.gateway_selection, selection);
        let can_switch = self.state() == VpnState::Connected && self.snapshot.can_switch_gateway;
        if let Some(host) = gateway_to_switch_to(
            &previous,
            &self.gateway_selection,
            &self.snapshot.details.gateway,
            can_switch,
        ) {
            self.worker.switch_gateway(host);
        }
        cx.notify();
    }

    fn apply_update(&mut self, update: WorkerUpdate, cx: &mut Context<Self>) -> PromptChange {
        let WorkerUpdate {
            snapshot,
            sudo_purpose,
            events,
        } = update;
        let latest_error_event = events.iter().rev().find_map(|event| match event {
            EngineEvent::Error(failure) => Some(failure.clone()),
            _ => None,
        });
        let latest_error_text = events.iter().rev().find_map(|event| match event {
            EngineEvent::Error(failure) => Some(failure.technical_text().to_string()),
            EngineEvent::SudoAuthFailed(message) => Some(message.clone()),
            _ => None,
        });
        let home_events = &mut self.events;
        let change = self.logs.update(cx, |store, cx| {
            store.set_snapshot(snapshot.clone());
            store.mutate(cx, |logs| {
                home_events.apply_update(snapshot.state, sudo_purpose, &events, logs)
            })
        });
        let was_editing = self.editing_enabled();
        self.remember_reported_gateways(&snapshot.details.gateways, cx);
        self.snapshot = snapshot;
        let prompt_open = self.events.prompt.is_some();
        let prompt_owns_error = latest_error_text.as_deref().is_some_and(|message| {
            self.events
                .prompt
                .as_ref()
                .and_then(|prompt| prompt.error.as_deref())
                == Some(message)
        });
        if reconcile_notification(
            &mut self.notification,
            &mut self.last_engine_error,
            self.snapshot.state,
            self.snapshot.error.as_ref(),
            latest_error_event.as_ref(),
            prompt_open,
            prompt_owns_error,
        ) {
            self.notification_copied = false;
            self.notification_details_open = false;
        }
        if was_editing && !self.editing_enabled() {
            let address = displayed_address(&self.store.read(cx).connection());
            self.address.sync(address);
        }
        self.publish_desktop(&events, cx);
        change
    }

    fn remember_reported_gateways(&mut self, gateways: &[KnownGateway], cx: &mut Context<Self>) {
        let all_known = {
            let known = self.store.read(cx).known_gateways();
            gateways.iter().all(|gateway| {
                known
                    .iter()
                    .any(|known| known.address.eq_ignore_ascii_case(&gateway.address))
            })
        };
        if all_known {
            return;
        }
        self.store.update(cx, |store, cx| {
            if let Ok(true) = store.remember_gateways(gateways) {
                cx.notify();
            }
        });
    }

    fn on_primary_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let action = self.primary_action();
        if !action.enabled {
            return;
        }
        match action.command {
            Some(PrimaryCommand::Connect) => {
                // Commit a dirty address before Connect; FIFO commands ensure
                // the config replacement reaches the worker first.
                if !self.commit_address(cx) || !self.validate_connect_address(cx) {
                    window.focus(&self.address.focus, cx);
                    return;
                }
                self.notices.begin_attempt();
                self.worker.connect();
                window.focus(&self.root_focus, cx);
            }
            Some(PrimaryCommand::Disconnect) => {
                self.worker.disconnect();
                window.focus(&self.root_focus, cx);
            }
            Some(PrimaryCommand::CancelAuth) => {
                self.worker.cancel_auth();
                window.focus(&self.root_focus, cx);
            }
            None => return,
        }
        cx.notify();
    }

    fn primary_action(&self) -> PrimaryAction {
        primary_action(
            self.state(),
            self.snapshot.has_child,
            self.snapshot.auth_cancelling,
        )
    }

    fn close_overlays(&mut self) {
        self.details_open = false;
        self.details_feedback = None;
        self.mode_modal_open = false;
        self.mode_modal_error = None;
        self.profile_popover_open = false;
        self.profile_popover_error = None;
    }

    fn active_overlay_focus(&self) -> Option<&FocusHandle> {
        if self.quit_prompt {
            Some(&self.quit_focus)
        } else if self.events.prompt.is_some() {
            Some(&self.sudo_modal_focus)
        } else if self.mode_modal_open {
            Some(&self.mode_modal_focus)
        } else if self.profile_popover_open {
            Some(&self.profile_popover_focus)
        } else if self.details_open {
            Some(&self.details_focus)
        } else {
            None
        }
    }

    pub(super) fn restore_trigger_focus(
        &mut self,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        a11y::restore_focus(Some(trigger.clone()), &self.root_focus, window, cx);
        cx.notify();
    }

    fn on_home_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if a11y::handle_tab_key(event, self.active_overlay_focus(), window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.mode_modal_open
            && matches!(event.keystroke.key.as_str(), "up" | "down")
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.platform
        {
            let target = if self.mode_portal_focus.is_focused(window) {
                &self.mode_gateway_focus
            } else {
                &self.mode_portal_focus
            };
            window.focus(target, cx);
            cx.stop_propagation();
            return;
        }
        if self.profile_popover_open {
            if let Some(container) = self.active_overlay_focus() {
                if a11y::handle_menu_key(event, container, window, cx) {
                    cx.stop_propagation();
                    return;
                }
            }
        }
        if event.keystroke.key != "escape" {
            return;
        }
        if self.quit_prompt {
            self.stay(window, cx);
        } else if self.events.prompt.is_some() {
            self.cancel_sudo(window, cx);
        } else if self.mode_modal_open {
            self.close_mode_modal(window, cx);
        } else if self.profile_popover_open {
            self.close_profile_popover(window, cx);
        } else if self.details_open {
            self.close_details(window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    pub(crate) fn root_focus(&self) -> FocusHandle {
        self.root_focus.clone()
    }

    fn state(&self) -> VpnState {
        self.snapshot.state
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.state() == VpnState::Connected
    }

    pub(crate) fn vpn_active(&self) -> bool {
        self.state().is_active() || self.snapshot.has_child
    }

    pub(crate) fn backend_installed(&self) -> bool {
        self.snapshot.installed
    }

    pub(crate) fn backend_label(&self) -> &'static str {
        self.snapshot.backend_label
    }

    pub(crate) fn check_backend_again(&mut self, cx: &mut Context<Self>) {
        self.worker.redetect_backend();
        self.logs.update(cx, |store, cx| {
            store.mutate(cx, |buffer| buffer.push_now("Checking for a VPN backend"));
        });
        cx.notify();
    }

    pub(crate) fn logs(&self) -> Entity<LogStore> {
        self.logs.clone()
    }
}

#[cfg(test)]
mod tests;
