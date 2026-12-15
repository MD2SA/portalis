//! Production Home window.
//!
//! The visual composition comes from the static prototype and the values come
//! from a live [`EngineSnapshot`]. A dedicated worker thread owns the engine and
//! receives commands over a channel; this view only holds a snapshot and the
//! worker handle, and drains updates on a short UI timer.

use std::time::{Duration, Instant};

use gp_tui::config::{normalize_server, ConnectMode, KnownGateway};
use gp_tui::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use gp_tui::model::VpnState;
use gpui::prelude::*;
use gpui::{
    div, px, BoxShadow, ClickEvent, ClipboardItem, Context, CursorStyle, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, MouseButton, Render, Stateful, Subscription, Task, TextRun, Window,
};

use crate::config::{ConfigStore, ConnectionDraft};
use crate::logs::{LogBuffer, LogLevel, LogStore};
use crate::theme;
use crate::ui;
use crate::worker::{WorkerHandle, WorkerMessage, WorkerUpdate};

/// How often the GUI drains finished engine work. The worker itself polls the
/// backend on the 2s active / 5s idle cadence; this timer only moves messages
/// across the thread boundary.
const WORKER_PUMP_INTERVAL: Duration = Duration::from_millis(100);
/// How long "Disconnect and quit" waits for the worker to report a clean
/// shutdown before returning to the confirmation instead of dropping a tunnel.
const QUIT_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// Home's editable address card is as wide as the 360px window content.
const ADDRESS_CARD_WIDTH: f32 = 320.0;
const ADDRESS_CARD_HEIGHT: f32 = 44.0;
const ADDRESS_FIELD_TEXT_SIZE: f32 = 12.5;
const ADDRESS_FIELD_PAD_X: f32 = 12.0;
const ADDRESS_FIELD_ICON_SIZE: f32 = 15.0;
const ADDRESS_FIELD_GAP: f32 = 9.0;
const ADDRESS_CARET_WIDTH: f32 = 1.5;
const ADDRESS_SCROLL_PAD: f32 = 2.0;
const ADDRESS_PLACEHOLDER: &str = "vpn.example.com";
/// Maximum number of recent buffered engine log lines copied in an error report.
const ERROR_REPORT_LOG_LINES: usize = 30;
/// Public repository, opened from the discreet star action.
const GITHUB_REPO_URL: &str = "https://github.com/MD2SA/gp-arch";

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

/// Pure state -> primary action mapping, kept separate for tests and so the
/// click handler can never act on a stale label.
///
/// `has_child` comes from [`EngineSnapshot::has_child`]. A tracked tunnel child
/// outlives a visible `Error` or stale `Disconnected` state, so it must still
/// offer Disconnect instead of starting a second Connect. `auth_cancelling`
/// disables the button while a requested sign-in cancellation is winding down.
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
        // Connecting is cancellable, before any generic tracked-child branch.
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

/// Address shown in Home's editable card for the current mode.
fn displayed_address(draft: &ConnectionDraft) -> String {
    match draft.mode {
        ConnectMode::Portal => draft.portal.clone(),
        ConnectMode::Gateway => {
            if draft.gateway.trim().is_empty() {
                draft.portal.clone()
            } else {
                draft.gateway.clone()
            }
        }
    }
}

/// Whether the typed address differs from the normalized store value.
fn address_is_dirty(typed: &str, stored: &str) -> bool {
    normalize_server(typed) != normalize_server(stored)
}

fn empty_address_message(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal cannot be empty. Enter a portal host.",
        ConnectMode::Gateway => "Gateway cannot be empty. Enter a gateway host.",
    }
}

/// Horizontal pixel offset for a single-line field so the caret stays visible.
fn scroll_offset_for_caret(caret_x: f32, text_width: f32, viewport_width: f32) -> f32 {
    let viewport = viewport_width.max(1.0);
    if text_width + ADDRESS_CARET_WIDTH <= viewport {
        return 0.0;
    }

    let max_offset = (text_width + ADDRESS_CARET_WIDTH + ADDRESS_SCROLL_PAD - viewport).max(0.0);
    let centred = caret_x + ADDRESS_CARET_WIDTH * 0.5 - viewport * 0.5;
    centred.clamp(0.0, max_offset)
}

/// Single-line editable address field backed by a byte cursor and focus handle.
struct AddressField {
    value: String,
    cursor: usize,
    focus: FocusHandle,
    /// Store-derived displayed address at the last config sync.
    synced: String,
    error: Option<String>,
}

impl AddressField {
    fn new(value: String, focus: FocusHandle) -> Self {
        let cursor = value.len();
        Self {
            synced: value.clone(),
            value,
            cursor,
            focus,
            error: None,
        }
    }

    fn sync(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value.clone();
        self.synced = value;
        self.error = None;
    }

    fn is_dirty(&self) -> bool {
        address_is_dirty(&self.value, &self.synced)
    }

    fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if text.is_empty() {
            return;
        }
        self.cursor = self.cursor.min(self.value.len());
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    fn backspace(&mut self) {
        self.cursor = self.cursor.min(self.value.len());
        if self.cursor == 0 {
            return;
        }
        let start = self.previous_boundary(self.cursor);
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    fn delete(&mut self) {
        self.cursor = self.cursor.min(self.value.len());
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return;
        }
        self.value.replace_range(self.cursor..end, "");
    }

    fn move_left(&mut self) {
        self.cursor = self.previous_boundary(self.cursor);
    }

    fn move_right(&mut self) {
        self.cursor = self.next_boundary(self.cursor);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[..offset]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[offset..]
            .chars()
            .next()
            .map(|ch| offset + ch.len_utf8())
            .unwrap_or(self.value.len())
    }
}

/// Whether closing the Home window may leave a tunnel (or a connection
/// operation that owns a child process) behind.
pub fn quit_needs_confirmation(state: VpnState, has_child: bool) -> bool {
    has_child || state.is_active()
}

/// The open sudo prompt. `password` only lives here until Submit moves it into
/// the worker command channel; it is never logged or copied into the snapshot.
///
/// Deliberately not `Debug`: a derived formatter would print the password.
#[derive(PartialEq, Eq)]
pub struct SudoPrompt {
    pub purpose: SudoPurpose,
    pub password: String,
    pub busy: bool,
    pub error: Option<String>,
}

impl SudoPrompt {
    fn new(purpose: SudoPurpose) -> Self {
        Self {
            purpose,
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

/// Compact, dismissible failure notice shown over Home content instead of
/// taking permanent layout height inline.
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

/// Reconcile the floating failure notification with one worker update.
///
/// New `EngineEvent::Error` text always shows (or replaces) the notice. Polls
/// that repeat the same `snapshot.error` do not reopen a dismissed notice, and
/// a cleared error resets the tracker so a later failure shows again. Sudo
/// failures stay in the prompt modal instead of surfacing as a toast.
fn reconcile_notification(
    notification: &mut Option<HomeNotification>,
    last_error: &mut Option<String>,
    state: VpnState,
    snapshot_error: Option<&str>,
    error_event: Option<&str>,
    prompt_open: bool,
    prompt_owns_error: bool,
) -> bool {
    let mut replaced = false;
    if let Some(message) = error_event {
        if prompt_owns_error {
            // The sudo modal shows this error itself; remember it so closing
            // the prompt cannot surface the same lockout as a stale toast.
            *last_error = Some(snapshot_error.unwrap_or(message).to_string());
        } else {
            *notification = Some(HomeNotification::from_error(state, message));
            *last_error = Some(message.to_string());
            replaced = true;
        }
    }

    match snapshot_error {
        Some(error) => {
            if last_error.as_deref() != Some(error) {
                if prompt_open {
                    *last_error = Some(error.to_string());
                } else {
                    *notification = Some(HomeNotification::from_error(state, error));
                    *last_error = Some(error.to_string());
                    replaced = true;
                }
            }
        }
        None if error_event.is_none() => {
            // Error cleared: drop any stale notice and allow a future failure
            // with the same text to notify again.
            if notification.is_some() {
                replaced = true;
            }
            *notification = None;
            *last_error = None;
        }
        None => {}
    }

    replaced
}

/// Reducer for engine events that do not belong in the immutable snapshot:
/// the sudo prompt. Every engine log line and local status transition is
/// appended to the shared [`LogBuffer`] so Home Details and the Logs window
/// always render the same history.
#[derive(Default)]
pub struct HomeEvents {
    pub prompt: Option<SudoPrompt>,
}

impl HomeEvents {
    /// Apply a worker update and report whether the sudo prompt appeared or
    /// disappeared because of it.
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
            EngineEvent::Connected => {
                self.prompt = None;
                logs.push_now("Tunnel connected");
            }
            EngineEvent::Disconnected => {
                self.prompt = None;
                logs.push_now("Disconnected");
            }
            EngineEvent::Error(message) => {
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
                if *state != VpnState::WaitingSudo {
                    self.prompt = None;
                }
                // Every transition is recorded so the Logs window shows the
                // engine timeline next to the backend's own output.
                logs.push_engine_now(LogLevel::Info, format!("State → {}", state.label()));
            }
        }
    }

    /// A poll can report `WaitingSudo` without a fresh event (for example when
    /// the GUI starts while the TUI is already waiting). Use the worker's
    /// `sudo_purpose` to open the prompt in that case.
    fn sync_prompt(&mut self, state: VpnState, sudo_purpose: Option<SudoPurpose>) {
        if state != VpnState::WaitingSudo {
            self.prompt = None;
            return;
        }
        match (&mut self.prompt, sudo_purpose) {
            (Some(prompt), Some(purpose)) => prompt.purpose = purpose,
            (None, Some(purpose)) => self.prompt = Some(SudoPrompt::new(purpose)),
            _ => {}
        }
    }
}

/// Progress of "Disconnect and quit": the worker was asked to cancel or
/// disconnect and Home waits for a snapshot with no tracked child.
#[derive(Debug, Clone, Copy)]
struct QuitPending {
    started: Instant,
    cancel_sent: bool,
    disconnect_sent: bool,
}

impl QuitPending {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            cancel_sent: false,
            disconnect_sent: false,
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

fn mode_label(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    }
}

fn mode_icon(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "icons/globe.svg",
        ConnectMode::Gateway => "icons/server.svg",
    }
}

