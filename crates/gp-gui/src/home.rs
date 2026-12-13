//! Production Home window.
//!
//! The visual composition comes from the static prototype and the values come
//! from a live [`EngineSnapshot`]. A dedicated worker thread owns the engine and
//! receives commands over a channel; this view only holds a snapshot and the
//! worker handle, and drains updates on a short UI timer.

use std::time::Duration;

use gp_tui::config::ConnectMode;
use gp_tui::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use gp_tui::model::VpnState;
use gpui::prelude::*;
use gpui::{
    div, px, BoxShadow, ClickEvent, Context, CursorStyle, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Render, Stateful, Subscription, Task, Window,
};

use crate::config::ConfigStore;
use crate::theme;
use crate::ui;
use crate::worker::{WorkerHandle, WorkerMessage, WorkerUpdate};

/// How often the GUI drains finished engine work. The worker itself polls the
/// backend on the 2s active / 5s idle cadence; this timer only moves messages
/// across the thread boundary.
const WORKER_PUMP_INTERVAL: Duration = Duration::from_millis(100);
/// Keep a bounded local history for the future log window.
const MAX_LOG_LINES: usize = 200;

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
    pub hint: Option<&'static str>,
}

/// Pure state -> primary action mapping, kept separate for tests and so the
/// click handler can never act on a stale label.
pub fn primary_action(state: VpnState) -> PrimaryAction {
    match state {
        VpnState::Disconnected | VpnState::Unknown | VpnState::Error => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: true,
            hint: None,
        },
        VpnState::NoBackend => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: false,
            hint: Some("Install globalprotect or globalprotect-openconnect"),
        },
        VpnState::Connected => PrimaryAction {
            command: Some(PrimaryCommand::Disconnect),
            label: "Disconnect",
            enabled: true,
            hint: None,
        },
        VpnState::WaitingBrowser => PrimaryAction {
            command: Some(PrimaryCommand::CancelAuth),
            label: "Cancel sign-in",
            enabled: true,
            hint: Some("Complete SSO/MFA in your browser"),
        },
        VpnState::WaitingSudo => PrimaryAction {
            command: None,
            label: "Waiting for sudo",
            enabled: false,
            hint: Some("Enter the sudo password in the prompt"),
        },
        VpnState::Connecting => PrimaryAction {
            command: None,
            label: "Connecting…",
            enabled: false,
            hint: Some("Starting the tunnel"),
        },
        VpnState::Disconnecting => PrimaryAction {
            command: None,
            label: "Disconnecting…",
            enabled: false,
            hint: Some("Stopping the tunnel"),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Success,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub tone: NoticeTone,
}

impl Notice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Info,
        }
    }

    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Success,
        }
    }

    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Warning,
        }
    }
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

/// Reducer for engine events that do not belong in the immutable snapshot:
/// the sudo prompt, the live notice line and the (future) log history.
#[derive(Default)]
pub struct HomeEvents {
    pub prompt: Option<SudoPrompt>,
    pub notice: Option<Notice>,
    #[allow(dead_code)] // Kept for the log window; not rendered yet.
    logs: Vec<String>,
}

impl HomeEvents {
    /// Apply a worker update and report whether the sudo prompt appeared or
    /// disappeared because of it.
    pub fn apply_update(
        &mut self,
        state: VpnState,
        sudo_purpose: Option<SudoPurpose>,
        events: &[EngineEvent],
    ) -> PromptChange {
        let was_open = self.prompt.is_some();
        for event in events {
            self.apply_event(event);
        }
        self.sync_prompt(state, sudo_purpose);

        match (was_open, self.prompt.is_some()) {
            (false, true) => PromptChange::Opened,
            (true, false) => PromptChange::Closed,
            _ => PromptChange::None,
        }
    }

