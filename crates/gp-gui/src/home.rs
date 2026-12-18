//! Production Home window.
//!

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    div, px, BoxShadow, ClickEvent, ClipboardItem, Context, CursorStyle, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, MouseButton, Render, Stateful, Subscription, Task, TextRun, Window,
};
use portalis_vpn::config::{normalize_server, ConnectMode, KnownGateway};
use portalis_vpn::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use portalis_vpn::model::VpnState;

use crate::config::{gateway_to_switch_to, ConfigStore, ConnectionDraft, GatewaySelection};
use crate::logs::{LogBuffer, LogLevel, LogStore};
use crate::theme;
use crate::ui;
use crate::worker::{WorkerHandle, WorkerMessage, WorkerUpdate};

const WORKER_PUMP_INTERVAL: Duration = Duration::from_millis(100);

/// What the primary button should send to the worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryCommand {
    Connect,
    Disconnect,
    CancelAuth,
}

/// Presentation and command mapping for the current connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrimaryAction {
    pub command: Option<PrimaryCommand>,
    pub label: &'static str,
    pub enabled: bool,
}

// A tracked child outlives a visible Error or stale Disconnected, so Disconnect must still be
// offered instead of a second Connect.
/// Pure state -> primary action mapping, kept separate for tests and so the click handler can never act on a stale label.
pub fn primary_action(state: VpnState, has_child: bool, auth_cancelling: bool) -> PrimaryAction {
    match state {
        VpnState::Connected => PrimaryAction {
            command: Some(PrimaryCommand::Disconnect),
            label: "Disconnect",
            enabled: true,
        },
        VpnState::WaitingBrowser if auth_cancelling => PrimaryAction {
            command: None,
            label: "Cancelling…",
            enabled: false,
        },
        VpnState::WaitingBrowser => PrimaryAction {
            command: Some(PrimaryCommand::CancelAuth),
            label: "Cancel sign-in",
            enabled: true,
        },
        VpnState::WaitingSudo => PrimaryAction {
            command: None,
            label: "Waiting for sudo",
            enabled: false,
        },
        VpnState::Connecting => PrimaryAction {
            command: Some(PrimaryCommand::CancelAuth),
            label: "Cancel",
            enabled: true,
        },
        VpnState::Disconnecting => PrimaryAction {
            command: None,
            label: "Disconnecting…",
            enabled: false,
        },
        VpnState::Disconnected | VpnState::Unknown | VpnState::Error | VpnState::NoBackend
            if has_child =>
        {
            PrimaryAction {
                command: Some(PrimaryCommand::Disconnect),
                label: "Disconnect",
                enabled: true,
            }
        }
        VpnState::Error => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Retry",
            enabled: true,
        },
        VpnState::Disconnected | VpnState::Unknown => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: true,
        },
        VpnState::NoBackend => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: false,
        },
    }
}

fn state_title_label(state: VpnState, auth_cancelling: bool) -> &'static str {
    if state == VpnState::WaitingBrowser && auth_cancelling {
        "Cancelling…"
    } else {
        state.label()
    }
}

fn state_title_label_for(
    state: VpnState,
    auth_cancelling: bool,
    vpn_password_prompt: bool,
) -> &'static str {
    if state == VpnState::WaitingBrowser && !auth_cancelling && vpn_password_prompt {
        "Waiting for password"
    } else {
        state_title_label(state, auth_cancelling)
    }
}

/// Whether closing the Home window may leave a tunnel (or a connection operation that owns a child process) behind.
pub fn quit_needs_confirmation(state: VpnState, has_child: bool) -> bool {
    has_child || state.is_active()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Sudo,
    VpnPassword,
}

// Deliberately not `Debug`: a derived formatter would print the password.
/// The open sudo or VPN password prompt.
#[derive(PartialEq, Eq)]
pub struct SudoPrompt {
    pub kind: PromptKind,
    pub purpose: SudoPurpose,
    pub password: String,
    pub busy: bool,
    pub error: Option<String>,
}

impl SudoPrompt {
    fn new(purpose: SudoPurpose) -> Self {
        Self {
            kind: PromptKind::Sudo,
            purpose,
            password: String::new(),
            busy: false,
            error: None,
        }
    }