fn display_or(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

/// Gateway as the TUI resolves it: the profile gateway, falling back to the
/// portal host in direct-gateway mode.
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

/// Build the plain-text report copied by the Home **Copy error** actions.
///
/// Includes the untruncated failure, the connection context shown in
/// Connection Details and the tail of the shared engine log so the report can
/// be pasted into an issue or chat. Only uses [`EngineSnapshot`] and log text:
/// no config secrets or sudo prompt content are reachable from here.
fn format_error_report(snapshot: &EngineSnapshot, logs: &str) -> String {
    let error = snapshot.error.as_deref().unwrap_or("No error recorded");

    let mut report = String::new();
    report.push_str(&format!(
        "gp-tui v{} connection error report\n",
        gp_tui::VERSION
    ));
    report.push_str(&format!(
        "Platform: {}/{}\n\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    report.push_str(&format!("Error: {error}\n\n"));
    report.push_str(&format_report_context(snapshot));
    report.push_str("\n--- Recent engine log ---\n");

    let lines: Vec<&str> = logs
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        report.push_str("No engine events buffered\n");
    } else {
        let start = lines.len().saturating_sub(ERROR_REPORT_LOG_LINES);
        for line in &lines[start..] {
            report.push_str(line);
            report.push('\n');
        }
    }

    report
}

/// Connection context shared by the **Copy error** report and the Logs
/// export header: state, profile, endpoints, backend and live tunnel fields.
/// Only reads [`EngineSnapshot`], so no config secrets are reachable.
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

/// Discreet remaining-session label for Connection Details.
fn session_expiry_text(snapshot: &EngineSnapshot) -> String {
    match snapshot.session_expires_at {
        Some(at) => match at.duration_since(std::time::SystemTime::now()) {
            Ok(left) => format!("{} left", gp_tui::session::format_remaining(left)),
            Err(_) => "Expired".to_string(),
        },
        None if snapshot.state == VpnState::Connected => "Lifetime not reported".to_string(),
        None => "—".to_string(),
    }
}

fn details_row(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .py(px(2.0))
        .child(
            div()
                .w(px(78.0))
                .flex_none()
                .text_size(px(9.5))
                .line_height(px(14.0))
                .text_color(theme::muted())
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(10.5))
                .line_height(px(14.0))
                .text_color(theme::text())
                .child(value),
        )
}

fn details_section(title: &'static str, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::muted())
                .child(title),
        )
        .child(
            div()
                .rounded(px(8.0))
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg())
                .p(px(9.0))
                .child(body),
        )
}

mod desktop_glue;

pub struct HomeView {
    /// Notification decisions and whether the latest stop was the user's.
    notices: crate::desktop::notify::NoticeTracker,
    user_stop: bool,
    /// The same store Settings saves through.
    store: Entity<ConfigStore>,
    /// Bounded history shared with the standalone Logs window.
    logs: Entity<LogStore>,
    /// Store revision currently loaded into the worker.
    config_revision: u64,
    credential_clears: u64,
    worker: WorkerHandle,
    snapshot: EngineSnapshot,
    events: HomeEvents,
    root_focus: FocusHandle,
    sudo_focus: FocusHandle,
    address: AddressField,
    menu_open: bool,
    help_open: bool,
    /// Full connection/error/log sheet.
    details_open: bool,
    details_feedback: Option<String>,
    mode_modal_open: bool,
    mode_modal_error: Option<String>,
    profile_popover_open: bool,
    profile_popover_error: Option<String>,
    /// Floating failure notice triggered by engine errors.
    notification: Option<HomeNotification>,
    /// Whether the current floating notice's Copy error action was used, so
    /// its label can confirm the copy until the notice changes or is dismissed.
    notification_copied: bool,
    /// "Clear credentials & retry" waits for a second, explicit click.
    clear_confirm: bool,
    /// Last engine error already accounted for, to avoid reopening a dismissed
    /// notice on every poll of the same persistent error.
    last_engine_error: Option<String>,
    /// Close guard state: the platform close hook or menu Quit opens this
    /// overlay, then either waits for Disconnect or quits immediately.
    quit_prompt: bool,
    quit_pending: Option<QuitPending>,
    quit_error: Option<String>,
    allow_quit: bool,
    /// Dropping the subscription stops config updates to the worker.
    _config_subscription: Subscription,
    /// Repaint the open details sheet when another window clears or appends to
    /// the shared log.
    _logs_subscription: Subscription,
    /// Dropping the task stops the UI timer; dropping the view drops the
    /// worker handle, which asks the engine to stop without freezing teardown.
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
        // `Engine::new` only detects the backend on PATH; the worker runs the
        // first real `client::snapshot` poll on its own thread.
        let engine = Engine::new(config);
        let snapshot = engine.snapshot().clone();
        let worker = WorkerHandle::spawn(engine);
        let credential_clears = store.read(cx).credential_clears();
        let root_focus = cx.focus_handle();
        let sudo_focus = cx.focus_handle();
        let address_focus = cx.focus_handle();