    fn apply_event(&mut self, event: &EngineEvent) {
        match event {
            EngineEvent::AuthStarted => {
                self.notice = Some(Notice::info("Browser sign-in started"));
            }
            EngineEvent::SudoRequired { purpose } => {
                self.prompt = Some(SudoPrompt::new(*purpose));
                self.notice = Some(Notice::warning(format!(
                    "sudo password required to {}",
                    purpose.label()
                )));
            }
            EngineEvent::Connected => {
                self.prompt = None;
                self.notice = Some(Notice::success("Tunnel connected"));
            }
            EngineEvent::Disconnected => {
                self.prompt = None;
                self.notice = Some(Notice::info("Disconnected"));
            }
            EngineEvent::Error(message) => {
                self.notice = None;
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.busy = false;
                    prompt.error = Some(message.clone());
                }
            }
            EngineEvent::Log(line) => {
                if self.logs.len() == MAX_LOG_LINES {
                    self.logs.remove(0);
                }
                self.logs.push(line.clone());
            }
            EngineEvent::StateChanged(state) => {
                if *state != VpnState::WaitingSudo {
                    self.prompt = None;
                }
                if *state == VpnState::WaitingBrowser {
                    self.notice = Some(Notice::info("Waiting for browser sign-in"));
                }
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

pub struct HomeView {
    /// The same store Settings saves through.
    store: Entity<ConfigStore>,
    /// Store revision currently loaded into the worker.
    config_revision: u64,
    worker: WorkerHandle,
    snapshot: EngineSnapshot,
    events: HomeEvents,
    root_focus: FocusHandle,
    sudo_focus: FocusHandle,
    menu_open: bool,
    help_open: bool,
    /// Dropping the subscription stops config updates to the worker.
    _config_subscription: Subscription,
    /// Dropping the task stops the UI timer; dropping the view drops the
    /// worker handle, which stops and joins the engine thread.
    _worker_task: Task<()>,
}

impl HomeView {
    pub fn new(store: Entity<ConfigStore>, cx: &mut Context<Self>) -> Self {
        let (config, config_revision) = {
            let store = store.read(cx);
            (store.config().clone(), store.revision())
        };
        // `Engine::new` only detects the backend on PATH; the worker runs the
        // first real `client::snapshot` poll on its own thread.
        let engine = Engine::new(config);
        let snapshot = engine.snapshot().clone();
        let worker = WorkerHandle::spawn(engine);
        let root_focus = cx.focus_handle();
        let sudo_focus = cx.focus_handle();

        // Settings writes notify this entity. Only a new revision touches the
        // worker, so unrelated repaints cannot reset a live connection.
        let config_subscription = cx.observe(&store, |this, store, cx| {
            this.apply_config(&store, cx);
        });

        let worker_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(WORKER_PUMP_INTERVAL).await;

            let updated = this.update_in(cx, |this, window, cx| {
                let mut changed = false;
                let mut prompt_opened = false;
                let mut prompt_closed = false;

                while let Some(message) = this.worker.try_recv() {
                    changed = true;
                    match message {
                        WorkerMessage::Update(update) => match this.apply_update(*update) {
                            PromptChange::Opened => prompt_opened = true,
                            PromptChange::Closed => prompt_closed = true,
                            PromptChange::None => {}
                        },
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
                } else if prompt_closed && this.events.prompt.is_none() {
                    window.focus(&this.root_focus, cx);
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
            store,
            config_revision,
            worker,
            snapshot,
            events: HomeEvents::default(),
            root_focus,
            sudo_focus,
            menu_open: false,
            help_open: false,
            _config_subscription: config_subscription,
            _worker_task: worker_task,
        }
    }

    /// Push a new store revision to the worker; the returned update refreshes
    /// the visible profile, portal, gateway and backend.
    fn apply_config(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        let (revision, config) = {
            let store = store.read(cx);
            (store.revision(), store.config().clone())
        };
        if revision == self.config_revision {
            return;
        }
        self.config_revision = revision;
        self.worker.replace_config(config);
        cx.notify();
    }

    /// Merge one engine update into the view state.
    fn apply_update(&mut self, update: WorkerUpdate) -> PromptChange {
        let change =
            self.events
                .apply_update(update.snapshot.state, update.sudo_purpose, &update.events);
        self.snapshot = update.snapshot;
        change
    }

    /// Send the action behind the primary button; the enabled flag and command
    /// both come from [`primary_action`] so the label and action cannot drift.
    fn on_primary_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let action = primary_action(self.state());
        if !action.enabled {
            return;
        }
        match action.command {
            Some(PrimaryCommand::Connect) => {
                self.events.notice = None;
                self.worker.connect();
            }
            Some(PrimaryCommand::Disconnect) => {
                self.events.notice = None;
                self.worker.disconnect();
            }
            Some(PrimaryCommand::CancelAuth) => self.worker.cancel_auth(),
            None => return,
        }
        cx.notify();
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
        if self.events.prompt.is_none() {
            return;
        }

        match event.keystroke.key.as_str() {
            "escape" => self.cancel_sudo(window, cx),
            "enter" => self.submit_sudo(cx),
            "backspace" => {
                if let Some(prompt) = self.events.prompt.as_mut() {
                    prompt.password.pop();
                    prompt.error = None;
                    cx.notify();
                }
            }
            _ => {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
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
                    prompt.error = None;
                }
                cx.notify();
            }
        }
    }

    fn close_overlays(&mut self) {
        self.menu_open = false;
        self.help_open = false;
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
            .child(ui::icon_button(
                "home-overflow",
                "icons/ellipsis.svg",
                self.menu_open,
                cx.listener(|this, _, _, cx| {
                    this.menu_open = !this.menu_open;
                    this.help_open = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("gp-tui"),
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
                        this.help_open = !this.help_open;
                        this.menu_open = false;
                        cx.notify();
                    })),
            )
    }

    fn status_orb(&self) -> Div {
        let state = self.state();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let ring = if neutral {
            theme::border()
        } else {
            tone.alpha(0.32)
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
            .mt(px(11.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(state.label())
    }

    fn chip_label(&self) -> String {
        match self.state() {
            VpnState::Connected if !self.snapshot.details.uptime.is_empty() => {
                format!("Active for {}", self.snapshot.details.uptime)
            }
            VpnState::Connected => "Tunnel established".to_string(),
            VpnState::WaitingBrowser => "Complete SSO/MFA in your browser".to_string(),
            VpnState::WaitingSudo => "Enter your sudo password".to_string(),
            VpnState::Connecting => "Starting the tunnel".to_string(),
            VpnState::Disconnecting => "Stopping the tunnel".to_string(),
            VpnState::Error => "Connection error".to_string(),
            VpnState::NoBackend => "No backend installed".to_string(),
            VpnState::Unknown => "Status unavailable".to_string(),
            VpnState::Disconnected => self.gateway_label(),
        }
    }

    fn state_chip(&self) -> Div {
        let state = self.state();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let background = if neutral {
            theme::surface()
        } else {
            tone.alpha(0.10)
        };
        let border = if neutral {
            theme::border()
        } else {
            tone.alpha(0.30)
        };

        div()
            .mt(px(6.0))
            .h(px(27.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if neutral { theme::muted() } else { tone })
            .child(ui::dot(5.0, if neutral { theme::muted() } else { tone }))
            .child(self.chip_label())
    }

    fn server_type_badge(&self) -> Div {
        let mode = self.snapshot.mode;

        div()
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(11.0))
            .text_color(theme::text())
            .child(ui::icon(mode_icon(mode), 11.0, theme::muted()))
            .child(mode_label(mode))
    }

    fn server_block(&self) -> Div {
        if self.state() == VpnState::Connected {
            return self.connected_server_card();
        }

        let server = self.server_address();
        let configured = server != "Not configured";

        div()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(24.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.server_type_badge()),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(if self.snapshot.installed {
                        theme::border()
                    } else {
                        theme::warning().alpha(0.40)
                    })
                    .bg(theme::surface())
                    .child(ui::icon(
                        mode_icon(self.snapshot.mode),
                        15.0,
                        theme::muted(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if configured {
                                theme::text()
                            } else {
                                theme::muted()
                            })
                            .child(server),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child("read-only"),
                    ),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(self.detail_pair(
                        "Profile",
                        self.profile_display(),
                        "Mode",
                        mode_label(self.snapshot.mode).to_string(),
                    ))
                    .child(self.detail_row("Portal", self.portal_display()))
                    .child(self.detail_row("Gateway", self.gateway_label())),
            )
    }

    fn connected_server_card(&self) -> Div {
        div()
            .w_full()
            .child(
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
                    ),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(self.detail_pair(
                        "IP",
                        display_or(&self.snapshot.details.ip, "—"),
                        "Protocol",
                        display_or(&self.snapshot.details.protocol, "—"),
                    ))
                    .child(self.detail_pair(
                        "Profile",
                        self.profile_display(),
                        "Mode",
                        mode_label(self.snapshot.mode).to_string(),
                    )),
            )
    }

    /// Full-width label/value line, kept compact so the fixed 360x500 window
    /// can show every config field without scrolling.
    fn detail_row(&self, label: &'static str, value: String) -> Div {
        div()
            .h(px(13.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(10.5))
            .line_height(px(13.0))
            .child(
                div()
                    .w(px(46.0))
                    .flex_none()
                    .text_size(px(9.5))
                    .line_height(px(13.0))
                    .text_color(theme::muted())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(theme::text())
                    .child(value),
            )
    }

    /// Two compact label/value cells on one line.
    fn detail_pair(
        &self,
        left_label: &'static str,
        left_value: String,
        right_label: &'static str,
        right_value: String,
    ) -> Div {
        div()
            .h(px(13.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(self.detail_cell(left_label, left_value))
            .child(self.detail_cell(right_label, right_value))
    }

    fn detail_cell(&self, label: &'static str, value: String) -> Div {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(10.5))
            .line_height(px(13.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.5))
                    .line_height(px(13.0))
                    .text_color(theme::muted())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(theme::text())
                    .child(value),
            )
    }

    fn server_address(&self) -> String {
        match self.snapshot.mode {
            ConnectMode::Portal => self.portal_display(),
            ConnectMode::Gateway => {
                let gateway = self.effective_gateway();
                if gateway.is_empty() {
                    "Not configured".to_string()
                } else {
                    gateway
                }
            }
        }
    }

    /// Gateway as the TUI resolves it: the profile gateway, falling back to the
    /// portal host in direct-gateway mode.
    fn effective_gateway(&self) -> String {
        if !self.snapshot.gateway.trim().is_empty() {
            self.snapshot.gateway.clone()
        } else if self.snapshot.mode == ConnectMode::Gateway {
            self.snapshot.portal.clone()
        } else {
            String::new()
        }
    }

    fn gateway_label(&self) -> String {
        match self.snapshot.mode {
            ConnectMode::Portal => "Auto select".to_string(),
            ConnectMode::Gateway => {
                let gateway = self.effective_gateway();
                if gateway.is_empty() {
                    "Auto select".to_string()
                } else {
                    gateway
                }
            }
        }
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

    fn error_notice(&self) -> Option<Div> {
        let error = self.snapshot.error.as_ref()?;
        let tone = if self.state() == VpnState::Error {
            theme::error()
        } else {
            theme::warning()
        };

        Some(
            div()
                .mt(px(5.0))
                .w_full()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(9.5))
                .line_height(px(12.0))
                .text_color(tone)
                .child(ui::icon("icons/info.svg", 10.0, tone))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .child(error.clone()),
                ),
        )
    }

    fn primary_button(&self, cx: &mut Context<Self>) -> Div {
        let action = primary_action(self.state());
        let glyph = match action.command {
            Some(PrimaryCommand::CancelAuth) => "icons/x.svg",
            _ => "icons/power.svg",
        };
        let text_color = if action.enabled {
            theme::text()
        } else {
            theme::muted().alpha(0.65)
        };

        let (hint, hint_color) = if let Some(hint) = action.hint {
            let tone = if self.state() == VpnState::NoBackend {
                theme::warning()
            } else {
                theme::muted()
            };
            (hint.to_string(), tone)
        } else if self.snapshot.error.is_none() {
            match self.events.notice.as_ref() {
                Some(notice) => (
                    notice.text.clone(),
                    match notice.tone {
                        NoticeTone::Success => theme::success(),
                        NoticeTone::Warning => theme::warning(),
                        NoticeTone::Info => theme::muted(),
                    },
                ),
                None => (String::new(), theme::muted()),
            }
        } else {
            (String::new(), theme::muted())
        };

        div()
            .mt(px(7.0))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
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
                    .border_color(if action.enabled {
                        theme::border()
                    } else {
                        theme::border().alpha(0.6)
                    })
                    .bg(theme::surface_raised())
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(text_color)
                    .when(action.enabled, |this| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(theme::border().alpha(0.55)))
                            .on_click(cx.listener(Self::on_primary_click))
                    })
                    .child(ui::icon(glyph, 15.0, text_color))
                    .child(action.label),
            )
            .child(
                div()
                    .h(px(12.0))
                    .text_size(px(9.5))
                    .line_height(px(12.0))
                    .text_color(hint_color)
                    .text_center()
                    .truncate()
                    .child(hint),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .h(px(18.0))
            .child(
                div()
                    .id("home-about")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        this.help_open = true;
                        cx.notify();
                    }))
                    .child(ui::icon("icons/info.svg", 11.0, theme::muted()))
                    .child("About"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .text_size(px(10.0))
                    .text_color(if self.snapshot.installed {
                        theme::muted()
                    } else {
                        theme::warning()
                    })
                    .child(ui::dot(
                        4.0,
                        if self.snapshot.installed {
                            theme::success()
                        } else {
                            theme::warning()
                        },
                    ))
                    .child(div().truncate().child(self.backend_summary())),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(format!("v{}", gp_tui::VERSION)),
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
            .child(Self::menu_row(
                "menu-details",
                "icons/activity.svg",
                "Connection details",
                Some("Next wave"),
                false,
            ))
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
                        this.menu_open = false;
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
                    .on_click(cx.listener(|_, _, _, cx| cx.quit())),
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
                        cx.open_url("https://github.com/MD2SA/gp-arch");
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
            .top(px(-14.0))
            .left(px(-20.0))
            .w(px(400.0))
            .h(px(530.0))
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
            .top(px(-14.0))
            .left(px(-20.0))
            .w(px(400.0))
            .h(px(530.0))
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

    fn body(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(4.0))
            .child(self.status_orb())
            .child(self.state_title())
            .child(self.state_chip())
            .child(div().flex_1())
            .child(self.server_block())
            .when_some(self.error_notice(), |this, notice| this.child(notice))
            .child(self.primary_button(cx))
            .child(self.footer(cx).mt(px(5.0)))
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlays_open = self.menu_open || self.help_open;
        let sudo_open = self.events.prompt.is_some();
        let sudo_modal = self.sudo_modal(window, cx);

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .px(px(20.0))
            .pt(px(14.0))
            .pb(px(14.0))
            .track_focus(&self.root_focus)
            .child(self.header(cx))
            .child(self.body(cx))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.menu_open, |this| this.child(self.overflow_menu(cx)))
            .when(self.help_open, |this| this.child(self.help_card(cx)))
            .when(sudo_open, |this| this.child(sudo_modal))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_action_maps_every_state() {
        let connect = primary_action(VpnState::Disconnected);
        assert_eq!(connect.command, Some(PrimaryCommand::Connect));
        assert!(connect.enabled);
        assert_eq!(connect.label, "Connect");
        assert_eq!(
            primary_action(VpnState::Error).command,
            Some(PrimaryCommand::Connect)
        );
        assert_eq!(
            primary_action(VpnState::Unknown).command,
            Some(PrimaryCommand::Connect)
        );

        let no_backend = primary_action(VpnState::NoBackend);
        assert_eq!(no_backend.command, Some(PrimaryCommand::Connect));
        assert!(!no_backend.enabled);
        assert!(no_backend.hint.unwrap().contains("globalprotect"));

        let disconnect = primary_action(VpnState::Connected);
        assert_eq!(disconnect.command, Some(PrimaryCommand::Disconnect));
        assert!(disconnect.enabled);

        let cancel = primary_action(VpnState::WaitingBrowser);
        assert_eq!(cancel.command, Some(PrimaryCommand::CancelAuth));
        assert!(cancel.enabled);

        let sudo = primary_action(VpnState::WaitingSudo);
        assert_eq!(sudo.command, None);
        assert!(!sudo.enabled);

        for state in [VpnState::Connecting, VpnState::Disconnecting] {
            let working = primary_action(state);
            assert_eq!(working.command, None);
            assert!(!working.enabled);
        }
    }

    #[test]
    fn sudo_required_opens_the_prompt_and_errors_keep_it_open() {
        let mut events = HomeEvents::default();
        let change = events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[EngineEvent::SudoRequired {
                purpose: SudoPurpose::Connect,
            }],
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
        );
        assert_eq!(change, PromptChange::None);
        let prompt = events.prompt.as_ref().unwrap();
        assert_eq!(prompt.error.as_deref(), Some("incorrect password"));
        assert!(!prompt.busy);
        assert!(events.notice.is_none());

        // A later poll without events must not clear the error or prompt.
        assert_eq!(
            events.apply_update(VpnState::WaitingSudo, Some(SudoPurpose::Connect), &[]),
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
        let change = events.apply_update(VpnState::WaitingSudo, Some(SudoPurpose::Disconnect), &[]);

        assert_eq!(change, PromptChange::Opened);
        assert_eq!(
            events.prompt.as_ref().unwrap().purpose,
            SudoPurpose::Disconnect
        );
    }

    #[test]
    fn leaving_waiting_sudo_closes_the_prompt() {
        let mut events = HomeEvents::default();
        events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[EngineEvent::SudoRequired {
                purpose: SudoPurpose::Connect,
            }],
        );

        let change = events.apply_update(
            VpnState::Connected,
            None,
            &[
                EngineEvent::StateChanged(VpnState::Connected),
                EngineEvent::Connected,
            ],
        );

        assert_eq!(change, PromptChange::Closed);
        assert!(events.prompt.is_none());
        assert_eq!(
            events.notice.as_ref().map(|notice| notice.text.as_str()),
            Some("Tunnel connected")
        );
    }

    #[test]
    fn logs_are_collected_and_capped() {
        let mut events = HomeEvents::default();
        for index in 0..MAX_LOG_LINES + 5 {
            let event = EngineEvent::Log(format!("line {index}"));
            events.apply_update(VpnState::Disconnected, None, &[event]);
        }

        assert_eq!(events.logs.len(), MAX_LOG_LINES);
        assert_eq!(events.logs.first().unwrap(), "line 5");
        assert_eq!(events.logs.last().unwrap(), "line 204");
    }

    #[test]
    fn semantic_events_become_notices() {
        let mut events = HomeEvents::default();
        events.apply_update(VpnState::WaitingBrowser, None, &[EngineEvent::AuthStarted]);
        assert_eq!(
            events.notice.as_ref().map(|notice| notice.text.as_str()),
            Some("Browser sign-in started")
        );

        events.apply_update(VpnState::Disconnected, None, &[EngineEvent::Disconnected]);
        assert_eq!(
            events.notice.as_ref().map(|notice| notice.text.as_str()),
            Some("Disconnected")
        );
    }
}
