//! Application state, event handling and backend actions.

use crate::client::{self, Backend, BackendPreference, Details, Snapshot};
use crate::clock;
use crate::config::{normalize_server, ClientOs, Config, ConnectMode, ConnectTarget};
use crate::connection::Connection;
pub use crate::connection::SudoAction;
pub use crate::model::{Field, Page, VpnState};
use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;
use std::collections::VecDeque;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const MAX_LOGS: usize = 300;

/// Poll cadence while a tunnel is up or a connection change is in progress.
const POLL_ACTIVE: Duration = Duration::from_secs(2);
/// Poll cadence for an idle status screen, which shows a live snapshot age.
const POLL_IDLE_STATUS: Duration = Duration::from_secs(5);
/// Poll cadence for everything else; the other pages do not show snapshot
/// age or connection details.
const POLL_IDLE: Duration = Duration::from_secs(15);

/// How often the run loop should refresh the status snapshot.
fn poll_interval(state: VpnState, page: Page) -> Duration {
    if state.is_active() {
        POLL_ACTIVE
    } else if page == Page::Status {
        POLL_IDLE_STATUS
    } else {
        POLL_IDLE
    }
}

mod actions;
mod config;
mod input;
mod messages;
mod profiles;

#[cfg(test)]
mod tests;

pub enum Msg {
    Snapshot(u64, u64, Snapshot),
    GpclientAuth(u64, Result<client::AuthResult, String>),
    GpclientDisconnected(u64, Result<(), String>),
    SudoAuth(u64, Result<(), String>),
    ConnectDone(u64, Result<Vec<String>, String>),
    DisconnectDone(u64, Result<Vec<String>, String>),
    GpaStarted(u64, Result<(), String>),
    LogCollected(u64, Result<String, String>),
    DiagnosticsDone(Result<std::path::PathBuf, String>),
    SslOnlyLoaded(u64, Result<bool, String>),
    SslOnlySet(u64, Result<bool, String>),
}

pub(super) fn normalize_portal(value: &str) -> String {
    normalize_server(value)
}

/// Command-line overrides. They are deliberately kept out of `Config` so a
/// one-shot `--gateway` cannot be persisted by a later config save.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub mode: Option<ConnectMode>,
    pub gateway: Option<String>,
}

pub(super) fn systemctl_state(args: &[&str]) -> String {
    let output = Command::new("timeout")
        .env("LC_ALL", "C")
        .args(["-k", "2s", "5s", "systemctl"])
        .args(args)
        .output();
    output
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|_| "unavailable".to_string())
}

pub enum Modal {
    None,
    Help,
    About,
    Quit,
    DeleteProfile(String),
    Edit(Field),
    RenameProfile,
    Search,
    Sudo(SudoPrompt),
}

/// Server settings rows grouped for display. The numbers are the canonical
/// `config_index` values; grouping only changes presentation and navigation
/// order, never the field a row edits.
pub(crate) const CONFIG_SECTIONS: [(&str, &[usize]); 3] = [
    ("Connection", &[0, 2, 3, 4]),
    ("Identity", &[1]),
    ("Backend", &[5, 6]),
];

/// Flattened display order for the sections above. Keep it in sync with
/// `CONFIG_SECTIONS`.
pub(crate) const CONFIG_ROW_ORDER: [usize; 7] = [0, 2, 3, 4, 1, 5, 6];

/// Neighbour of `index` in the grouped settings display order.
pub(crate) fn config_row_neighbor(index: usize, forward: bool) -> usize {
    let position = CONFIG_ROW_ORDER
        .iter()
        .position(|row| *row == index)
        .unwrap_or(0);
    let next = if forward {
        (position + 1) % CONFIG_ROW_ORDER.len()
    } else {
        (position + CONFIG_ROW_ORDER.len() - 1) % CONFIG_ROW_ORDER.len()
    };
    CONFIG_ROW_ORDER[next]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Success,
    Info,
    Warning,
    Error,
}