        // Settings writes notify this entity. Only a new revision touches the
        // worker, so unrelated repaints cannot reset a live connection.
        let config_subscription = cx.observe(&store, |this, store, cx| {
            let clears = store.read(cx).credential_clears();
            if clears != this.credential_clears {
                this.credential_clears = clears;
                this.user_stop = true;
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
            user_stop: false,
            store,
            logs,
            config_revision,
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

    /// Push a new store revision to the worker; the returned update refreshes
    /// the visible profile, portal, gateway and backend.
    fn apply_config(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        let (revision, config, draft) = {
            let store = store.read(cx);
            (store.revision(), store.config().clone(), store.connection())
        };
        if revision == self.config_revision {
            return;
        }
        self.config_revision = revision;
        self.address.sync(displayed_address(&draft));
        self.worker.replace_config(config);
        cx.notify();
    }

    fn sync_address_from_store(&mut self, cx: &mut Context<Self>) {
        let address = displayed_address(&self.store.read(cx).connection());
        self.address.sync(address);
    }

    /// The server card is editable only when no connection operation is live.
    fn editing_enabled(&self) -> bool {
        !self.state().is_active() && !self.snapshot.has_child
    }

    /// Commit the Home address edit into the shared store (detaching a saved
    /// profile into No profile) and push the new config to the worker first.
    ///
    /// Untouched text (including a fresh empty address) is not validated here:
    /// a first-run No profile can open the mode/profile pickers before typing a
    /// host. Editing the field to an empty value does show inline validation.
    fn commit_address(&mut self, cx: &mut Context<Self>) -> bool {
        let draft = self.store.read(cx).connection();
        if self.address.value == self.address.synced {
            self.address.error = None;
            cx.notify();
            return true;
        }

        let normalized = normalize_server(&self.address.value);
        if normalized.is_empty() {
            self.address.error = Some(empty_address_message(draft.mode).to_string());
            cx.notify();
            return false;
        }

        // Only cosmetic differences (scheme, spaces, trailing slash): snap the
        // field back to the canonical store value without writing or detaching.
        if !self.address.is_dirty() {
            let synced = self.address.synced.clone();
            self.address.value = synced;
            self.address.cursor = self.address.value.len();
            self.address.error = None;
            cx.notify();
            return true;
        }

        let mut next = draft;
        match next.mode {
            ConnectMode::Portal => next.portal = normalized,
            ConnectMode::Gateway => next.gateway = normalized,
        }
        let result = self.store.update(cx, |store, cx| {
            let result = store.save_home_connection(&next);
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
                true
            }
            Err(error) => {
                self.address.error = Some(error);
                cx.notify();
                false
            }
        }
    }

    /// Connect must not send an empty target even when the address field was
    /// never touched (for example a fresh No profile).
    fn validate_connect_address(&mut self, cx: &mut Context<Self>) -> bool {
        let draft = self.store.read(cx).connection();
        let portal = normalize_server(&draft.portal);
        let gateway = normalize_server(&draft.gateway);
        let missing = match draft.mode {
            ConnectMode::Portal => portal.is_empty(),
            ConnectMode::Gateway => portal.is_empty() && gateway.is_empty(),
        };
        if missing {
            self.address.error = Some(empty_address_message(draft.mode).to_string());
            cx.notify();
            false
        } else {
            true
        }
    }

    fn on_address_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() {
            return;
        }
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.address.insert(&text);
                    self.address.error = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }

        if keystroke.modifiers.alt {
            return;
        }

        match keystroke.key.as_str() {
            "escape" => {
                if self.quit_prompt
                    || self.mode_modal_open
                    || self.profile_popover_open
                    || self.menu_open
                    || self.help_open
                    || self.details_open
                {
                    // Let the root Escape handler close the active overlay.
                    return;
                }
                self.sync_address_from_store(cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.commit_address(cx);
                cx.stop_propagation();
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                let input = &mut self.address;
                match keystroke.key.as_str() {
                    "backspace" => input.backspace(),
                    "delete" => input.delete(),
                    "left" => input.move_left(),
                    "right" => input.move_right(),
                    "home" => input.cursor = 0,
                    "end" => input.cursor = input.value.len(),
                    _ => {}
                }
                input.error = None;
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                self.address.insert(text);
                self.address.error = None;
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    /// Merge one engine update into the view state and append its log lines and
    /// local notices to the shared buffer.
    fn apply_update(&mut self, update: WorkerUpdate, cx: &mut Context<Self>) -> PromptChange {
        let WorkerUpdate {
            snapshot,
            sudo_purpose,
            events,
        } = update;
        let latest_error_event = events.iter().rev().find_map(|event| match event {
            EngineEvent::Error(message) => Some(message.clone()),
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

    /// Persist gateways the backend reported so Settings can offer them in the
    /// gateway picker. Only writes when a gateway is new for this connection.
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

    /// Save the ad-hoc "No profile" connection as a new saved profile named
    /// after its host. It can be renamed in Manage profiles.
    fn save_no_profile_as_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit_address(cx) {
            return;
        }
        let result = self.store.update(cx, |store, cx| {
            let name = store.config().suggested_profile_name();
            let result = store.save_manual_as_profile(&name);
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
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
            }
            Err(error) => self.profile_popover_error = Some(error),
        }
        cx.notify();
    }

    /// Send the action behind the primary button; the enabled flag and command
    /// both come from [`primary_action`] so the label and action cannot drift.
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
                self.user_stop = false;
                self.notices.reset_failure();
                self.worker.connect();
                window.focus(&self.root_focus, cx);
            }
            Some(PrimaryCommand::Disconnect) => {
                self.user_stop = true;
                self.worker.disconnect();
                window.focus(&self.root_focus, cx);
            }
            Some(PrimaryCommand::CancelAuth) => {
                self.user_stop = true;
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

    /// Open the full details sheet from the notification or the overflow menu.
    fn open_details(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();
        self.details_open = true;
        self.details_feedback = None;
        cx.notify();
    }

    /// Quit action shared by the overflow menu and the platform close hook.
    /// If a tunnel is active, show the confirmation instead of dropping it.
    fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();

        if self.allow_quit || !quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.allow_quit = true;
            cx.quit();
            return;
        }
        self.quit_prompt = true;
        self.quit_pending = None;
        self.quit_error = None;
        cx.notify();
    }

    /// Platform close hook: returning `false` keeps Home open with the
    /// confirmation overlay.
    pub(crate) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.allow_quit || crate::desktop::keep_in_tray(cx) {
            // Keep-in-tray: closing only hides the window.
            return true;
        }
        if self.quit_prompt {
            // A second close request must not reset an in-flight disconnect.
            return false;
        }
        if quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.close_overlays();
            self.quit_prompt = true;
            self.quit_pending = None;
            self.quit_error = None;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn begin_disconnect_and_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = Some(QuitPending::new());
        self.quit_error = None;
        let should_quit = self.advance_quit(cx);
        cx.notify();
        if should_quit {
            cx.quit();
        }
    }

    fn quit_anyway(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = None;
        self.quit_prompt = false;
        self.allow_quit = true;
        cx.quit();
    }

    fn stay(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = None;
        self.quit_prompt = false;
        self.quit_error = None;
        cx.notify();
    }

    /// Drive "Disconnect and quit" from the engine snapshots. It cancels an
    /// in-flight sign-in or sudo prompt first and asks for a real disconnect
    /// once a tunnel exists. Returns `true` only after the worker reports that
    /// no child is tracked. A timeout returns to the three-way choice so the
    /// user can explicitly choose "Quit anyway" or stay.
    fn advance_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.quit_pending.is_none() {
            return false;
        }
        if self.events.prompt.is_some() {
            // Disconnect needs credentials; let the sudo modal take over and
            // ask the user to quit again afterwards.
            self.quit_pending = None;
            self.quit_prompt = false;
            self.logs.update(cx, |store, cx| {
                store.mutate(cx, |logs| {
                    logs.push_now("Disconnect needs sudo; finish the prompt, then quit");
                });
            });
            cx.notify();
            return false;
        }

        let state = self.snapshot.state;
        let has_child = self.snapshot.has_child;
        if !state.is_active() && !has_child {
            self.quit_pending = None;
            self.allow_quit = true;
            return true;
        }

        let Some(pending) = self.quit_pending.as_ref() else {
            return false;
        };
        if pending.started.elapsed() >= QUIT_DISCONNECT_TIMEOUT {
            self.quit_pending = None;
            self.quit_error = Some(
                "The tunnel did not report Disconnected in time. Stay to keep trying, or quit anyway."
                    .to_string(),
            );
            cx.notify();
            return false;
        }

        let mut cancel = false;
        let mut disconnect = false;
        if let Some(pending) = self.quit_pending.as_mut() {
            if matches!(
                state,
                VpnState::WaitingBrowser | VpnState::WaitingSudo | VpnState::Connecting
            ) {
                if !pending.cancel_sent {
                    pending.cancel_sent = true;
                    cancel = true;
                }
            } else if (state == VpnState::Connected || has_child) && !pending.disconnect_sent {
                pending.disconnect_sent = true;
                disconnect = true;
            }
        }
        if cancel {
            self.worker.cancel_auth();
        }
        if disconnect {
            self.worker.disconnect();
        }
        false
    }

    fn copy_error(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.error.is_none() {
            return;
        }
        let logs = self.logs.read(cx).text();
        let report = gp_tui::redact::redact(&format_error_report(&self.snapshot, &logs));
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.details_feedback = Some("Error report copied to clipboard".to_string());
        if self.notification.is_some() && !self.details_open {
            self.notification_copied = true;
        }
        cx.notify();
    }

    fn action_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        action: fn(&mut HomeView, &mut Context<HomeView>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .text_size(px(9.5))
            .text_color(if enabled {
                theme::text()
            } else {
                theme::muted().alpha(0.5)
            })
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(label)
    }

    /// Retry / Extend session / Clear credentials & retry (confirmed) /
    /// pending reconnect status with Stop.
    fn recovery_actions(&self, cx: &mut Context<Self>) -> Div {
        let state = self.state();
        let idle = !state.is_busy() && self.snapshot.installed;
        let mut status = "No reconnect pending".to_string();
        if let Some(reconnect) = self.snapshot.reconnect {
            status = match reconnect.at {
                Some(at) => format!(
                    "{} in {}s (attempt {}/{})",
                    reconnect.reason.label(),
                    at.saturating_duration_since(Instant::now()).as_secs(),
                    reconnect.attempt,
                    reconnect.max_attempts
                ),
                None => format!("{} after disconnect", reconnect.reason.label()),
            };
        }
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(Self::action_button(
                "recovery-retry",
                "Retry",
                idle,
                |this, _| {
                    this.user_stop = true;
                    this.worker.retry();
                },
                cx,
            ));
        if state == VpnState::Connected {
            row = row.child(Self::action_button(
                "recovery-extend",
                "Re-authenticate (reconnects)",
                true,
                |this, _| {
                    this.user_stop = true;
                    this.worker.extend_session();
                },
                cx,
            ));
        }
        if self.snapshot.can_clear_credentials {
            row = if self.clear_confirm {
                row.child(Self::action_button(
                    "recovery-clear-confirm",
                    "Confirm: delete cached sign-in",
                    idle,
                    |this, cx| {
                        this.clear_confirm = false;
                        this.user_stop = true;
                        this.worker.clear_credentials(true);
                        cx.notify();
                    },
                    cx,
                ))
                .child(Self::action_button(
                    "recovery-clear-cancel",
                    "Keep",
                    true,
                    |this, cx| {
                        this.clear_confirm = false;
                        cx.notify();
                    },
                    cx,
                ))
            } else {
                row.child(Self::action_button(
                    "recovery-clear",
                    "Clear credentials & retry",
                    idle,
                    |this, cx| {
                        this.clear_confirm = true;
                        cx.notify();
                    },
                    cx,
                ))
            };
        }
        let live = self.snapshot.details.gateway.trim().to_string();
        let gateways: Vec<_> = if self.snapshot.can_switch_gateway && idle {
            self.snapshot
                .known_gateways
                .iter()
                .filter(|gateway| gateway.host != live && gateway.name != live)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let switch =
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.0))
                .children(gateways.into_iter().enumerate().map(|(index, gateway)| {
                    let host = gateway.host.clone();
                    div()
                        .id(gpui::ElementId::named_usize("recovery-gateway", index))
                        .h(px(24.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::surface_raised())
                        .text_size(px(9.5))
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.border_color(theme::accent_line()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.user_stop = true;
                            this.worker.switch_gateway(host.clone());
                            cx.notify();
                        }))
                        .child(format!("Switch to {}", gateway.name))
                }));
        if self.snapshot.reconnect.is_some() {
            row = row.child(Self::action_button(
                "recovery-stop",
                "Stop reconnect",
                true,
                |this, _| this.worker.cancel_reconnect(),
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(status),
            )
            .child(row)
            .child(switch)
    }

    fn copy_logs(&mut self, cx: &mut Context<Self>) {
        let logs = self.logs.read(cx).text();
        if logs.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(gp_tui::redact::redact(&logs)));
        self.details_feedback = Some("Logs copied to clipboard".to_string());
        cx.notify();
    }

    fn copy_button(
        id: &'static str,
        label: &'static str,
        height: f32,
        enabled: bool,
        action: fn(&mut HomeView, &mut Context<HomeView>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tone = if enabled {
            theme::text()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id(id)
            .h(px(height))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(tone)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(ui::icon("icons/copy.svg", 11.0, tone))
            .child(label)
    }

    /// Full details sheet: untruncated error, live tunnel fields and the
    /// bounded engine log, all inside one scrollable card.
    fn details_sheet(&self, cx: &mut Context<Self>) -> Div {
        let error = self.snapshot.error.clone();
        let has_error = error.is_some();
        let (logs, has_logs) = {
            let store = self.logs.read(cx);
            (store.text(), !store.is_empty())
        };
        let feedback = self.details_feedback.clone();
        let state = self.state();
        let tone = if state == VpnState::Error {
            theme::error()
        } else {
            theme::warning()
        };

        let tunnel = div()
            .flex()
            .flex_col()
            .child(details_row("State", state.label().to_string()))
            .child(details_row("Backend", self.backend_summary()))
            .child(details_row("Profile", self.profile_display()))
            .child(details_row(
                "Mode",
                mode_label(self.snapshot.mode).to_string(),
            ))
            .child(details_row("Portal", self.portal_display()))
            .child(details_row("Gateway", self.gateway_label()))
            .child(details_row(
                "Live gateway",
                display_or(&self.snapshot.details.gateway, "—"),
            ))
            .child(details_row(
                "Gateway IP",
                display_or(&self.snapshot.details.gateway_ip, "—"),
            ))
            .child(details_row(
                "IP",
                display_or(&self.snapshot.details.ip, "—"),
            ))
            .child(details_row(
                "Protocol",
                display_or(&self.snapshot.details.protocol, "—"),
            ))
            .child(details_row(
                "Active for",
                display_or(&self.snapshot.details.uptime, "—"),
            ))
            .child(details_row("Session", session_expiry_text(&self.snapshot)))
            .child(details_row(
                "Tracked tunnel",
                if self.snapshot.has_child {
                    "Yes · a child process is still tracked".to_string()
                } else {
                    "No".to_string()
                },
            ));

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w(px(332.0))
                    .h(px(462.0))
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .child(
                        div()
                            .h(px(44.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .border_b_1()
                            .border_color(theme::divider())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Connection details"),
                            )
                            .child(Self::copy_button(
                                "details-copy-error",
                                "Copy error",
                                24.0,
                                has_error,
                                HomeView::copy_error,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("details-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.details_open = false;
                                        this.details_feedback = None;
                                        cx.notify();
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .when_some(feedback, |this, feedback| {
                        this.child(
                            div()
                                .px(px(14.0))
                                .py(px(7.0))
                                .border_b_1()
                                .border_color(theme::divider())
                                .bg(theme::success_soft())
                                .text_size(px(9.5))
                                .text_color(theme::success())
                                .child(feedback),
                        )
                    })
                    .child(
                        div()
                            .id("details-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_y_scroll()
                            .scrollbar_width(px(6.0))
                            .p(px(12.0))
                            .flex()
                            .flex_col()
                            .gap(px(11.0))
                            .child(details_section(
                                "Error",
                                div()
                                    .text_size(px(10.0))
                                    .line_height(px(15.0))
                                    .text_color(if has_error { tone } else { theme::muted() })
                                    .child(
                                        error
                                            .clone()
                                            .unwrap_or_else(|| "No error recorded".to_string()),
                                    ),
                            ))
                            .child(details_section("Recovery", self.recovery_actions(cx)))
                            .child(details_section("Tunnel", tunnel))
                            .child(details_section(
                                "Engine log",
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .line_height(px(13.0))
                                            .text_color(if has_logs {
                                                theme::text()
                                            } else {
                                                theme::muted()
                                            })
                                            .child(if has_logs {
                                                logs
                                            } else {
                                                "No engine events buffered yet".to_string()
                                            }),
                                    )
                                    .child(Self::copy_button(
                                        "details-copy-logs",
                                        "Copy logs",
                                        26.0,
                                        has_logs,
                                        HomeView::copy_logs,
                                        cx,
                                    )),
                            )),
                    )
                    .child(
                        div()
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_t_1()
                            .border_color(theme::divider())
                            .text_size(px(9.0))
                            .text_color(theme::muted())
                            .child("Scroll for the full log")
                            .child("Esc closes"),
                    ),
            )
    }

    /// Narrow three-way quit confirmation. It is a sibling overlay so it wins
    /// over the sudo prompt; choosing Disconnect first lets that prompt finish.
    fn quit_modal(&self, cx: &mut Context<Self>) -> Div {
        let pending = self.quit_pending.is_some();
        let state = self.state();
        let has_child = self.snapshot.has_child;
        let body = if pending {
            "Waiting for the worker to report Disconnected…".to_string()
        } else if has_child {
            format!(
                "The connection is {} and a tunnel process is still tracked. Quitting now will drop it.",
                state.label()
            )
        } else {
            format!(
                "The connection is {}. Quitting now will drop the tunnel.",
                state.label()
            )
        };

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.72))
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w(px(312.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(11.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::warning().alpha(0.30))
                                    .bg(theme::warning_soft())
                                    .child(ui::icon("icons/power.svg", 15.0, theme::warning())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .child("Quit while connected?"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(theme::muted())
                                            .child("The tunnel is still active"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .text_color(theme::muted())
                            .child(body),
                    )
                    .when_some(self.quit_error.clone(), |this, error| {
                        this.child(
                            div()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(theme::error().alpha(0.30))
                                .bg(theme::error_soft())
                                .p(px(8.0))
                                .text_size(px(9.5))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .id("quit-disconnect")
                            .h(px(38.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(if pending {
                                theme::surface_raised()
                            } else {
                                theme::accent()
                            })
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if pending {
                                theme::muted().alpha(0.65)
                            } else {
                                theme::white()
                            })
                            .when(!pending, |this| {
                                this.cursor_pointer()
                                    .hover(|this| this.bg(theme::accent_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.begin_disconnect_and_quit(cx);
                                    }))
                            })
                            .child(if pending {
                                "Disconnecting…"
                            } else {
                                "Disconnect and quit"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("quit-anyway")
                                    .flex_1()
                                    .h(px(34.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::warning())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::warning_soft()))
                                    .on_click(cx.listener(|this, _, _, cx| this.quit_anyway(cx)))
                                    .child("Quit anyway"),
                            )
                            .child(
                                div()
                                    .id("quit-stay")
                                    .flex_1()
                                    .h(px(34.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::border().alpha(0.55)))
                                    .on_click(cx.listener(|this, _, _, cx| this.stay(cx)))
                                    .child("Stay"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Disconnect waits for the tunnel to stop"),
                    ),
            )
    }

    fn submit_sudo(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.events.prompt.as_mut() else {
            return;
        };
        if prompt.busy {
            return;
        }
        if prompt.password.is_empty() {
            prompt.error = Some("password cannot be empty".to_string());
            cx.notify();
            return;
        }

        // Move the buffer into the worker: no clone, and the engine zeroes the
        // bytes after `sudo -S -v` finishes.
        let password = std::mem::take(&mut prompt.password);
        prompt.busy = true;
        prompt.error = None;
        self.worker.submit_sudo(password.into_bytes());
        cx.notify();
    }

    fn cancel_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.events.prompt.take().is_some() {
            self.worker.cancel_auth();
        }
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn on_sudo_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return;
        };
        // Once `sudo -S -v` owns the buffer, ignore further typing and editing
        // until the worker resolves the prompt.
        if prompt.busy {
            return;
        }

        let command = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if command {
            if event.keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let printable: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if !printable.is_empty() {
                        if let Some(prompt) = self.events.prompt.as_mut() {
                            prompt.password.push_str(&printable);
                        }
                        cx.notify();
                    }
                }
                cx.stop_propagation();
            }
            return;
        }

        match event.keystroke.key.as_str() {
            "escape" => self.cancel_sudo(window, cx),
            "enter" => self.submit_sudo(cx),
            "backspace" => {
                if let Some(prompt) = self.events.prompt.as_mut() {
                    prompt.password.pop();
                    cx.notify();
                }
            }
            _ => {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.alt || modifiers.function {
                    return;
                }
                let Some(text) = event.keystroke.key_char.as_deref() else {
                    return;
                };
                let printable: String = text.chars().filter(|ch| !ch.is_control()).collect();
                if printable.is_empty() {
                    return;
                }
                if let Some(prompt) = self.events.prompt.as_mut() {
                    prompt.password.push_str(&printable);
                }
                cx.notify();
            }
        }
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

    fn close_mode_modal(&mut self, cx: &mut Context<Self>) {
        self.mode_modal_open = false;
        self.mode_modal_error = None;
        cx.notify();
    }

    fn close_profile_popover(&mut self, cx: &mut Context<Self>) {
        self.profile_popover_open = false;
        self.profile_popover_error = None;
        cx.notify();
    }

    fn commit_dirty_non_empty_address(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.address.is_dirty()
            && !normalize_server(&self.address.value).is_empty()
            && !self.commit_address(cx)
        {
            window.focus(&self.address.focus, cx);
            return false;
        }
        true
    }

    fn open_mode_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() || !self.commit_dirty_non_empty_address(window, cx) {
            return;
        }
        self.close_overlays();
        self.mode_modal_open = true;
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn open_profile_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() {
            return;
        }
        if self.profile_popover_open {
            self.close_profile_popover(cx);
            return;
        }
        if !self.commit_dirty_non_empty_address(window, cx) {
            return;
        }
        self.close_overlays();
        self.profile_popover_open = true;
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn select_home_mode(&mut self, mode: ConnectMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.read(cx).connection().mode == mode {
            self.mode_modal_open = false;
            self.mode_modal_error = None;
            window.focus(&self.root_focus, cx);
            cx.notify();
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.set_home_mode(mode);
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
                self.mode_modal_open = false;
                self.mode_modal_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
            }
            Err(error) => {
                self.mode_modal_error = Some(error);
                cx.notify();
            }
        }
    }

    fn select_home_profile(
        &mut self,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = name {
            let already_active = {
                let store = self.store.read(cx);
                !store.is_no_profile() && store.config().active == name
            };
            if already_active {
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
                return;
            }
        }

        let result = self.store.update(cx, |store, cx| {
            let result = match name {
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
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
            }
            Err(error) => {
                self.profile_popover_error = Some(error);
                cx.notify();
            }
        }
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

    /// Whether the engine currently holds an established tunnel. The Servers
    /// window uses this to explain that a new profile applies next time rather
    /// than reconnecting the live session.
    pub(crate) fn is_connected(&self) -> bool {
        self.state() == VpnState::Connected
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
                    .child("gp-tui"),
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

        div()
            .mt(px(14.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(state_title_label(state, self.snapshot.auth_cancelling))
    }

    fn mode_pill(&self, mode: ConnectMode, editing: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let text_color = if editing {
            theme::text()
        } else {
            theme::muted().alpha(0.65)
        };
        let icon_color = if editing {
            theme::muted()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id("home-mode-pill")
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if editing {
                theme::border()
            } else {
                theme::border().alpha(0.6)
            })
            .bg(theme::surface())
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(text_color)
            .when(editing, |this| {
                this.cursor_pointer()
                    .hover(|this| {
                        this.border_color(theme::accent_line())
                            .bg(theme::surface_raised())
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_mode_modal(window, cx);
                    }))
            })
            .child(ui::icon(mode_icon(mode), 11.0, icon_color))
            .child(mode_label(mode))
            .child(ui::icon("icons/chevron-down.svg", 10.0, icon_color))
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

    fn address_card(
        &self,
        mode: ConnectMode,
        editing: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = &self.address;
        let focused = editing && input.focus.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let value = input.value.as_str();
        let (before, after) = value.split_at(cursor);
        let empty = value.is_empty();
        let errored = editing && input.error.is_some();
        let input_handle = input.focus.clone();
        let value_color = if editing {
            theme::text()
        } else {
            theme::muted()
        };
        let placeholder_color = theme::muted().alpha(if editing { 1.0 } else { 0.75 });

        let viewport_width = (ADDRESS_CARD_WIDTH
            - ADDRESS_FIELD_PAD_X * 2.0
            - ADDRESS_FIELD_ICON_SIZE
            - ADDRESS_FIELD_GAP)
            .max(1.0);
        let scroll = if focused && !empty {
            let run = TextRun {
                len: value.len(),
                font: gpui::font(theme::FONT_UI),
                color: theme::text(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                value.to_string().into(),
                px(ADDRESS_FIELD_TEXT_SIZE),
                &[run],
                None,
            );
            let caret_x: f32 = line.x_for_index(cursor).into();
            scroll_offset_for_caret(caret_x, line.width().into(), viewport_width)
        } else {
            0.0
        };

        let caret = || {
            div()
                .w(px(ADDRESS_CARET_WIDTH))
                .h(px(15.0))
                .flex_none()
                .bg(theme::accent())
        };
        let mut line = div()
            .flex()
            .flex_none()
            .items_center()
            .whitespace_nowrap()
            .ml(px(-scroll))
            .text_size(px(ADDRESS_FIELD_TEXT_SIZE))
            .text_color(value_color);
        if empty {
            if focused {
                line = line.child(caret());
            }
            line = line.child(
                div()
                    .flex_none()
                    .text_color(placeholder_color)
                    .child(ADDRESS_PLACEHOLDER),
            );
        } else {
            line = line.child(div().flex_none().child(before.to_string()));
            if focused {
                line = line.child(caret());
            }
            line = line.child(div().flex_none().child(after.to_string()));
        }

        let leading_icon = if editing {
            mode_icon(mode)
        } else {
            "icons/lock-keyhole.svg"
        };
        let leading_color = if editing {
            theme::muted()
        } else {
            theme::muted().alpha(0.7)
        };

        div()
            .id("home-address-field")
            .w_full()
            .h(px(ADDRESS_CARD_HEIGHT))
            .px(px(ADDRESS_FIELD_PAD_X))
            .flex()
            .items_center()
            .gap(px(ADDRESS_FIELD_GAP))
            .overflow_hidden()
            .rounded(px(9.0))
            .border_1()
            .border_color(if errored {
                theme::error()
            } else if focused {
                theme::accent()
            } else if editing {
                theme::border()
            } else {
                theme::border().alpha(0.6)
            })
            .bg(theme::surface())
            .when(editing, |this| {
                this.cursor(CursorStyle::IBeam)
                    .track_focus(&input_handle)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.address.focus, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(Self::on_address_key))
            })
            .child(ui::icon(
                leading_icon,
                ADDRESS_FIELD_ICON_SIZE,
                leading_color,
            ))
            .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(line))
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
                            .child(self.portal_display()),
                    ),
            )
    }

    fn gateway_label(&self) -> String {
        gateway_label_for(&self.snapshot)
    }

    /// Prefer the live gateway reported by the backend once connected.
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

    /// Floating failure notice anchored below the header. It is a sibling of
    /// the base content so it never consumes layout height or moves the
    /// Connect button/footer, and later modal layers paint above it.
    fn notification(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let notification = self.notification.clone()?;
        let tone = notification.tone_color();
        let has_error = self.snapshot.error.is_some();
        let copy_label = if self.notification_copied {
            "Copied"
        } else {
            "Copy error"
        };

        Some(
            div()
                .id("home-notification")
                .absolute()
                .top(px(50.0))
                .left(px(20.0))
                .right(px(20.0))
                .occlude()
                .overflow_hidden()
                .rounded(px(10.0))
                .border_1()
                .border_color(tone.alpha(0.38))
                .bg(theme::surface())
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(14.0), theme::shadow_soft()).blur_radius(px(28.0)),
                    BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                ])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_stretch()
                        .child(div().w(px(3.0)).flex_none().bg(tone))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .p(px(10.0))
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .child(ui::icon("icons/info.svg", 14.0, tone))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_size(px(11.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(notification.title),
                                        )
                                        .child(
                                            div()
                                                .id("home-notification-dismiss")
                                                .size(px(22.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .hover(|this| this.bg(theme::surface_raised()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dismiss_notification(cx);
                                                }))
                                                .child(ui::icon(
                                                    "icons/x.svg",
                                                    12.0,
                                                    theme::muted(),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .line_height(px(14.0))
                                        .text_color(theme::muted())
                                        .line_clamp(2)
                                        .child(notification.message),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(Self::action_button(
                                            "home-notification-retry",
                                            "Retry",
                                            !self.state().is_busy() && self.snapshot.installed,
                                            |this, cx| {
                                                this.dismiss_notification(cx);
                                                this.user_stop = true;
                                                this.worker.retry();
                                            },
                                            cx,
                                        ))
                                        .child(Self::copy_button(
                                            "home-notification-copy",
                                            copy_label,
                                            24.0,
                                            has_error,
                                            HomeView::copy_error,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .id("home-notification-details")
                                                .h(px(24.0))
                                                .px(px(9.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(theme::border())
                                                .bg(theme::surface_raised())
                                                .text_size(px(9.5))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text())
                                                .cursor_pointer()
                                                .hover(|this| {
                                                    this.border_color(theme::accent_line())
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_details(cx);
                                                }))
                                                .child("Details"),
                                        ),
                                ),
                        ),
                ),
        )
    }

    fn dismiss_notification(&mut self, cx: &mut Context<Self>) {
        if self.notification.take().is_some() {
            self.notification_copied = false;
            cx.notify();
        }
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

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let editing = self.editing_enabled();
        let open = self.profile_popover_open;
        let profile_text_color = if !editing {
            theme::muted().alpha(0.5)
        } else if open {
            theme::text()
        } else {
            theme::muted()
        };
        let profile_icon_color = if !editing {
            theme::muted().alpha(0.45)
        } else if open {
            theme::text()
        } else {
            theme::muted()
        };
        let backend_color = if self.snapshot.installed {
            theme::muted()
        } else {
            theme::warning()
        };

        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .h(px(22.0))
            .child(
                div()
                    .id("home-profile-pill")
                    .h(px(22.0))
                    .px(px(6.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .rounded(px(6.0))
                    .when(open && editing, |this| this.bg(theme::surface_raised()))
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(profile_text_color)
                    .when(editing, |this| {
                        this.cursor_pointer()
                            .hover(|this| {
                                this.bg(theme::surface_raised()).text_color(theme::text())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_profile_popover(window, cx);
                            }))
                    })
                    .child(ui::icon("icons/server.svg", 11.0, profile_icon_color))
                    .child(
                        div()
                            .max_w(px(120.0))
                            .truncate()
                            .child(self.profile_display()),
                    )
                    .child(ui::icon("icons/chevron-down.svg", 10.0, profile_icon_color)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(10.0))
                    .child(ui::dot(
                        4.0,
                        if self.snapshot.installed {
                            theme::success()
                        } else {
                            theme::warning()
                        },
                    ))
                    .child(
                        div()
                            .text_color(backend_color)
                            .child(self.compact_backend_label().to_string()),
                    )
                    .child(div().text_color(theme::muted().alpha(0.6)).child("·"))
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(format!("v{}", gp_tui::VERSION)),
                    ),
            )
    }

    fn menu_row(
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        trailing: Option<&'static str>,
        enabled: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(34.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .rounded(px(7.0))
            .text_size(px(11.5))
            .when(enabled, |this| {
                this.text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .when(!enabled, |this| this.text_color(theme::muted().alpha(0.5)))
            .child(ui::icon(
                glyph,
                14.0,
                if enabled {
                    theme::muted()
                } else {
                    theme::muted().alpha(0.45)
                },
            ))
            .child(div().flex_1().child(label))
            .when_some(trailing, |this, hint| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(theme::muted().alpha(0.65))
                        .child(hint),
                )
            })
    }

    fn overflow_menu(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .left(px(20.0))
            .w(px(224.0))
            .p(px(6.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(
                Self::menu_row(
                    "menu-refresh",
                    "icons/rotate-ccw.svg",
                    "Refresh status",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_overlays();
                    this.worker.refresh();
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row(
                    "menu-details",
                    "icons/activity.svg",
                    "Connection details",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_details(cx))),
            )
            .child(
                Self::menu_row("menu-logs", "icons/file-text.svg", "Logs", None, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        crate::open_logs(cx, this.logs.clone());
                        cx.notify();
                    }),
                ),
            )
            .child(
                Self::menu_row("menu-servers", "icons/server.svg", "Servers", None, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        let home = cx.entity();
                        this.close_overlays();
                        crate::open_servers(cx, this.store.clone(), home);
                        cx.notify();
                    }),
                ),
            )
            .child(
                Self::menu_row(
                    "menu-settings",
                    "icons/settings.svg",
                    "Settings",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_overlays();
                    crate::open_settings(cx, this.store.clone());
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row("menu-about", "icons/info.svg", "About gp-tui", None, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        this.help_open = true;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .my(px(5.0))
                    .mx(px(9.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                Self::menu_row("menu-quit", "icons/x.svg", "Quit", None, true)
                    .on_click(cx.listener(|this, _, _, cx| this.request_quit(cx))),
            )
    }

    fn help_card(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .right(px(20.0))
            .w(px(292.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(11.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme::accent_line())
                            .bg(theme::accent_soft())
                            .child(ui::icon("icons/shield-check.svg", 15.0, theme::accent())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("gp-tui"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child(format!("v{} · GPUI shell", gp_tui::VERSION)),
                            ),
                    )
                    .child(
                        div()
                            .id("help-close")
                            .size(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::surface_raised()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.help_open = false;
                                cx.notify();
                            }))
                            .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.5))
                    .text_color(theme::muted())
                    .child(
                        "Native GPUI shell. It loads your real gp-tui config and drives the same gpauth/gpclient backend as the TUI, including the sudo prompt.",
                    ),
            )
            .when_some(self.store.read(cx).notice().map(str::to_string), |this, notice| {
                this.child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::warning().alpha(0.30))
                        .bg(theme::warning_soft())
                        .p(px(9.0))
                        .text_size(px(10.0))
                        .line_height(px(15.0))
                        .text_color(theme::warning())
                        .child(notice),
                )
            })
            .child(div().h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .id("help-project")
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme::accent())
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(|_, _, cx| {
                        cx.open_url(GITHUB_REPO_URL);
                    })
                    .child("Project website")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child("MIT licensed · Not affiliated with Palo Alto Networks"),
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

    /// Modal sudo prompt. The password lives only in this struct until Submit
    /// moves it into the worker; the field shows bullets and is never logged.
    fn sudo_modal(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return div();
        };

        let masked = "•".repeat(prompt.password.chars().count());
        let empty = prompt.password.is_empty();
        let busy = prompt.busy;
        let can_submit = !busy && !empty;
        let purpose = prompt.purpose.label();
        let focused = self.sudo_focus.is_focused(window);

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            // Swallow clicks outside the card so the main window stays inert.
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w(px(312.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .child(ui::icon(
                                        "icons/lock-keyhole.svg",
                                        15.0,
                                        theme::accent(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text())
                                            .child("sudo password"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(theme::muted())
                                            .child(format!("Required to {purpose} the tunnel")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sudo-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_sudo(window, cx);
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .id("sudo-password")
                            .track_focus(&self.sudo_focus)
                            .h(px(40.0))
                            .px(px(11.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if focused {
                                theme::accent_line()
                            } else {
                                theme::border()
                            })
                            .bg(theme::bg())
                            .cursor(CursorStyle::IBeam)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.sudo_focus, cx);
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(Self::on_sudo_key))
                            .child(ui::icon("icons/key-round.svg", 14.0, theme::muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.0))
                                    .text_color(if empty { theme::muted() } else { theme::text() })
                                    .child(if busy {
                                        "Authenticating…".to_string()
                                    } else if empty {
                                        "Password".to_string()
                                    } else {
                                        masked
                                    }),
                            )
                            .when(focused && !busy, |this| {
                                this.child(div().w(px(1.5)).h(px(16.0)).bg(theme::accent()))
                            }),
                    )
                    .when_some(prompt.error.clone(), |this, error| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("sudo-cancel")
                                    .flex_1()
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .cursor_pointer()
                                    .hover(|this| this.text_color(theme::text()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_sudo(window, cx);
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("sudo-submit")
                                    .flex_1()
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .bg(if can_submit {
                                        theme::accent()
                                    } else {
                                        theme::surface_raised()
                                    })
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if can_submit {
                                        theme::white()
                                    } else {
                                        theme::muted().alpha(0.65)
                                    })
                                    .when(can_submit, |this| {
                                        this.cursor_pointer()
                                            .hover(|this| this.bg(theme::accent_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.submit_sudo(cx);
                                            }))
                                    })
                                    .child(if busy {
                                        "Authenticating…"
                                    } else {
                                        "Continue"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Esc cancels · Enter submits"),
                    ),
            )
    }

    fn mode_option(
        &self,
        mode: ConnectMode,
        current: ConnectMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_selected = mode == current;
        let id = match mode {
            ConnectMode::Portal => "home-mode-portal",
            ConnectMode::Gateway => "home-mode-gateway",
        };
        let title = match mode {
            ConnectMode::Portal => "Portal Server",
            ConnectMode::Gateway => "Gateway Server",
        };
        let subtitle = match mode {
            ConnectMode::Portal => "Discover gateways automatically",
            ConnectMode::Gateway => "Connect directly to a gateway",
        };
        let glyph_color = if is_selected {
            theme::accent()
        } else {
            theme::muted()
        };
        let title_color = if is_selected {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .w_full()
            .p(px(10.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(if is_selected {
                theme::accent_line()
            } else {
                theme::border().alpha(0.55)
            })
            .bg(if is_selected {
                theme::accent_soft()
            } else {
                theme::bg()
            })
            .cursor_pointer()
            .when(!is_selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_home_mode(mode, window, cx);
            }))
            .child(
                div()
                    .size(px(30.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .when(is_selected, |this| this.bg(theme::accent_soft()))
                    .when(!is_selected, |this| this.bg(theme::surface_raised()))
                    .child(ui::icon(mode_icon(mode), 15.0, glyph_color)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(14.0))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .size(px(16.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_selected, |this| {
                        this.child(ui::icon("icons/check.svg", 14.0, theme::accent()))
                    }),
            )
    }

    fn mode_modal(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.store.read(cx).connection().mode;
        let error = self.mode_modal_error.clone();

        div()
            .id("mode-modal-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_mode_modal(cx);
            }))
            .child(
                div()
                    .id("mode-modal-card")
                    .w(px(304.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("Connect as"),
                            )
                            .child(
                                div()
                                    .id("mode-modal-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_mode_modal(cx);
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .child(self.mode_option(ConnectMode::Portal, current, cx))
                    .child(self.mode_option(ConnectMode::Gateway, current, cx))
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    }),
            )
    }

    fn profile_option(
        &self,
        id: gpui::ElementId,
        title: String,
        summary: String,
        selected: bool,
        profile: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let title_color = if selected {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if selected {
                theme::accent_line()
            } else {
                theme::transparent()
            })
            .bg(if selected {
                theme::accent_soft()
            } else {
                theme::transparent()
            })
            .cursor_pointer()
            .when(!selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_home_profile(profile.as_deref(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(9.5))
                            .line_height(px(13.0))
                            .text_color(theme::muted())
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .size(px(14.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |this| {
                        this.child(ui::icon("icons/check.svg", 13.0, theme::accent()))
                    }),
            )
    }

    fn profile_popover(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (no_profile, profiles) = {
            let store = self.store.read(cx);
            let config = store.config();
            let no_profile = store.is_no_profile();
            let active = config.active.clone();
            let profiles = config
                .profiles
                .iter()
                .map(|profile| {
                    let host = match profile.mode {
                        ConnectMode::Gateway if !profile.gateway.trim().is_empty() => {
                            profile.gateway.trim()
                        }
                        _ => profile.portal.trim(),
                    };
                    let host_summary = if host.is_empty() { "No server" } else { host };
                    let summary = format!("{} · {}", host_summary, mode_label(profile.mode));
                    let selected = !no_profile && profile.name == active;
                    (profile.name.clone(), summary, selected)
                })
                .collect::<Vec<_>>();
            (no_profile, profiles)
        };
        let error = self.profile_popover_error.clone();

        let mut list = div()
            .id("home-profile-list")
            .flex()
            .flex_col()
            .gap(px(3.0))
            .max_h(px(210.0))
            .overflow_y_scroll()
            .scrollbar_width(px(5.0))
            .child(self.profile_option(
                "home-profile-none".into(),
                "No profile".to_string(),
                "Use current address & mode".to_string(),
                no_profile,
                None,
                cx,
            ))
            .child(
                div()
                    .my(px(2.0))
                    .mx(px(4.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            );
        if profiles.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child("No saved profiles yet."),
            );
        } else {
            for (index, (name, summary, selected)) in profiles.into_iter().enumerate() {
                let option = self.profile_option(
                    gpui::ElementId::named_usize("home-profile-option", index),
                    name.clone(),
                    summary,
                    selected,
                    Some(name),
                    cx,
                );
                list = list.child(option);
            }
        }

        div()
            .id("home-profile-popover")
            .absolute()
            .bottom(px(40.0))
            .left(px(20.0))
            .w(px(236.0))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(list)
            .when(no_profile, |this| {
                this.child(
                    div()
                        .id("home-profile-save-as")
                        .h(px(28.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .rounded(px(7.0))
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::accent_soft()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_no_profile_as_profile(window, cx);
                        }))
                        .child(ui::icon("icons/check.svg", 12.0, theme::accent()))
                        .child("Save as profile"),
                )
            })
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .px(px(8.0))
                        .text_size(px(9.5))
                        .line_height(px(13.0))
                        .text_color(theme::error())
                        .child(error),
                )
            })
            .child(
                div()
                    .my(px(2.0))
                    .mx(px(4.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                div()
                    .id("home-profiles-manage")
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(7.0))
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let home = cx.entity();
                        this.close_overlays();
                        crate::open_servers(cx, this.store.clone(), home);
                        cx.notify();
                    }))
                    .child(ui::icon(
                        "icons/sliders-horizontal.svg",
                        12.0,
                        theme::muted(),
                    ))
                    .child("Manage profiles…"),
            )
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
mod tests {
    use gp_tui::client::{BackendPreference, Details};
    use gp_tui::config::ClientOs;

    use super::*;

    fn report_snapshot() -> EngineSnapshot {
        EngineSnapshot {
            state: VpnState::Error,
            backend_label: "gpclient (openconnect)",
            preference: BackendPreference::Auto,
            installed: true,
            active_profile: "Work".to_string(),
            portal: "vpn.example.com".to_string(),
            mode: ConnectMode::Gateway,
            gateway: "gw.example.com".to_string(),
            selected_gateway: String::new(),
            client_os: ClientOs::Linux,
            username: "alice".to_string(),
            details: Details {
                ip: "10.20.30.40".to_string(),
                gateway: "live-gw.example.com".to_string(),
                gateway_ip: "203.0.113.10".to_string(),
                protocol: "ESP".to_string(),
                uptime: "00:12:34".to_string(),
                ..Details::default()
            },
            gpa_active: false,
            error: Some("gateway refused the session".to_string()),
            has_child: true,
            auth_cancelling: false,
            session_expires_at: None,
            reconnect: None,
            known_gateways: Vec::new(),
            can_switch_gateway: false,
            can_clear_credentials: false,
        }
    }

    fn connection_draft(portal: &str, gateway: &str, mode: ConnectMode) -> ConnectionDraft {
        ConnectionDraft {
            portal: portal.to_string(),
            username: String::new(),
            gateway: gateway.to_string(),
            mode,
            client_os: ClientOs::Linux,
            backend: BackendPreference::Auto,
            options: Default::default(),
        }
    }

    #[test]
    fn primary_action_maps_every_state() {
        let connect = primary_action(VpnState::Disconnected, false, false);
        assert_eq!(connect.command, Some(PrimaryCommand::Connect));
        assert!(connect.enabled);
        assert_eq!(connect.label, "Connect");

        let retry = primary_action(VpnState::Error, false, false);
        assert_eq!(retry.command, Some(PrimaryCommand::Connect));
        assert!(retry.enabled);
        assert_eq!(retry.label, "Retry");
        assert_eq!(
            primary_action(VpnState::Unknown, false, false).command,
            Some(PrimaryCommand::Connect)
        );

        let no_backend = primary_action(VpnState::NoBackend, false, false);
        assert_eq!(no_backend.command, Some(PrimaryCommand::Connect));
        assert!(!no_backend.enabled);
        assert_eq!(no_backend.label, "Connect");

        let disconnect = primary_action(VpnState::Connected, false, false);
        assert_eq!(disconnect.command, Some(PrimaryCommand::Disconnect));
        assert!(disconnect.enabled);

        let cancel = primary_action(VpnState::WaitingBrowser, false, false);
        assert_eq!(cancel.command, Some(PrimaryCommand::CancelAuth));
        assert!(cancel.enabled);
        assert_eq!(cancel.label, "Cancel sign-in");

        let cancelling = primary_action(VpnState::WaitingBrowser, false, true);
        assert_eq!(cancelling.command, None);
        assert!(!cancelling.enabled);
        assert_eq!(cancelling.label, "Cancelling…");

        let connecting = primary_action(VpnState::Connecting, false, false);
        assert_eq!(connecting.command, Some(PrimaryCommand::CancelAuth));
        assert!(connecting.enabled);
        assert_eq!(connecting.label, "Cancel");

        let sudo = primary_action(VpnState::WaitingSudo, false, false);
        assert_eq!(sudo.command, None);
        assert!(!sudo.enabled);

        let disconnecting = primary_action(VpnState::Disconnecting, false, false);
        assert_eq!(disconnecting.command, None);
        assert!(!disconnecting.enabled);
    }

    #[test]
    fn tracked_child_offers_disconnect_even_in_error_or_stale_states() {
        for state in [
            VpnState::Error,
            VpnState::Disconnected,
            VpnState::Unknown,
            VpnState::NoBackend,
        ] {
            let action = primary_action(state, true, false);
            assert_eq!(
                action.command,
                Some(PrimaryCommand::Disconnect),
                "{state:?} with a tracked child must disconnect"
            );
            assert!(action.enabled);
            assert_eq!(action.label, "Disconnect");
        }

        // Connected and the busy prompts keep their existing actions;
        // Connecting still cancels even when a child is tracked.
        assert_eq!(
            primary_action(VpnState::Connected, true, false).command,
            Some(PrimaryCommand::Disconnect)
        );
        assert_eq!(
            primary_action(VpnState::WaitingBrowser, true, false).command,
            Some(PrimaryCommand::CancelAuth)
        );
        assert_eq!(
            primary_action(VpnState::Connecting, true, false).command,
            Some(PrimaryCommand::CancelAuth)
        );
        assert_eq!(
            primary_action(VpnState::WaitingBrowser, true, true).command,
            None
        );
        assert_eq!(
            primary_action(VpnState::WaitingSudo, true, false).command,
            None
        );
    }

    #[test]
    fn cancelling_sign_in_replaces_waiting_browser_feedback() {
        assert_eq!(
            state_title_label(VpnState::WaitingBrowser, true),
            "Cancelling…"
        );
        assert_eq!(
            state_title_label(VpnState::WaitingBrowser, false),
            VpnState::WaitingBrowser.label()
        );
        assert_eq!(
            state_title_label(VpnState::Connecting, true),
            VpnState::Connecting.label()
        );
    }

    #[test]
    fn error_events_create_and_replace_the_notification() {
        let mut notification = None;
        let mut last_error = None;

        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("gateway refused the session"),
            Some("gateway refused the session"),
            false,
            false,
        );
        let shown = notification.as_ref().unwrap();
        assert_eq!(shown.tone, NotificationTone::Error);
        assert_eq!(shown.title, "Connection failed");
        assert_eq!(shown.message, "gateway refused the session");

        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::WaitingBrowser,
            Some("authentication timed out"),
            Some("authentication timed out"),
            false,
            false,
        );
        let shown = notification.as_ref().unwrap();
        assert_eq!(shown.tone, NotificationTone::Warning);
        assert_eq!(shown.title, "Alert");
        assert_eq!(shown.message, "authentication timed out");
    }

    #[test]
    fn dismissed_notification_stays_hidden_for_a_persistent_error() {
        let mut notification = None;
        let mut last_error = None;
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("connect failed"),
            Some("connect failed"),
            false,
            false,
        );
        assert!(notification.is_some());

        // Dismissing hides the notice; later polls for the same error and
        // without a fresh error event must not reopen it.
        notification = None;
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("connect failed"),
            None,
            false,
            false,
        );
        assert!(notification.is_none());

        // Clearing the error after dismissal does nothing but resets tracking.
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Disconnected,
            None,
            None,
            false,
            false,
        );
        assert!(notification.is_none());
        assert!(last_error.is_none());

        // The same failure after a clear is a new error and shows again.
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("connect failed"),
            None,
            false,
            false,
        );
        assert_eq!(
            notification.as_ref().map(|notice| notice.message.as_str()),
            Some("connect failed")
        );

        // A new error event reopens a dismissed notice even with the same text.
        notification = None;
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("connect failed"),
            None,
            false,
            false,
        );
        assert!(notification.is_none());
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("connect failed"),
            Some("connect failed"),
            false,
            false,
        );
        assert!(notification.is_some());
    }

    #[test]
    fn cleared_error_hides_the_visible_notification() {
        let mut notification = None;
        let mut last_error = None;
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("ip timed out"),
            Some("ip timed out"),
            false,
            false,
        );
        assert!(notification.is_some());

        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Disconnected,
            None,
            None,
            false,
            false,
        );
        assert!(notification.is_none());
    }

    #[test]
    fn sudo_errors_stay_in_the_prompt_notification() {
        let mut notification = None;
        let mut last_error = None;
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::WaitingSudo,
            Some("incorrect password"),
            Some("incorrect password"),
            true,
            true,
        );
        assert!(notification.is_none());

        // Closing the prompt while the snapshot still carries the local error
        // must not surface it later as a stale toast.
        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::WaitingSudo,
            Some("incorrect password"),
            None,
            false,
            false,
        );
        assert!(notification.is_none());

        reconcile_notification(
            &mut notification,
            &mut last_error,
            VpnState::Error,
            Some("next failure"),
            Some("next failure"),
            false,
            false,
        );
        assert_eq!(
            notification.as_ref().map(|notice| notice.message.as_str()),
            Some("next failure")
        );
    }

    #[test]
    fn home_address_resolves_from_the_current_mode() {
        let portal_only = connection_draft("vpn.example.com", "", ConnectMode::Portal);
        assert_eq!(displayed_address(&portal_only), "vpn.example.com");

        let gateway_falls_back = connection_draft("vpn.example.com", "", ConnectMode::Gateway);
        assert_eq!(displayed_address(&gateway_falls_back), "vpn.example.com");

        let gateway_explicit =
            connection_draft("vpn.example.com", "gw.example.com", ConnectMode::Gateway);
        assert_eq!(displayed_address(&gateway_explicit), "gw.example.com");

        let empty = connection_draft("", "", ConnectMode::Portal);
        assert_eq!(displayed_address(&empty), "");
    }

    #[test]
    fn address_dirty_check_normalizes_scheme_and_slash() {
        assert!(!address_is_dirty("vpn.example.com", "vpn.example.com"));
        assert!(!address_is_dirty(
            " https://vpn.example.com/ ",
            "vpn.example.com"
        ));
        assert!(address_is_dirty("gw.example.com", "vpn.example.com"));
        assert!(address_is_dirty("", "vpn.example.com"));
        assert_eq!(
            empty_address_message(ConnectMode::Portal),
            "Portal cannot be empty. Enter a portal host."
        );
        assert_eq!(
            empty_address_message(ConnectMode::Gateway),
            "Gateway cannot be empty. Enter a gateway host."
        );
    }

    #[test]
    fn address_scroll_keeps_the_caret_inside_the_card() {
        assert_eq!(scroll_offset_for_caret(20.0, 40.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(0.0, 100.0, 100.0), 0.0);
        assert!(scroll_offset_for_caret(100.0, 160.0, 80.0) > 0.0);
    }

    #[test]
    fn quit_confirmation_only_when_a_tunnel_or_operation_exists() {
        for state in [
            VpnState::Connected,
            VpnState::WaitingBrowser,
            VpnState::WaitingSudo,
            VpnState::Connecting,
            VpnState::Disconnecting,
        ] {
            assert!(quit_needs_confirmation(state, false), "{state:?}");
        }
        assert!(quit_needs_confirmation(VpnState::Error, true));
        assert!(quit_needs_confirmation(VpnState::Disconnected, true));
        assert!(!quit_needs_confirmation(VpnState::Disconnected, false));
        assert!(!quit_needs_confirmation(VpnState::Error, false));
        assert!(!quit_needs_confirmation(VpnState::NoBackend, false));
        assert!(!quit_needs_confirmation(VpnState::Unknown, false));
    }

    #[test]
    fn error_report_includes_connection_context_and_recent_logs() {
        let snapshot = report_snapshot();
        let logs = "10:00:00 Browser sign-in started\n10:00:05 gateway refused the session";
        let report = format_error_report(&snapshot, logs);

        assert!(report.starts_with(&format!(
            "gp-tui v{} connection error report\n",
            gp_tui::VERSION
        )));
        assert!(report.contains("Error: gateway refused the session"));
        assert!(report.contains("State: Error"));
        assert!(report.contains("Profile: Work"));
        assert!(report.contains("Mode: Gateway"));
        assert!(report.contains("Portal: vpn.example.com"));
        assert!(report.contains("Gateway: gw.example.com"));
        assert!(report.contains("Backend: gpclient (openconnect) · auto"));
        assert!(report.contains("Client OS: Linux"));
        assert!(report.contains("User: alice"));
        assert!(report.contains("Live gateway: live-gw.example.com"));
        assert!(report.contains("Gateway IP: 203.0.113.10"));
        assert!(report.contains("IP: 10.20.30.40"));
        assert!(report.contains("Protocol: ESP"));
        assert!(report.contains("Active for: 00:12:34"));
        assert!(report.contains("Tracked tunnel: yes"));
        assert!(report.contains("--- Recent engine log ---"));
        assert!(report.contains("10:00:00 Browser sign-in started"));
        assert!(report.contains("10:00:05 gateway refused the session"));
        assert!(!report.contains('\x1b'));
    }

    #[test]
    fn error_report_falls_back_for_empty_context_and_logs() {
        let mut snapshot = report_snapshot();
        snapshot.mode = ConnectMode::Portal;
        snapshot.gateway = "ignored.example.com".to_string();
        snapshot.active_profile.clear();
        snapshot.portal.clear();
        snapshot.username.clear();
        snapshot.details = Details::default();
        snapshot.error = None;
        snapshot.has_child = false;

        let report = format_error_report(&snapshot, "");
        assert!(report.contains("Error: No error recorded"));
        assert!(report.contains("Profile: No profile"));
        assert!(report.contains("Portal: Not configured"));
        assert!(report.contains("Gateway: Auto select"));
        assert!(report.contains("Live gateway: —"));
        assert!(report.contains("Gateway IP: —"));
        assert!(report.contains("IP: —"));
        assert!(report.contains("Protocol: —"));
        assert!(report.contains("Active for: —"));
        assert!(report.contains("Tracked tunnel: no"));
        assert!(report.contains("No engine events buffered"));
        assert!(!report.contains("User:"));

        // Gateway mode fallback uses the portal host when no gateway is set.
        snapshot.mode = ConnectMode::Gateway;
        snapshot.portal = "portal.example.com".to_string();
        snapshot.gateway.clear();
        let report = format_error_report(&snapshot, "");
        assert!(report.contains("Gateway: portal.example.com"));
    }

    #[test]
    fn error_report_keeps_only_the_recent_log_tail() {
        let snapshot = report_snapshot();
        let logs = (0..40)
            .map(|index| format!("10:00:{index:02} entry-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let report = format_error_report(&snapshot, &logs);

        assert!(!report.contains("entry-0\n"));
        assert!(!report.contains("entry-9\n"));
        assert!(report.contains("entry-10\n"));
        assert!(report.contains("entry-39\n"));
    }

    #[test]
    fn error_report_does_not_truncate_long_errors() {
        let mut snapshot = report_snapshot();
        let long_error = format!("backend failed: {}", "detail ".repeat(100));
        snapshot.error = Some(long_error.clone());
        let report = format_error_report(&snapshot, "");

        assert!(report.contains(&format!("Error: {long_error}\n")));
    }

    #[test]
    fn error_and_logs_are_available_untruncated_for_details() {
        let error = "A long backend failure: ".to_string() + &"detail ".repeat(80);
        let mut events = HomeEvents::default();
        let mut logs = LogBuffer::default();
        events.apply_update(
            VpnState::Error,
            None,
            &[
                EngineEvent::Error(error.clone()),
                EngineEvent::Log("gpclient exited with status 1".to_string()),
                EngineEvent::Log("gateway refused the session".to_string()),
            ],
            &mut logs,
        );

        assert_eq!(logs.len(), 3);
        let text = logs.text();
        assert!(text.contains(&error));
        assert!(text.contains("gpclient exited with status 1"));
        assert!(text.contains("gateway refused the session"));
        assert!(error.len() > 200);
    }

    #[test]
    fn sudo_required_opens_the_prompt_and_errors_keep_it_open() {
        let mut events = HomeEvents::default();
        let mut logs = LogBuffer::default();
        let change = events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[EngineEvent::SudoRequired {
                purpose: SudoPurpose::Connect,
            }],
            &mut logs,
        );

        assert_eq!(change, PromptChange::Opened);
        let prompt = events.prompt.as_ref().unwrap();
        assert_eq!(prompt.purpose, SudoPurpose::Connect);
        assert!(prompt.password.is_empty());
        assert!(!prompt.busy);

        // A failed sudo attempt stays in WaitingSudo and keeps the modal up.
        let change = events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[EngineEvent::Error("incorrect password".to_string())],
            &mut logs,
        );
        assert_eq!(change, PromptChange::None);
        let prompt = events.prompt.as_ref().unwrap();
        assert_eq!(prompt.error.as_deref(), Some("incorrect password"));
        assert!(!prompt.busy);

        // A later poll without events must not clear the error or prompt.
        assert_eq!(
            events.apply_update(
                VpnState::WaitingSudo,
                Some(SudoPurpose::Connect),
                &[],
                &mut logs,
            ),
            PromptChange::None
        );
        assert_eq!(
            events.prompt.as_ref().unwrap().error.as_deref(),
            Some("incorrect password")
        );
    }

    #[test]
    fn poll_only_waiting_sudo_opens_a_prompt() {
        let mut events = HomeEvents::default();
        let change = events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Disconnect),
            &[],
            &mut LogBuffer::default(),
        );

        assert_eq!(change, PromptChange::Opened);
        assert_eq!(
            events.prompt.as_ref().unwrap().purpose,
            SudoPurpose::Disconnect
        );
    }

    #[test]
    fn leaving_waiting_sudo_closes_the_prompt() {
        let mut events = HomeEvents::default();
        let mut logs = LogBuffer::default();
        events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[EngineEvent::SudoRequired {
                purpose: SudoPurpose::Connect,
            }],
            &mut logs,
        );

        let change = events.apply_update(
            VpnState::Connected,
            None,
            &[
                EngineEvent::StateChanged(VpnState::Connected),
                EngineEvent::Connected,
            ],
            &mut logs,
        );

        assert_eq!(change, PromptChange::Closed);
        assert!(events.prompt.is_none());
        assert_eq!(
            logs.entries().back().map(|entry| entry.text.as_str()),
            Some("Tunnel connected")
        );
    }