    fn vpn_password() -> Self {
        Self {
            kind: PromptKind::VpnPassword,
            purpose: SudoPurpose::Connect,
            password: String::new(),
            busy: false,
            error: None,
        }
    }
}

impl Drop for SudoPrompt {
    fn drop(&mut self) {
        // Overwrite the heap buffer before releasing it. Submit already moves
        // the buffer into the worker, so this only fires for cancellations,
        // replacements and a closed window.
        let mut bytes = std::mem::take(&mut self.password).into_bytes();
        bytes.fill(0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptChange {
    None,
    Opened,
    Closed,
}

/// Visual severity for the floating Home failure notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationTone {
    Error,
    Warning,
}

impl NotificationTone {
    fn color(self) -> Hsla {
        match self {
            NotificationTone::Error => theme::error(),
            NotificationTone::Warning => theme::warning(),
        }
    }
}

/// Compact, dismissible failure notice shown over Home content instead of taking permanent layout height inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeNotification {
    pub tone: NotificationTone,
    pub title: &'static str,
    pub message: String,
}

impl HomeNotification {
    fn from_error(state: VpnState, message: impl Into<String>) -> Self {
        let tone = if state == VpnState::Error {
            NotificationTone::Error
        } else {
            NotificationTone::Warning
        };
        let title = match tone {
            NotificationTone::Error => "Connection failed",
            NotificationTone::Warning => "Alert",
        };
        Self {
            tone,
            title,
            message: message.into(),
        }
    }

    fn tone_color(&self) -> Hsla {
        self.tone.color()
    }
}

/// Reducer for engine events that do not belong in the immutable snapshot:
#[derive(Default)]
pub struct HomeEvents {
    pub prompt: Option<SudoPrompt>,
}

impl HomeEvents {
    /// Apply a worker update and report whether the sudo prompt appeared or disappeared because of it.
    pub fn apply_update(
        &mut self,
        state: VpnState,
        sudo_purpose: Option<SudoPurpose>,
        events: &[EngineEvent],
        logs: &mut LogBuffer,
    ) -> PromptChange {
        let was_open = self.prompt.is_some();
        for event in events {
            self.apply_event(event, logs);
        }
        self.sync_prompt(state, sudo_purpose);

        match (was_open, self.prompt.is_some()) {
            (false, true) => PromptChange::Opened,
            (true, false) => PromptChange::Closed,
            _ => PromptChange::None,
        }
    }

    fn apply_event(&mut self, event: &EngineEvent, logs: &mut LogBuffer) {
        match event {
            EngineEvent::AuthStarted => {
                logs.push_now("Browser sign-in started");
            }
            EngineEvent::SudoRequired { purpose } => {
                let text = format!("sudo password required to {}", purpose.label());
                self.prompt = Some(SudoPrompt::new(*purpose));
                logs.push_now(text);
            }
            EngineEvent::PasswordRequired => {
                self.prompt = Some(SudoPrompt::vpn_password());
                logs.push_now("VPN password required");
            }
            EngineEvent::Connected => {
                self.prompt = None;
                logs.push_now("Tunnel connected");
            }
            EngineEvent::Disconnected => {
                self.prompt = None;
                logs.push_now("Disconnected");
            }
            EngineEvent::UserStop => {}
            EngineEvent::Error(message) | EngineEvent::SudoAuthFailed(message) => {
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.busy = false;
                    prompt.error = Some(message.clone());
                }
                logs.push_engine_now(LogLevel::Error, format!("Error: {message}"));
            }
            EngineEvent::Log(line) => logs.push_now(line.clone()),
            EngineEvent::SessionExpiring { warning, .. } => {
                logs.push_now(format!("Session expires in about {}", warning.label()));
            }
            EngineEvent::ReconnectScheduled { attempt, delay, .. } => {
                logs.push_now(format!(
                    "Auto-reconnect attempt {attempt} in {}s",
                    delay.as_secs()
                ));
            }
            EngineEvent::Reconnecting { reason, .. } => {
                logs.push_now(format!("Reconnecting ({})", reason.label()));
            }
            EngineEvent::ReconnectGaveUp { attempts } => {
                logs.push_now(format!("Auto-reconnect gave up after {attempts} attempts"));
            }
            EngineEvent::ReconnectCancelled => logs.push_now("Pending reconnect cancelled"),
            EngineEvent::CredentialsCleared { removed, failed } => {
                logs.push_now(format!(
                    "Credentials cleared: {removed} removed, {failed} failed"
                ));
            }
            EngineEvent::StateChanged(state) => {
                let keep_vpn_password = *state == VpnState::WaitingBrowser
                    && self
                        .prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);
                if *state != VpnState::WaitingSudo && !keep_vpn_password {
                    self.prompt = None;
                }
                logs.push_engine_now(LogLevel::Info, format!("State → {}", state.label()));
            }
        }
    }

    // e.g. the GUI starts while the TUI is already waiting; use `sudo_purpose` to open the prompt.
    fn sync_prompt(&mut self, state: VpnState, sudo_purpose: Option<SudoPurpose>) {
        if state != VpnState::WaitingSudo {
            let keep_vpn_password = state == VpnState::WaitingBrowser
                && self
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);
            if !keep_vpn_password {
                self.prompt = None;
            }
            return;
        }
        if let Some(purpose) = sudo_purpose {
            let replace = match self.prompt.as_mut() {
                Some(prompt) if prompt.kind == PromptKind::Sudo => {
                    prompt.purpose = purpose;
                    false
                }
                _ => true,
            };
            if replace {
                self.prompt = Some(SudoPrompt::new(purpose));
            }
        } else if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword)
        {
            self.prompt = None;
        }
    }
}