/// Password prompt shown inside the TUI. The password is kept as bytes so it
/// can be overwritten before release; it is never written to disk or logs.
pub struct SudoPrompt {
    pub password: Vec<u8>,
    pub error: Option<String>,
    pub inflight: bool,
}

impl SudoPrompt {
    pub(crate) fn new() -> Self {
        Self {
            password: Vec::new(),
            error: None,
            inflight: false,
        }
    }

    pub fn push_char(&mut self, character: char) {
        let mut buffer = [0u8; 4];
        self.password
            .extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
    }

    pub fn pop_char(&mut self) {
        if let Ok(text) = std::str::from_utf8(&self.password) {
            if let Some((index, _)) = text.char_indices().next_back() {
                self.password.truncate(index);
            }
        } else if !self.password.is_empty() {
            self.password.pop();
        }
    }
}

impl Drop for SudoPrompt {
    fn drop(&mut self) {
        self.password.fill(0);
    }
}

/// Quit cleanup that runs on a worker. The UI keeps running until the worker
/// reports back so a failure is visible and a live tunnel is never abandoned
/// silently.
pub(super) struct PendingQuit {
    pub signal: bool,
    pub started: Instant,
}

pub struct App {
    pub cfg: Config,
    options: LaunchOptions,
    pending_connect_target: Option<ConnectTarget>,
    pub preference: BackendPreference,
    pub backend: Backend,
    pub connection: Connection,
    pub details: Details,
    pub gpa_active: bool,
    pub installed: bool,
    pub error: Option<String>,
    pub logs: VecDeque<String>,
    pub last_snapshot: Option<Instant>,
    pub log_collect_inflight: bool,
    pub poll_inflight: bool,
    poll_epoch: u64,
    poll_now: bool,
    last_poll: Instant,
    pub modal: Modal,
    pub page: Page,
    pub config_index: usize,
    pub profile_index: usize,
    pub log_follow: bool,
    pub log_wrap: bool,
    pub log_search: Option<String>,
    pub log_from_bottom: usize,
    pub should_quit: bool,
    pub ssl_only: Option<bool>,
    pub ssl_only_inflight: bool,
    ssl_only_attempted: bool,
    last_page: Page,
    pub diagnostics_inflight: bool,
    pub input: String,
    pub tick: u64,
    pub gpclient_log: Option<std::path::PathBuf>,
    notice: Option<(String, NoticeKind, Instant)>,
    pending_quit: Option<PendingQuit>,
    sudo_prompt_pending: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl App {
    pub fn new(cfg: Config) -> Self {
        Self::new_with_options(cfg, LaunchOptions::default())
    }

    pub fn new_with_options(mut cfg: Config, options: LaunchOptions) -> Self {
        let (tx, rx) = mpsc::channel();
        let preference = BackendPreference::parse(cfg.backend());
        cfg.set_backend(preference.as_str().to_string());
        let backend = client::detect_backend(preference);
        let mut app = Self {
            cfg,
            options,
            pending_connect_target: None,
            preference,
            backend,
            connection: Connection::new(if backend == Backend::None {
                VpnState::NoBackend
            } else {
                VpnState::Unknown
            }),
            details: Details::default(),
            gpa_active: false,
            installed: backend != Backend::None,
            error: None,
            logs: VecDeque::new(),
            last_snapshot: None,
            log_collect_inflight: false,
            poll_inflight: false,
            poll_epoch: 0,
            // The first snapshot is fetched immediately, regardless of the
            // current page or how recently the machine booted.
            poll_now: true,
            last_poll: Instant::now(),
            modal: Modal::None,
            page: Page::Status,
            config_index: 0,
            profile_index: 0,
            log_follow: true,
            log_wrap: false,
            log_search: None,
            log_from_bottom: 0,
            should_quit: false,
            ssl_only: None,
            ssl_only_inflight: false,
            ssl_only_attempted: false,
            last_page: Page::Status,
            diagnostics_inflight: false,
            input: String::new(),
            tick: 0,
            gpclient_log: None,
            notice: None,
            pending_quit: None,
            sudo_prompt_pending: false,
            tx,
            rx,
        };
        app.push_log(format!(
            "gp-tui v{} — unofficial GlobalProtect TUI",
            env!("CARGO_PKG_VERSION")
        ));
        app.push_log(format!("backend: {}", backend.label()));
        app.push_log(format!(
            "preference: {} (press 'b' to cycle)",
            app.preference.as_str()
        ));
        app.push_log("1 home · 2 servers · 3 logs · c connect · d disconnect · q quit");
        if app.options.mode.is_some() || app.options.gateway.is_some() {
            app.push_log(format!(
                "CLI override: mode={} gateway={}",
                app.effective_mode().as_str(),
                app.effective_gateway()
            ));
        }
        let gateway_ready =
            app.effective_mode() == ConnectMode::Gateway && !app.effective_gateway().is_empty();
        if app.cfg.portal().trim().is_empty() && !gateway_ready {
            app.push_log("no portal configured; enter one and press Enter");
            app.begin_edit(Field::Portal);
        }
        app
    }

    pub fn state(&self) -> VpnState {
        self.connection.state()
    }

    pub(super) fn effective_mode(&self) -> ConnectMode {
        self.cfg.effective_mode(self.options.mode)
    }

    pub(super) fn effective_gateway(&self) -> String {
        self.cfg.effective_gateway(self.options.gateway.as_deref())
    }

    pub(super) fn connect_target(&self) -> Result<ConnectTarget, String> {
        self.cfg
            .connect_target(self.effective_mode(), self.options.gateway.as_deref())
    }

    pub fn mode_display(&self) -> String {
        let label = self.effective_mode().label();
        if self.options.mode.is_some() {
            format!("{label} (CLI override)")
        } else {
            label.to_string()
        }
    }

    pub fn gateway_display(&self) -> String {
        let gateway = self.effective_gateway();
        let display = if gateway.is_empty() {
            "(not set)".to_string()
        } else if gateway == normalize_server(self.cfg.gateway()) {
            gateway
        } else {
            format!("{gateway} (same as portal)")
        };
        if self.options.gateway.is_some() {
            format!("{display} (CLI override)")
        } else {
            display
        }
    }

    pub fn client_os(&self) -> ClientOs {
        self.cfg.client_os()
    }

    pub(super) fn clear_pending_connect_target(&mut self) {
        self.pending_connect_target = None;
    }

    pub fn report_startup_warning(&mut self, warning: String) {
        self.push_log(format!("config warning: {warning}"));
        self.set_notice_kind("Config warning; see logs", NoticeKind::Warning);
    }

    pub fn run(&mut self, terminal: &mut DefaultTerminal, shutdown: Arc<AtomicBool>) -> Result<()> {
        let mut terminal_usable = true;

        loop {
            if shutdown.load(Ordering::Relaxed) {
                self.shutdown_from_signal();
                if self.should_quit && self.pending_quit.is_none() {
                    break;
                }
            }
            self.track_page_change();
            self.sync_sudo_prompt();
            self.reap_gpclient();
            self.clear_notice();
            self.check_auth_timeout();
            self.check_pending_quit_timeout();
            if terminal_usable && self.pending_quit.is_none() {
                self.maybe_load_ssl_only();
            }
            if terminal_usable {
                if let Err(error) = terminal.draw(|frame| crate::ui::draw(frame, self)) {
                    terminal_usable = false;
                    self.push_log(format!("terminal draw failed: {error}"));
                    self.shutdown_from_signal();
                    if self.should_quit && self.pending_quit.is_none() {
                        break;
                    }
                }
            }

            while let Ok(message) = self.rx.try_recv() {
                self.handle_msg(message);
            }

            if self.should_quit {
                break;
            }

            if terminal_usable {
                let poll_timeout = if self.pending_quit.is_some() {
                    Duration::from_millis(50)
                } else {
                    Duration::from_millis(200)
                };
                let event = event::poll(poll_timeout).and_then(|ready| {
                    if ready {
                        event::read().map(Some)
                    } else {
                        Ok(None)
                    }
                });
                match event {
                    Ok(Some(Event::Key(key))) => {
                        if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
                            && self.handle_key(key)
                        {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        terminal_usable = false;
                        self.push_log(format!("terminal read failed: {error}"));
                        self.shutdown_from_signal();
                        if self.should_quit && self.pending_quit.is_none() {
                            break;
                        }
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(50));
            }

            // A key can change the page after the top-of-loop check. Notice it
            // before scheduling so entering Status produces one poll, not one
            // on the new page plus a queued immediate one.
            self.track_page_change();
            let can_poll = terminal_usable && self.pending_quit.is_none();
            if self.poll_due(can_poll) {
                self.spawn_refresh();
            }

            self.tick = self.tick.wrapping_add(1);
        }

        Ok(())
    }

    fn reap_gpclient(&mut self) {
        let was_waiting_sudo = self.connection.sudo_action().is_some();
        let pending_signal = self
            .pending_quit
            .as_ref()
            .is_some_and(|pending| pending.signal);
        let status = self.connection.reap_child();
        let Some(status) = status else {
            return;
        };

        self.push_log(format!("gpclient exited: {status}"));
        if !status.success() {
            let log = self
                .gpclient_log
                .as_ref()
                .map(|path| format!("; see {}", path.display()))
                .unwrap_or_default();
            self.error = Some(format!("gpclient exited with {status}{log}"));
        }
        if self.pending_quit.is_some() && (was_waiting_sudo || pending_signal) {
            if was_waiting_sudo {
                // The prompt can no longer act on a dead helper. Remove it
                // before resolving the pending quit.
                self.take_sudo_prompt();
                let _ = self.connection.cancel_sudo();
            }
            if self.connection.has_child() {
                return;
            }
            if pending_signal {
                self.push_log("quit cleanup finished after gpclient exited".to_string());
                self.finish_pending_quit();
            } else {
                self.fail_pending_quit();
            }
        }
    }

    pub(super) fn push_log(&mut self, message: impl Into<String>) {
        let message = message.into();
        // Stamp on arrival: lines read from gpclient.log have no reliable time
        // of their own, and the user watches the TUI in real time.
        let stamp = clock::timestamp();
        for line in message.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            self.logs.push_back(format!("{stamp} {line}"));
            while self.logs.len() > MAX_LOGS {
                self.logs.pop_front();
            }
        }
    }

    /// Time since the last status snapshot was applied, if any.
    pub fn refresh_age(&self) -> Option<Duration> {
        self.last_snapshot.map(|at| at.elapsed())
    }

    fn track_page_change(&mut self) {
        if self.page == self.last_page {
            return;
        }
        self.last_page = self.page;
        if self.page == Page::Status {
            // The status screen may have aged while the user was elsewhere.
            self.poll_now = true;
        }
        if self.page == Page::Config {
            self.ssl_only_attempted = false;
        }
    }

    /// Whether the run loop should start a poll now. An immediate request is
    /// only consumed once a poll can actually start, so a navigation refresh
    /// is not lost while a poll is in flight or a quit is pending.
    fn poll_due(&mut self, can_poll: bool) -> bool {
        if !can_poll || self.poll_inflight {
            return false;
        }
        std::mem::take(&mut self.poll_now)
            || self.last_poll.elapsed() >= poll_interval(self.state(), self.page)
    }

    pub(super) fn spawn_refresh(&mut self) {
        if self.poll_inflight {
            return;
        }
        self.poll_inflight = true;
        // A started poll satisfies any queued immediate request and becomes
        // the new cadence anchor, including polls started by actions or `r`.
        self.poll_now = false;
        self.last_poll = Instant::now();
        self.poll_epoch = self.poll_epoch.wrapping_add(1);
        let epoch = self.poll_epoch;
        let connection_epoch = self.connection.epoch();
        let tx = self.tx.clone();
        let preference = self.preference;
        thread::spawn(move || {
            let snapshot = client::snapshot(preference);
            let _ = tx.send(Msg::Snapshot(epoch, connection_epoch, snapshot));
        });
    }
}