    #[test]
    fn home_events_append_engine_logs_and_local_notices() {
        let mut events = HomeEvents::default();
        let mut logs = LogBuffer::default();
        events.apply_update(
            VpnState::WaitingBrowser,
            None,
            &[
                EngineEvent::AuthStarted,
                EngineEvent::Log("gpclient: waiting for callback".to_string()),
            ],
            &mut logs,
        );

        let texts: Vec<&str> = logs
            .entries()
            .iter()
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec!["Browser sign-in started", "gpclient: waiting for callback"]
        );
        assert!(logs.entries().iter().all(|entry| entry.at.len() == 8));
    }

    #[test]
    fn semantic_events_append_to_logs() {
        let mut events = HomeEvents::default();
        let mut logs = LogBuffer::default();
        events.apply_update(
            VpnState::WaitingBrowser,
            None,
            &[EngineEvent::AuthStarted],
            &mut logs,
        );
        assert_eq!(
            logs.entries().back().map(|entry| entry.text.as_str()),
            Some("Browser sign-in started")
        );

        events.apply_update(
            VpnState::Disconnected,
            None,
            &[EngineEvent::Disconnected],
            &mut logs,
        );
        assert_eq!(
            logs.entries().back().map(|entry| entry.text.as_str()),
            Some("Disconnected")
        );
    }

    #[test]
    fn compact_backend_label_maps_known_backends() {
        assert_eq!(
            compact_backend_label_for(true, "gpclient (openconnect)"),
            "gpclient"
        );
        assert_eq!(
            compact_backend_label_for(true, "official globalprotect CLI"),
            "official"
        );
        assert_eq!(compact_backend_label_for(false, "none"), "no backend");
        assert_eq!(
            compact_backend_label_for(false, "gpclient (openconnect)"),
            "no backend"
        );
    }
}