fn state_tone(state: VpnState) -> Hsla {
    match state {
        VpnState::Connected => theme::success(),
        VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting
        | VpnState::NoBackend => theme::warning(),
        VpnState::Error => theme::error(),
        VpnState::Disconnected | VpnState::Unknown => theme::muted(),
    }
}

fn display_or(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn effective_gateway_for(snapshot: &EngineSnapshot) -> String {
    if !snapshot.gateway.trim().is_empty() {
        snapshot.gateway.clone()
    } else if snapshot.mode == ConnectMode::Gateway {
        snapshot.portal.clone()
    } else {
        String::new()
    }
}

fn gateway_label_for(snapshot: &EngineSnapshot) -> String {
    match snapshot.mode {
        ConnectMode::Portal if !snapshot.selected_gateway.trim().is_empty() => {
            snapshot.selected_gateway.trim().to_string()
        }
        ConnectMode::Portal => "Auto select".to_string(),
        ConnectMode::Gateway => {
            let gateway = effective_gateway_for(snapshot);
            if gateway.is_empty() {
                "Auto select".to_string()
            } else {
                gateway
            }
        }
    }
}

/// Host shown in the connected card's **Server** row.
///
/// In portal mode this is the portal host. In gateway mode the server address
/// is the direct gateway (falling back to the portal when gateway is empty),
/// matching the editable Server address field.
fn server_label_for(snapshot: &EngineSnapshot) -> String {
    let server = match snapshot.mode {
        ConnectMode::Portal => snapshot.portal.clone(),
        ConnectMode::Gateway => effective_gateway_for(snapshot),
    };
    display_or(&server, "Not configured")
}

pub(crate) fn format_report_context(snapshot: &EngineSnapshot) -> String {
    let profile = display_or(&snapshot.active_profile, "No profile");
    let portal = display_or(&snapshot.portal, "Not configured");
    let gateway = gateway_label_for(snapshot);
    let backend = format!(
        "{} · {}",
        snapshot.backend_label,
        snapshot.preference.label()
    );

    let mut report = String::new();
    report.push_str(&format!("State: {}\n", snapshot.state.label()));
    report.push_str(&format!("Profile: {profile}\n"));
    report.push_str(&format!("Mode: {}\n", mode_label(snapshot.mode)));
    report.push_str(&format!("Portal: {portal}\n"));
    report.push_str(&format!("Gateway: {gateway}\n"));
    report.push_str(&format!("Backend: {backend}\n"));
    report.push_str(&format!("Client OS: {}\n", snapshot.client_os.as_arg()));
    if !snapshot.username.trim().is_empty() {
        report.push_str(&format!("User: {}\n", snapshot.username.trim()));
    }
    report.push_str(&format!(
        "Live gateway: {}\n",
        display_or(&snapshot.details.gateway, "—")
    ));
    report.push_str(&format!(
        "Gateway IP: {}\n",
        display_or(&snapshot.details.gateway_ip, "—")
    ));
    report.push_str(&format!("IP: {}\n", display_or(&snapshot.details.ip, "—")));
    report.push_str(&format!(
        "Protocol: {}\n",
        display_or(&snapshot.details.protocol, "—")
    ));
    report.push_str(&format!(
        "Active for: {}\n",
        display_or(&snapshot.details.uptime, "—")
    ));
    report.push_str(&format!(
        "Tracked tunnel: {}\n",
        if snapshot.has_child { "yes" } else { "no" }
    ));
    report
}

mod address;
mod desktop_glue;
mod details;
mod menu;
mod mode_profile;
mod notification_view;
mod quit;
mod sudo;

use address::*;
use menu::*;
use mode_profile::*;
use notification_view::*;
use quit::*;

pub struct HomeView {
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
    address: AddressField,
    menu_open: bool,
    help_open: bool,
    details_open: bool,
    details_feedback: Option<String>,
    mode_modal_open: bool,
    mode_modal_error: Option<String>,
    profile_popover_open: bool,
    profile_popover_error: Option<String>,
    notification: Option<HomeNotification>,
    notification_copied: bool,
    clear_confirm: bool,
    // Avoids reopening a dismissed notice on every poll of the same persistent error.
    last_engine_error: Option<String>,
    quit_prompt: bool,
    quit_pending: Option<QuitPending>,
    quit_error: Option<String>,
    allow_quit: bool,
    _config_subscription: Subscription,
    _logs_subscription: Subscription,
    _worker_task: Task<()>,
}

impl HomeView {
    pub fn new(store: Entity<ConfigStore>, logs: Entity<LogStore>, cx: &mut Context<Self>) -> Self {
        let (config, config_revision, initial_address) = {
            let store = store.read(cx);
            (
                store.config().clone(),
                store.revision(),
                displayed_address(&store.connection()),
            )
        };
        let engine = Engine::new(config);
        let snapshot = engine.snapshot().clone();
        let worker = WorkerHandle::spawn(engine);
        let credential_clears = store.read(cx).credential_clears();
        let gateway_selection = store.read(cx).gateway_selection();
        let root_focus = cx.focus_handle();
        let sudo_focus = cx.focus_handle();
        let address_focus = cx.focus_handle();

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

                // The quit confirmation waits for a clean snapshot; its
                // timeout also needs the timer, not just new worker messages.
                let should_quit = this.advance_quit(cx);

                if prompt_opened && this.events.prompt.is_some() {
                    this.close_overlays();
                    window.focus(&this.sudo_focus, cx);
                } else if (prompt_closed && this.events.prompt.is_none())
                    || (!this.editing_enabled() && this.address.focus.is_focused(window))
                {
                    window.focus(&this.root_focus, cx);
                }
                if changed {
                    cx.notify();
                }
                if should_quit {
                    cx.quit();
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
            address: AddressField::new(initial_address, address_focus),
            menu_open: false,
            help_open: false,
            details_open: false,
            details_feedback: None,
            mode_modal_open: false,
            mode_modal_error: None,
            profile_popover_open: false,
            profile_popover_error: None,
            notification: None,
            notification_copied: false,
            clear_confirm: false,
            last_engine_error: None,
            quit_prompt: false,
            quit_pending: None,
            quit_error: None,
            allow_quit: false,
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
            EngineEvent::Error(message) | EngineEvent::SudoAuthFailed(message) => {
                Some(message.clone())
            }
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
        let prompt_owns_error = latest_error_event.as_deref().is_some_and(|message| {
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
            self.snapshot.error.as_deref(),
            latest_error_event.as_deref(),
            prompt_open,
            prompt_owns_error,
        ) {
            self.notification_copied = false;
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
        self.menu_open = false;
        self.help_open = false;
        self.details_open = false;
        self.details_feedback = None;
        self.mode_modal_open = false;
        self.mode_modal_error = None;
        self.profile_popover_open = false;
        self.profile_popover_error = None;
    }

    fn on_home_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.quit_prompt {
            self.stay(cx);
        } else if self.mode_modal_open {
            self.close_mode_modal(cx);
        } else if self.profile_popover_open {
            self.close_profile_popover(cx);
        } else if self.menu_open || self.help_open || self.details_open {
            self.close_overlays();
            cx.notify();
        }
    }

    fn state(&self) -> VpnState {
        self.snapshot.state
    }

    pub(crate) fn is_connected(&self) -> bool {
        self.state() == VpnState::Connected
    }

    pub(crate) fn logs(&self) -> Entity<LogStore> {
        self.logs.clone()
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let has_notice = self.store.read(cx).notice().is_some();
        let help_color = if has_notice || self.snapshot.error.is_some() {
            theme::warning()
        } else {
            theme::muted()
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            // Match the right-hand 60px group so the title stays centred.
            .child(
                div()
                    .w(px(60.0))
                    .flex()
                    .items_center()
                    .child(ui::icon_button(
                        "home-overflow",
                        "icons/ellipsis.svg",
                        self.menu_open,
                        cx.listener(|this, _, _, cx| {
                            let open = !this.menu_open;
                            this.close_overlays();
                            this.menu_open = open;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("portalis"),
            )
            .child(
                div()
                    .w(px(60.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .id("home-star-github")
                            .size(px(30.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::surface_raised()))
                            .child(ui::icon("icons/star.svg", 15.0, theme::muted().alpha(0.6)))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.open_url(GITHUB_REPO_URL);
                            })),
                    )
                    .child(
                        div()
                            .id("home-help")
                            .size(px(30.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .when(self.help_open, |this| this.bg(theme::surface_raised()))
                            .hover(|this| this.bg(theme::surface_raised()))
                            .child(ui::icon(
                                "icons/circle-help.svg",
                                16.0,
                                if self.help_open {
                                    theme::text()
                                } else {
                                    help_color
                                },
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let open = !this.help_open;
                                this.close_overlays();
                                this.help_open = open;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn status_orb(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.state();
        let action = self.primary_action();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let ring = if neutral {
            theme::border()
        } else {
            tone.alpha(0.32)
        };
        let hover_ring = if neutral {
            theme::accent_line()
        } else {
            tone.alpha(0.55)
        };
        let middle_ring = if neutral {
            theme::surface_raised()
        } else {
            tone.alpha(0.20)
        };
        let core_bg = if neutral {
            theme::bg()
        } else {
            tone.alpha(0.09)
        };
        let glow = if neutral {
            theme::shadow_soft()
        } else {
            tone.alpha(0.16)
        };

        div()
            .id("home-orb")
            .relative()
            .size(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(ring)
            .bg(if neutral {
                theme::bg()
            } else {
                tone.alpha(0.04)
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(10.0), glow).blur_radius(px(26.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
            .when(action.enabled, |this| {
                this.cursor_pointer()
                    .hover(move |this| this.border_color(hover_ring))
                    .on_click(cx.listener(Self::on_primary_click))
            })
            .child(
                div()
                    .size(px(110.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(middle_ring)
                    .bg(if neutral {
                        theme::surface()
                    } else {
                        tone.alpha(0.06)
                    })
                    .child(
                        div()
                            .size(px(78.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(ring)
                            .bg(core_bg)
                            .child(ui::icon("icons/power.svg", 27.0, tone)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(64.0))
                    .top(px(8.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral { theme::accent() } else { tone }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(25.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(103.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
    }

    fn state_title(&self) -> Div {
        let state = self.state();
        let color = if state.is_busy()
            || matches!(
                state,
                VpnState::Connected | VpnState::Error | VpnState::NoBackend
            ) {
            state_tone(state)
        } else {
            theme::text()
        };
        let vpn_password_prompt = self
            .events
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);

        div()
            .mt(px(14.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(state_title_label_for(
                state,
                self.snapshot.auth_cancelling,
                vpn_password_prompt,
            ))
    }

    fn server_block(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if self.state() == VpnState::Connected {
            return self.connected_server_card();
        }

        let editing = self.editing_enabled();
        let mode = self.store.read(cx).connection().mode;

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.mode_pill(mode, editing, cx)),
            )
            .child(self.address_card(mode, editing, window, cx))
            .when_some(self.address.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(13.0))
                        .text_color(theme::error())
                        .child(error),
                )
            })
    }

    fn connected_server_card(&self) -> Div {
        div()
            .w_full()
            .overflow_hidden()
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .child(
                div()
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .w(px(64.0))
                            .text_size(px(11.0))
                            .text_color(theme::muted())
                            .child("Gateway"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.live_gateway()),
                    ),
            )
            .child(
                div()
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(64.0))
                            .text_size(px(11.0))
                            .text_color(theme::muted())
                            .child("Server"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .child(server_label_for(&self.snapshot)),
                    ),
            )
    }

    fn gateway_label(&self) -> String {
        gateway_label_for(&self.snapshot)
    }

    fn live_gateway(&self) -> String {
        if self.snapshot.details.gateway.trim().is_empty() {
            self.gateway_label()
        } else {
            self.snapshot.details.gateway.clone()
        }
    }

    fn portal_display(&self) -> String {
        display_or(&self.snapshot.portal, "Not configured")
    }

    fn profile_display(&self) -> String {
        display_or(&self.snapshot.active_profile, "No profile")
    }

    fn backend_summary(&self) -> String {
        format!(
            "{} · {}",
            self.snapshot.backend_label,
            self.snapshot.preference.label()
        )
    }

    fn compact_backend_label(&self) -> &str {
        compact_backend_label_for(self.snapshot.installed, self.snapshot.backend_label)
    }

    fn primary_button(&self, cx: &mut Context<Self>) -> Div {
        let action = self.primary_action();
        let glyph = if matches!(action.command, Some(PrimaryCommand::CancelAuth))
            || (self.state() == VpnState::WaitingBrowser && self.snapshot.auth_cancelling)
        {
            "icons/x.svg"
        } else {
            "icons/power.svg"
        };
        let accent = action.enabled && matches!(action.command, Some(PrimaryCommand::Connect));
        let text_color = if !action.enabled {
            theme::muted().alpha(0.65)
        } else if accent {
            theme::white()
        } else {
            theme::text()
        };
        let background = if !action.enabled {
            theme::surface_raised()
        } else if accent {
            theme::accent()
        } else {
            theme::surface_raised()
        };
        let border_color = if !action.enabled {
            theme::border().alpha(0.6)
        } else if accent {
            theme::accent()
        } else {
            theme::border()
        };
        let hover_background = if accent {
            theme::accent_hover()
        } else {
            theme::border().alpha(0.55)
        };

        div().mt(px(10.0)).w_full().child(
            div()
                .id("home-primary")
                .h(px(44.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(border_color)
                .bg(background)
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(text_color)
                .when(action.enabled, |this| {
                    this.cursor_pointer()
                        .hover(move |this| this.bg(hover_background))
                        .on_click(cx.listener(Self::on_primary_click))
                })
                .child(ui::icon(glyph, 15.0, text_color))
                .child(action.label),
        )
    }

    fn overlay(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-dismiss")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme::bg().alpha(0.22))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_overlays();
                cx.notify();
            }))
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(14.0))
            .child(self.status_orb(cx))
            .child(self.state_title())
            .child(div().flex_1())
            .child(self.server_block(window, cx))
            .child(self.primary_button(cx))
            .child(self.footer(cx).mt(px(5.0)))
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlays_open =
            self.menu_open || self.help_open || self.details_open || self.profile_popover_open;
        let sudo_open = self.events.prompt.is_some();
        let sudo_modal = self.sudo_modal(window, cx);
        let notification = self.notification(cx);
        let quit_open = self.quit_prompt;

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_home_key))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .px(px(20.0))
                    .pt(px(14.0))
                    .pb(px(14.0))
                    .child(self.header(cx))
                    .child(self.body(window, cx)),
            )
            .when_some(notification, |this, notification| this.child(notification))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.menu_open, |this| this.child(self.overflow_menu(cx)))
            .when(self.help_open, |this| this.child(self.help_card(cx)))
            .when(self.profile_popover_open, |this| {
                this.child(self.profile_popover(cx))
            })
            .when(self.details_open, |this| this.child(self.details_sheet(cx)))
            .when(self.mode_modal_open, |this| this.child(self.mode_modal(cx)))
            .when(sudo_open, |this| this.child(sudo_modal))
            .when(quit_open, |this| this.child(self.quit_modal(cx)))
    }
}

fn compact_backend_label_for(installed: bool, backend_label: &str) -> &str {
    if !installed {
        "no backend"
    } else if backend_label.starts_with("gpclient") {
        "gpclient"
    } else if backend_label.starts_with("official") {
        "official"
    } else {
        "no backend"
    }
}

#[cfg(test)]
mod tests;
