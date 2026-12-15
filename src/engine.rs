//! State and connection engine shared by the GPUI app and future frontends.
//!
//! The engine owns a [`Config`], resolves the backend preference exactly like
//! the TUI, polls a fresh [`Snapshot`] into a UI-friendly
//! [`EngineSnapshot`] and drives the same `gpauth`/`gpclient`/sudo actions in
//! worker threads. Results are fed back through queued [`EngineEvent`]s that a
//! frontend drains with [`Engine::take_events`]; no GPUI (or terminal) type
//! appears in this module.
//!
//! # Session lifecycle
//!
//! On top of connect/disconnect the engine tracks the session itself:
//!
//! - **Expiry.** When the backend reports a lifetime ([`VpnBackend::session_info`];
//!   gpclient 3.x logs it, the official CLI does not) the snapshot carries
//!   [`EngineSnapshot::session_expires_at`] and the engine emits
//!   [`EngineEvent::SessionExpiring`] once at ~10 minutes and once at ~2
//!   minutes before expiry. [`Engine::extend_session`] cannot extend in place
//!   (no backend exposes that), so it re-authenticates: disconnect, then sign
//!   in again.
//! - **Recovery actions.** [`Engine::retry`], [`Engine::switch_gateway`] and
//!   [`Engine::clear_credentials_and_retry`] tear down any tracked tunnel first
//!   and reconnect once it is gone ([`EngineEvent::Reconnecting`]).
//! - **Auto-reconnect** (opt-in, [`SessionSettings::auto_reconnect`]). After a
//!   tunnel that reached Connected drops without the user asking, the engine
//!   schedules attempts with [`session::RECONNECT_DELAYS`] backoff
//!   ([`EngineEvent::ReconnectScheduled`], [`EngineEvent::ReconnectGaveUp`]).
//!   Any user Disconnect/Cancel disarms it ([`EngineEvent::ReconnectCancelled`]);
//!   cancellation itself still goes through the unchanged cancel paths.
//! - **Network/resume** (opt-in, [`SessionSettings::reconnect_on_network_change`]).
//!   Frontends forward [`SystemEvent`]s to [`Engine::handle_system_event`]; a
//!   dropped session reconnects right away when the network returns or the
//!   machine resumes.
//!
//! [`VpnBackend::session_info`]: backend::VpnBackend::session_info
//! [`SessionSettings::auto_reconnect`]: crate::session::SessionSettings::auto_reconnect
//! [`SessionSettings::reconnect_on_network_change`]: crate::session::SessionSettings::reconnect_on_network_change

use crate::backend::{
    self, AuthResult, Backend, BackendPreference, BackendSet, Details, GpclientStart, Snapshot,
};
use crate::config::{normalize_server, ClientOs, Config, ConnectMode, ConnectTarget};
use crate::connection::{AuthCancelReason, ChildGuard, Connection, ReconcileOutcome, SudoAction};
use crate::model::VpnState;
use crate::platform::SystemEvent;
use crate::session::{
    self, CredentialClearReport, ExpiryWarning, GatewayInfo, ReconnectReason, SessionInfo,
    MAX_RECONNECT_ATTEMPTS,
};
use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How long a browser/SAML authentication may run before the engine cancels it,
/// matching the TUI run loop.
const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
/// If a cancelled authentication worker never confirms exit, force the local
/// state back to Disconnected so the UI cannot stay stuck on "Cancelling…".
const AUTH_CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
/// A drop noticed this soon after resume counts as caused by the suspend.
const RESUME_RECONNECT_WINDOW: Duration = Duration::from_secs(120);

/// Everything a frontend needs to render the current state.
///
/// Values are plain owned data so the snapshot can be cloned into UI state
/// without holding locks or borrowing the engine.
#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub state: VpnState,
    pub backend_label: &'static str,
    pub preference: BackendPreference,
    pub installed: bool,
    pub active_profile: String,
    pub portal: String,
    pub mode: ConnectMode,
    pub gateway: String,
    /// Gateway chosen for portal mode; empty means auto select.
    pub selected_gateway: String,
    pub client_os: ClientOs,
    pub username: String,
    pub details: Details,
    pub gpa_active: bool,
    pub error: Option<String>,
    /// True while an owned tunnel child is still tracked after the last state
    /// change. A frontend should offer Disconnect even when the visible state
    /// is Error if this is set.
    pub has_child: bool,
    /// True after cancellation of an in-flight authentication has been
    /// requested and until the worker confirms that the auth process exited or
    /// the engine resets/starts a new authentication.
    pub auth_cancelling: bool,
    /// When the gateway ends the current session, if the backend reports it.
    pub session_expires_at: Option<SystemTime>,
    /// Pending reconnect (user recovery action or auto-reconnect backoff).
    pub reconnect: Option<ReconnectStatus>,
    /// Gateways seen for this portal: backend log, configured gateway and the
    /// portal host. Used by "Switch gateway".
    pub known_gateways: Vec<GatewayInfo>,
    /// Whether the active backend can connect to a chosen gateway.
    pub can_switch_gateway: bool,
    /// Whether the active backend owns sign-in caches gp-tui can clear.
    pub can_clear_credentials: bool,
}

/// A reconnect the engine will start on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectStatus {
    pub reason: ReconnectReason,
    /// 1-based auto-reconnect attempt; 0 for user-requested reconnects.
    pub attempt: u32,
    pub max_attempts: u32,
    /// When the attempt starts; `None` while the old tunnel is still being
    /// torn down.
    pub at: Option<Instant>,
}

impl EngineSnapshot {
    /// Snapshot for a freshly loaded config, before the first refresh.
    ///
    /// Without a live status the state is `NoBackend` when detection found
    /// nothing and `Unknown` otherwise. Call [`Engine::refresh`] for the real
    /// state.
    pub fn from_config(config: &Config, preference: BackendPreference, backend: Backend) -> Self {
        let state = if backend == Backend::None {
            VpnState::NoBackend
        } else {
            VpnState::Unknown
        };
        Self {
            state,
            backend_label: backend.label(),
            preference,
            installed: backend != Backend::None,
            active_profile: active_profile_name(config),
            portal: config.portal().to_string(),
            mode: config.mode(),
            gateway: config.gateway().to_string(),
            selected_gateway: config.options().selected_gateway,
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
            has_child: false,
            auth_cancelling: false,
            session_expires_at: None,
            reconnect: None,
            known_gateways: Vec::new(),
            can_switch_gateway: false,
            can_clear_credentials: false,
        }
    }

    /// Pure mapping from a backend snapshot; used by [`Engine::refresh`] and
    /// directly by tests that cannot rely on a host backend.
    pub fn from_client_snapshot(
        config: &Config,
        preference: BackendPreference,
        snapshot: &Snapshot,
    ) -> Self {
        Self {
            state: VpnState::from_snapshot(&snapshot.status),
            backend_label: snapshot.backend.label(),
            preference,
            installed: snapshot.installed,
            active_profile: active_profile_name(config),
            portal: config.portal().to_string(),
            mode: config.mode(),
            gateway: config.gateway().to_string(),
            selected_gateway: config.options().selected_gateway,
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: snapshot.details.clone(),
            gpa_active: snapshot.gpa_active,
            error: snapshot.error.clone(),
            has_child: false,
            auth_cancelling: false,
            session_expires_at: None,
            reconnect: None,
            known_gateways: Vec::new(),
            can_switch_gateway: false,
            can_clear_credentials: false,
        }
    }
}

fn active_profile_name(config: &Config) -> String {
    config
        .active_profile()
        .map(|profile| profile.name.clone())
        .unwrap_or_default()
}

/// Why the free backend needs a sudo password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SudoPurpose {
    Connect,
    Disconnect,
}

impl SudoPurpose {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Disconnect => "disconnect",
        }
    }
}

impl From<SudoAction> for SudoPurpose {
    fn from(action: SudoAction) -> Self {
        match action {
            SudoAction::Connect => Self::Connect,
            // The GPUI app has no quit-time prompt; a pending quit is handled
            // as a disconnect.
            SudoAction::Disconnect | SudoAction::Quit => Self::Disconnect,
        }
    }
}

/// One queued change for the frontend. Drained with [`Engine::take_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    /// A browser/SAML authentication worker was started.
    AuthStarted,
    /// The free backend needs a sudo password before it can continue.
    SudoRequired {
        purpose: SudoPurpose,
    },
    Connected,
    Disconnected,
    Error(String),
    Log(String),
    StateChanged(VpnState),
    /// The session ends soon. Emitted once per level: at <= 10 minutes and at
    /// <= 2 minutes remaining (only the most urgent level when first seen
    /// late).
    SessionExpiring {
        warning: ExpiryWarning,
        expires_at: SystemTime,
    },
    /// An auto-reconnect attempt was scheduled after an unexpected drop.
    ReconnectScheduled {
        reason: ReconnectReason,
        attempt: u32,
        delay: Duration,
    },
    /// The engine is starting a reconnect now (recovery action, backoff
    /// timer, network return or resume). `attempt` is 0 for user actions.
    Reconnecting {
        reason: ReconnectReason,
        attempt: u32,
    },
    /// Auto-reconnect stopped after `attempts` failed attempts.
    ReconnectGaveUp {
        attempts: u32,
    },
    /// A pending reconnect was dropped because the user disconnected or
    /// cancelled.
    ReconnectCancelled,
    /// Cached sign-in data was cleared (`removed` items, `failed` items).
    CredentialsCleared {
        removed: usize,
        failed: usize,
    },
}

/// A reconnect to start once its time comes (or the old tunnel is gone).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlannedReconnect {
    reason: ReconnectReason,
    attempt: u32,
    gateway: Option<String>,
}

/// Session lifecycle state layered on top of [`Connection`].
#[derive(Debug, Default)]
struct Lifecycle {
    /// The user asked for a connection and has not disconnected/cancelled
    /// since. Auto/network reconnects only run while armed.
    armed: bool,
    /// The armed session reached Connected at least once.
    established: bool,
    /// Last auto-reconnect attempt number in the current drop cycle.
    attempt: u32,
    /// Gateway chosen through "Switch gateway"; reused by later reconnects
    /// until the user starts a fresh Connect.
    gateway_override: Option<String>,
    /// Reconnect waiting for the current tunnel teardown to finish.
    after_teardown: Option<PlannedReconnect>,
    /// Reconnect waiting for its start time.
    scheduled: Option<(Instant, PlannedReconnect)>,
    session: Option<SessionInfo>,
    /// Most urgent expiry warning already emitted for `session`.
    warned: Option<ExpiryWarning>,
    known_gateways: Vec<GatewayInfo>,
    gateways_loaded_for: Option<VpnState>,
    /// Last resume from suspend, so a drop noticed shortly after it
    /// reconnects immediately instead of waiting for backoff.
    resumed_at: Option<Instant>,
}

enum WorkerMessage {
    GpclientAuth(u64, Result<AuthResult, String>),
    SudoAuth(u64, Result<(), String>),
    GpclientDisconnected(u64, Result<(), String>),
    OfficialConnect(u64, Result<Vec<String>, String>),
    OfficialDisconnect(u64, Result<Vec<String>, String>),
}

/// Owner of the config, the latest backend snapshot and the connection actions.
///
/// The state machine is the same [`Connection`] the TUI uses. Browser and sudo
/// actions run in worker threads and report through a private channel; call
/// [`Engine::take_events`] from the UI timer to process their results and drain
/// the queued events.
pub struct Engine {
    config: Config,
    preference: BackendPreference,
    backend: Backend,
    backends: BackendSet,
    snapshot: EngineSnapshot,
    connection: Connection,
    pending_connect_target: Option<ConnectTarget>,
    sudo_inflight: Option<u64>,
    events: VecDeque<EngineEvent>,
    worker_tx: Sender<WorkerMessage>,
    worker_rx: Receiver<WorkerMessage>,
    lifecycle: Lifecycle,
}

impl fmt::Debug for Engine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Engine")
            .field("config", &self.config)
            .field("preference", &self.preference)
            .field("backend", &self.backend)
            .field("snapshot", &self.snapshot)
            .field("state", &self.connection.state())
            .field("pending_events", &self.events.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Do not leave a gpauth/globalprotect worker running with no frontend
        // to report to. The child tunnel is terminated by ChildGuard on drop.
        let _ = self.connection.cancel_auth();
    }
}

impl Engine {
    /// Load the config and detect the backend. No backend command is run until
    /// [`Engine::refresh`] or one of the connection actions is called.
    pub fn new(config: Config) -> Self {
        Self::with_backends(config, BackendSet::system())
    }

    /// Like [`Engine::new`] with explicit backends. Tests and alternative
    /// frontends inject [`backend::FakeBackend`]s or other [`VpnBackend`]
    /// implementations here.
    ///
    /// [`VpnBackend`]: backend::VpnBackend
    pub fn with_backends(config: Config, backends: BackendSet) -> Self {
        let preference = BackendPreference::parse(config.backend());
        let backend = backends.detect(preference);
        let snapshot = EngineSnapshot::from_config(&config, preference, backend);
        let connection = Connection::new(snapshot.state);
        let (worker_tx, worker_rx) = mpsc::channel();
        Self {
            config,
            preference,
            backend,
            backends,
            snapshot,
            connection,
            pending_connect_target: None,
            sudo_inflight: None,
            events: VecDeque::new(),
            worker_tx,
            worker_rx,
            lifecycle: Lifecycle::default(),
        }
    }

    /// Process finished workers, reap a dead tunnel and then poll the backend
    /// once. The new status is reconciled with any local action in progress, so
    /// a stale poll cannot regress `WaitingBrowser`, `WaitingSudo`,
    /// `Connecting` or `Disconnecting`.
    pub fn refresh(&mut self) {
        self.pump();
        let snapshot = self.backends.snapshot(self.preference);
        self.apply_client_snapshot(snapshot);
        self.refresh_session_details();
    }

    /// Latest snapshot; cheap to clone for UI state.
    pub fn snapshot(&self) -> &EngineSnapshot {
        &self.snapshot
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn preference(&self) -> BackendPreference {
        self.preference
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Purpose of the currently open sudo prompt, if any.
    pub fn sudo_purpose(&self) -> Option<SudoPurpose> {
        self.connection.sudo_action().map(SudoPurpose::from)
    }

    /// Start connecting with the detected backend. Free-backend credentials are
    /// obtained with `gpauth`; the official backend runs `globalprotect`.
    pub fn connect(&mut self) {
        if self.connection.is_active() || self.connection.has_child() {
            self.push_log("already connected or busy");
            return;
        }
        // A fresh user connect starts a new session: forget any pending
        // reconnect, backoff counter and switched gateway.
        self.lifecycle.after_teardown = None;
        self.lifecycle.scheduled = None;
        self.lifecycle.attempt = 0;
        self.lifecycle.established = false;
        self.lifecycle.gateway_override = None;
        self.lifecycle.armed = true;
        self.begin_connect();
        self.sync_lifecycle_fields();
    }

    fn begin_connect(&mut self) {
        match self.backend {
            Backend::Gpclient => self.start_gpclient_auth(),
            Backend::Official => self.start_official_connect(),
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    /// Disconnect with the detected backend. Sudo may be requested through a
    /// [`EngineEvent::SudoRequired`] event when credentials expired.
    pub fn disconnect(&mut self) {
        self.disarm_reconnect();
        if self.connection.state().is_busy() {
            self.push_log("already connecting or disconnecting");
            return;
        }
        match self.backend {
            Backend::Gpclient => self.start_gpclient_disconnect(),
            Backend::Official => self.start_official_disconnect(),
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    /// Cancel an in-flight browser/SAML authentication, a pending sudo prompt
    /// or an in-progress tunnel startup. Authentication cancellation is
    /// confirmed by the worker before the state moves back for a real
    /// `gpauth`/`globalprotect` process; a snapshot-only `WaitingBrowser` state
    /// clears immediately. A `Connecting` state with a tracked child is stopped
    /// immediately; a poll-derived `Connecting` state without a child starts
    /// the backend disconnect path.
    pub fn cancel_auth(&mut self) {
        // A user cancel always wins over any pending or future reconnect; the
        // cancellation paths below are unchanged.
        self.disarm_reconnect();
        if self.connection.sudo_action().is_some() {
            self.connection.cancel_sudo();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.push_log("sudo authentication cancelled");
            self.sync_state();
            return;
        }
        if self.connection.auth_cancel_reason().is_some() {
            // Cancellation is already in flight. Keep the snapshot flag
            // coherent without logging or transitioning a second time.
            if self.snapshot.auth_cancelling != self.connection.is_auth_cancelling() {
                self.sync_state();
            }
            return;
        }

        match self.connection.state() {
            VpnState::Connecting if self.connection.has_child() => {
                if let Some(report) = self.connection.cancel_connecting_with_report() {
                    self.pending_connect_target = None;
                    self.sudo_inflight = None;
                    self.push_log("Connection cancelled");
                    self.sync_state();
                    if !report.survivors.is_empty() {
                        let pids = report
                            .survivors
                            .iter()
                            .map(|identity| identity.pid.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let message = format!(
                            "gpclient process {pids} survived cancellation; stop it manually or retry"
                        );
                        self.push_log(message.clone());
                        self.set_error(message);
                    }
                }
                return;
            }
            VpnState::Connecting => {
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                match self.backend {
                    Backend::Gpclient => {
                        // Remember the verified tunnel process before asking
                        // the backend to disconnect so stale polls for it
                        // cannot bounce the UI back to Connecting.
                        self.connection.suppress_stale_polls();
                        self.push_log("Cancelling connection...");
                        self.start_gpclient_disconnect();
                    }
                    Backend::Official => {
                        self.push_log("Cancelling connection...");
                        self.start_official_disconnect();
                    }
                    Backend::None => {
                        self.connection.disconnected();
                        self.push_log("Connection cancelled");
                        self.sync_state();
                    }
                }
                return;
            }
            VpnState::Disconnecting => return,
            _ => {}
        }

        let previous = self.connection.state();
        let requested = self.connection.cancel_auth();
        if requested.is_none() && self.connection.auth_cancel_reason().is_none() {
            if self.connection.state() != previous {
                self.pending_connect_target = None;
                self.push_log("Authentication cancelled");
                self.sync_state();
            }
            return;
        }
        self.push_log("Cancelling authentication...");
        self.sync_state();
    }

    /// Hand a sudo password to the worker. The password is consumed and zeroed
    /// after `sudo -S -v` finishes; the engine never stores it.
    ///
    /// Returns immediately with a validation error when no prompt is open, a
    /// previous attempt is still running, or the password is empty.
    pub fn submit_sudo(&mut self, password: impl Into<Vec<u8>>) -> Result<(), String> {
        let mut password = password.into();
        if self.connection.sudo_action().is_none() {
            password.fill(0);
            return Err("no sudo prompt is active".to_string());
        }
        if self.sudo_inflight.is_some() {
            password.fill(0);
            return Err("sudo authentication is already running".to_string());
        }
        if password.is_empty() {
            password.fill(0);
            return Err("password cannot be empty".to_string());
        }

        self.clear_error();
        let epoch = self.connection.begin_sudo_auth();
        self.sudo_inflight = Some(epoch);
        self.push_log("authenticating sudo...");
        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .sudo_authenticate(&password)
                .map_err(|error| error.to_string());
            password.fill(0);
            let _ = tx.send(WorkerMessage::SudoAuth(epoch, result));
        });
        Ok(())
    }

    /// Process worker results and return every queued event. Call this from the
    /// UI timer; it never runs a backend command itself.
    pub fn take_events(&mut self) -> Vec<EngineEvent> {
        self.pump();
        self.events.drain(..).collect()
    }

    /// Swap in a config that was edited elsewhere (for future settings writes).
    ///
    /// Re-detects the backend and rebuilds the config-derived part of the
    /// snapshot. An idle engine drops its live status and starts from the new
    /// config; an active connection keeps its state, tracked child and details
    /// so editing settings cannot silently kill a tunnel.
    pub fn replace_config(&mut self, config: Config) {
        let previous_state = self.snapshot.state;
        let active = self.connection.is_active() || self.connection.has_child();
        self.config = config;
        self.preference = BackendPreference::parse(self.config.backend());
        self.backend = self.backends.detect(self.preference);

        let mut snapshot = EngineSnapshot::from_config(&self.config, self.preference, self.backend);
        if active {
            snapshot.state = self.connection.state();
            snapshot.details = self.snapshot.details.clone();
            snapshot.error = self.snapshot.error.clone();
            snapshot.gpa_active = self.snapshot.gpa_active;
        } else {
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.connection.reset(snapshot.state);
            snapshot.state = self.connection.state();
        }
        snapshot.has_child = self.connection.has_child();
        snapshot.auth_cancelling = self.connection.is_auth_cancelling();
        self.snapshot = snapshot;
        self.transition_state(previous_state, self.snapshot.state);
        if !self.config.session.auto_reconnect
            && matches!(
                &self.lifecycle.scheduled,
                Some((_, planned)) if planned.reason == ReconnectReason::AutoReconnect
            )
        {
            self.lifecycle.scheduled = None;
            self.push_log("auto-reconnect turned off; pending attempt dropped");
        }
        self.sync_lifecycle_fields();
    }

    fn start_gpclient_auth(&mut self) {
        let target = match self.lifecycle.gateway_override.as_deref() {
            Some(gateway) => self
                .config
                .connect_target(ConnectMode::Gateway, Some(gateway)),
            None => self.config.connect_target(self.config.mode(), None),
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                self.push_log(error.clone());
                self.set_error(error);
                return;
            }
        };

        self.clear_error();
        let (epoch, control) = self.connection.begin_auth();
        self.pending_connect_target = Some(target.clone());
        self.push_log(format!(
            "> {}",
            self.backends.gpclient().describe_gpauth(&target)
        ));
        self.push_log("browser will open; complete SSO/MFA");
        self.events.push_back(EngineEvent::AuthStarted);
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .gpclient_auth(&target, control)
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::GpclientAuth(epoch, result));
        });
    }

    fn start_official_connect(&mut self) {
        if self.config.portal().trim().is_empty() {
            let error = "portal is empty; configure it in settings".to_string();
            self.push_log(error.clone());
            self.set_error(error);
            return;
        }
        if self.config.username().trim().is_empty() {
            self.push_log("warning: username is empty; the client may ask for one");
        }
        let unsupported = self.config.options().unsupported_by_official();
        if !unsupported.is_empty() {
            self.push_log(format!(
                "warning: not supported by the official backend, ignored: {}",
                unsupported.join(", ")
            ));
        }

        self.clear_error();
        let epoch = self.connection.begin_official_connect();
        let Some(control) = self.connection.auth_control() else {
            self.connection.failed();
            self.set_error("internal error: missing connect handle");
            self.sync_state();
            return;
        };
        let portal = self.config.portal().to_string();
        let username = self.config.username().to_string();
        self.push_log(format!(
            "> globalprotect connect --portal {}",
            portal.trim()
        ));
        self.push_log("waiting for the browser (SSO/MFA)...");
        self.events.push_back(EngineEvent::AuthStarted);
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .official()
                .connect(&portal, &username, control)
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::OfficialConnect(epoch, result));
        });
    }

    fn start_gpclient_disconnect(&mut self) {
        self.clear_error();
        let epoch = self.connection.begin_disconnect();
        self.push_log("> sudo -n gpclient disconnect");
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .gpclient_disconnect()
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::GpclientDisconnected(epoch, result));
        });
    }

    fn start_official_disconnect(&mut self) {
        self.clear_error();
        let epoch = self.connection.begin_disconnect();
        self.push_log("> globalprotect disconnect");
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .official()
                .disconnect()
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::OfficialDisconnect(epoch, result));
        });
    }

    fn begin_sudo_connect(&mut self, cookie: String) {
        self.connection
            .begin_waiting_sudo(SudoAction::Connect, Some(cookie));
        self.sudo_inflight = None;
        self.push_log("sudo needs a password; enter it to continue");
        self.events.push_back(EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        });
        self.sync_state();
    }

    fn start_gpclient(&mut self, cookie: String) {
        let Some(target) = self.pending_connect_target.clone() else {
            let error = "connection target expired; reconnect".to_string();
            self.connection.failed();
            self.sync_state();
            self.push_log(error.clone());
            self.set_error(error);
            return;
        };
        self.push_log(format!(
            "> {}",
            self.backends.gpclient().describe_gpclient(&target)
        ));

        let started = self
            .backends
            .gpclient()
            .gpclient_start(&cookie, &target)
            .map_err(|error| error.to_string());
        match started {
            Ok(GpclientStart::Running(child)) => {
                self.connection.start_gpclient(ChildGuard::new_group(child));
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.push_log("gpclient started in the background");
                if let Some(path) = self.backends.gpclient().gpclient_log_path() {
                    self.push_log(format!("gpclient log: {}", path.display()));
                }
                self.sync_state();
            }
            Ok(GpclientStart::EarlyExit(exit)) => {
                let log_path = self.backends.gpclient().gpclient_log_path();
                for line in &exit.log {
                    self.push_log(format!("gpclient: {line}"));
                }
                if exit.needs_sudo {
                    // The cookie was consumed by the failed start, but this
                    // function still owns it. Keep it for the sudo retry.
                    self.push_log("gpclient exited immediately; sudo needs a password again");
                    self.sudo_inflight = None;
                    self.begin_sudo_connect(cookie);
                } else {
                    let log = log_path
                        .as_ref()
                        .map(|path| format!("; see {}", path.display()))
                        .unwrap_or_default();
                    let message = format!("gpclient exited immediately ({}){log}", exit.status);
                    self.connection.failed();
                    self.pending_connect_target = None;
                    self.sudo_inflight = None;
                    self.sync_state();
                    self.push_log(message.clone());
                    self.set_error(message);
                }
            }
            Err(error) => {
                self.connection.failed();
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.sync_state();
                self.push_log(format!("gpclient connect failed: {error}"));
                self.set_error(error);
            }
        }
    }

    fn sudo_authenticated(&mut self) {
        let Some(request) = self.connection.take_sudo_request() else {
            return;
        };
        self.sudo_inflight = None;
        self.clear_error();
        self.push_log("sudo authenticated");

        match request.action {
            SudoAction::Connect => {
                if let Some(cookie) = request.cookie {
                    self.start_gpclient(cookie);
                } else {
                    self.connection.disconnected();
                    self.pending_connect_target = None;
                    self.sync_state();
                    self.push_log("authentication cookie expired; reconnect");
                }
            }
            SudoAction::Disconnect | SudoAction::Quit => self.start_gpclient_disconnect(),
        }
    }

    fn handle_worker(&mut self, message: WorkerMessage) {
        match message {
            WorkerMessage::GpclientAuth(epoch, result) => {
                if !self.connection.is_authenticating(epoch) {
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    self.connection.auth_cancelled();
                    self.pending_connect_target = None;
                    self.sync_state();
                    self.report_auth_cancelled(reason, result.is_ok());
                    return;
                }
                match result {
                    Ok(auth) => {
                        for line in auth.logs {
                            self.push_log(line);
                        }
                        self.push_log("SSO complete");
                        if auth.sudo_ready {
                            self.start_gpclient(auth.cookie);
                        } else {
                            self.begin_sudo_connect(auth.cookie);
                        }
                    }
                    Err(error) if error == backend::AUTH_CANCELLED => {
                        let reason = self.complete_cancellation();
                        self.pending_connect_target = None;
                        self.sync_state();
                        self.report_auth_cancelled(reason, false);
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.pending_connect_target = None;
                        self.sync_state();
                        self.push_log(format!("gpauth failed: {error}"));
                        self.set_error(error);
                    }
                }
            }
            WorkerMessage::SudoAuth(epoch, result) => {
                // Only the attempt that is still inflight may clear the
                // spinner; a late reply from a cancelled attempt must not
                // unlock a newer submission.
                if self.sudo_inflight == Some(epoch) {
                    self.sudo_inflight = None;
                }
                if !self.connection.is_current_sudo_auth(epoch) {
                    return;
                }
                match result {
                    Ok(()) => self.sudo_authenticated(),
                    Err(error) => {
                        self.push_log(format!("sudo authentication failed: {error}"));
                        self.snapshot.error = Some(error.clone());
                        self.events.push_back(EngineEvent::Error(error));
                    }
                }
            }
            WorkerMessage::GpclientDisconnected(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.connection.disconnected();
                        self.sync_state();
                        self.push_log("gpclient: disconnected");
                    }
                    Err(error) if backend::sudo_needs_password(&error) => {
                        self.connection
                            .begin_waiting_sudo(SudoAction::Disconnect, None);
                        self.sudo_inflight = None;
                        self.push_log("sudo credentials expired; enter the password again");
                        self.events.push_back(EngineEvent::SudoRequired {
                            purpose: SudoPurpose::Disconnect,
                        });
                        self.sync_state();
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("gpclient disconnect failed: {error}"));
                        self.set_error(error);
                    }
                }
            }
            WorkerMessage::OfficialConnect(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    self.connection.auth_cancelled();
                    self.sync_state();
                    self.report_auth_cancelled(reason, result.is_ok());
                    return;
                }
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.connected();
                        self.sync_state();
                    }
                    Err(error) if error == backend::AUTH_CANCELLED => {
                        let reason = self.complete_cancellation();
                        self.sync_state();
                        self.report_auth_cancelled(reason, false);
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("connect failed: {error}"));
                        self.set_error(error);
                    }
                }
            }
            WorkerMessage::OfficialDisconnect(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.disconnected();
                        self.sync_state();
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("disconnect failed: {error}"));
                        self.set_error(error);
                    }
                }
            }
        }
    }

    fn apply_client_snapshot(&mut self, snapshot: Snapshot) {
        let previous_state = self.connection.state();
        let previous_error = self.snapshot.error.clone();
        let previous_poll_error = self.connection.poll_error().map(str::to_string);

        self.backend = snapshot.backend;
        let poll_state = VpnState::from_snapshot(&snapshot.status);
        let gpclient_running = snapshot.backend == Backend::Gpclient && self.connection.has_child();
        let reconcile = self.connection.reconcile_snapshot(
            poll_state,
            gpclient_running,
            snapshot.tunnel_process,
        );

        let mut mapped =
            EngineSnapshot::from_client_snapshot(&self.config, self.preference, &snapshot);
        // Reconcile polling errors separately from local operation errors. A
        // successful poll clears only the error it published itself; a
        // connect/disconnect failure stays until the user retries.
        let poll_error_shown = previous_poll_error.is_some()
            && previous_error.as_deref() == previous_poll_error.as_deref();
        match snapshot.error {
            Some(error) => {
                if previous_error.is_none() || poll_error_shown {
                    mapped.error = Some(error.clone());
                } else {
                    mapped.error = previous_error.clone();
                }
                self.connection.set_poll_error(Some(error));
            }
            None => {
                if poll_error_shown {
                    mapped.error = None;
                } else {
                    mapped.error = previous_error.clone();
                }
                self.connection.set_poll_error(None);
            }
        }
        if let ReconcileOutcome::PersistentStoppedTunnel(identity) = reconcile {
            let message = format!(
                "gpclient process {} is still running after stop; retry or stop it manually",
                identity.pid
            );
            self.push_log(message.clone());
            mapped.error = Some(message.clone());
            self.events.push_back(EngineEvent::Error(message));
        }
        mapped.state = self.connection.state();
        mapped.has_child = self.connection.has_child();
        mapped.auth_cancelling = self.connection.is_auth_cancelling();
        self.snapshot = mapped;
        self.transition_state(previous_state, self.snapshot.state);
        self.sync_lifecycle_fields();

        if let Some(error) = &self.snapshot.error {
            if previous_error.as_deref() != Some(error.as_str()) {
                self.events.push_back(EngineEvent::Error(error.clone()));
            }
        }
    }

    fn pump(&mut self) {
        self.reap_child();
        while let Ok(message) = self.worker_rx.try_recv() {
            self.handle_worker(message);
        }
        self.check_auth_timeout();
        self.check_reconnect(Instant::now());
        self.check_session_expiry(SystemTime::now());
    }

    fn reap_child(&mut self) {
        let Some(status) = self.connection.reap_child() else {
            return;
        };
        self.push_log(format!("gpclient exited: {status}"));
        if !status.success() {
            let log = self
                .backends
                .gpclient()
                .gpclient_log_path()
                .map(|path| format!("; see {}", path.display()))
                .unwrap_or_default();
            self.set_error(format!("gpclient exited with {status}{log}"));
        }
        self.sync_state();
    }

    fn check_auth_timeout(&mut self) {
        if self.connection.auth_cancel_reason().is_some() {
            if self
                .connection
                .auth_cancel_elapsed()
                .is_some_and(|elapsed| elapsed >= AUTH_CANCEL_TIMEOUT)
            {
                let reason = self.complete_cancellation();
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.push_log("Cancellation timed out; connection reset");
                self.sync_state();
                self.report_auth_cancelled(reason, false);
            }
            return;
        }
        let Some(started) = self.connection.auth_started() else {
            return;
        };
        if started.elapsed() <= AUTH_TIMEOUT {
            return;
        }

        let previous = self.connection.state();
        let requested = self.connection.request_auth_cancel(true);
        if requested.is_some() || self.connection.auth_cancel_reason().is_some() {
            self.push_log("Authentication timed out; cancelling...");
            self.sync_state();
        } else if self.connection.state() != previous {
            self.pending_connect_target = None;
            self.set_error("authentication timed out");
            self.sync_state();
        }
    }

    fn complete_cancellation(&mut self) -> AuthCancelReason {
        if self.connection.auth_cancel_reason().is_none() {
            let _ = self.connection.cancel_auth();
        }
        self.connection
            .auth_cancelled()
            .unwrap_or(AuthCancelReason::User)
    }

    fn report_auth_cancelled(&mut self, reason: AuthCancelReason, succeeded: bool) {
        match reason {
            AuthCancelReason::Timeout => {
                self.push_log("Authentication timed out");
                self.set_error("authentication timed out");
            }
            AuthCancelReason::User => self.push_log("Authentication cancelled"),
        }

        if succeeded && self.backend == Backend::Official {
            // The connect command completed just as cancellation was
            // requested. Tear the tunnel down before leaving it behind.
            self.start_official_disconnect();
        }
    }

    fn sync_state(&mut self) {
        let previous = self.snapshot.state;
        let state = self.connection.state();
        self.snapshot.state = state;
        self.snapshot.has_child = self.connection.has_child();
        self.snapshot.auth_cancelling = self.connection.is_auth_cancelling();
        self.transition_state(previous, state);
        self.sync_lifecycle_fields();
    }

    fn transition_state(&mut self, previous: VpnState, state: VpnState) {
        if previous == state {
            return;
        }
        self.events.push_back(EngineEvent::StateChanged(state));
        match state {
            VpnState::Connected => self.events.push_back(EngineEvent::Connected),
            VpnState::Disconnected if previous.is_active() || previous == VpnState::Error => {
                self.events.push_back(EngineEvent::Disconnected);
            }
            _ => {}
        }
        self.lifecycle_transition(previous, state);
    }

    // -----------------------------------------------------------------
    // Session lifecycle
    // -----------------------------------------------------------------

    /// Retry the connection now. A live or still-tracked tunnel is torn down
    /// first; the new sign-in starts once it is gone.
    pub fn retry(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::Retry, gateway);
    }

    /// Reconnect directly to `gateway` (gpclient `--as-gateway`). The choice
    /// is kept for later retries/auto-reconnects until the next plain
    /// [`Engine::connect`].
    pub fn switch_gateway(&mut self, gateway: &str) {
        if self.backend != Backend::Gpclient {
            let message = "switching gateways needs the gpclient backend".to_string();
            self.push_log(message.clone());
            self.set_error(message);
            return;
        }
        let host = normalize_server(gateway);
        if host.is_empty() {
            self.push_log("switch gateway: no gateway selected");
            return;
        }
        self.request_reconnect(ReconnectReason::SwitchGateway, Some(host));
    }

    /// "Extend session". No backend can extend in place, so this always
    /// re-authenticates: disconnect, then sign in again (brief downtime).
    pub fn extend_session(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::ExtendSession, gateway);
    }

    /// Remove the active backend's cached sign-in data and any cookie this
    /// engine still holds for a pending sudo step. Frontends must confirm
    /// with the user first.
    pub fn clear_credentials(&mut self) -> Result<CredentialClearReport, String> {
        if self.connection.sudo_action() == Some(SudoAction::Connect) {
            self.connection.cancel_sudo();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.push_log("pending sign-in cookie discarded");
            self.sync_state();
        }
        let backend = match self.backend {
            Backend::Gpclient => self.backends.gpclient().clone(),
            Backend::Official => self.backends.official().clone(),
            Backend::None => {
                let message = "no backend installed; nothing to clear".to_string();
                self.push_log(message.clone());
                return Err(message);
            }
        };
        match backend.clear_credentials() {
            Ok(report) => {
                for path in &report.removed {
                    self.push_log(format!("removed {}", path.display()));
                }
                for (path, error) in &report.failed {
                    self.push_log(format!("could not remove {}: {error}", path.display()));
                }
                for note in &report.notes {
                    self.push_log(note.clone());
                }
                self.push_log(format!("Clear credentials: {}", report.summary()));
                self.events.push_back(EngineEvent::CredentialsCleared {
                    removed: report.removed.len(),
                    failed: report.failed.len(),
                });
                Ok(report)
            }
            Err(error) => {
                let message = format!("clear credentials: {error}");
                self.push_log(message.clone());
                Err(error.to_string())
            }
        }
    }

    /// [`Engine::clear_credentials`], then [`Engine::retry`] when clearing
    /// succeeded.
    pub fn clear_credentials_and_retry(&mut self) {
        if self.clear_credentials().is_ok() {
            let gateway = self.lifecycle.gateway_override.clone();
            self.request_reconnect(ReconnectReason::ClearCredentials, gateway);
        }
    }

    /// Drop any pending reconnect and stop auto-reconnecting this session.
    pub fn cancel_reconnect(&mut self) {
        self.disarm_reconnect();
    }

    /// Feed a platform [`SystemEvent`]. With
    /// `session.reconnect_on_network_change` enabled, a session that dropped
    /// without the user asking reconnects as soon as the network returns or
    /// the machine resumes. A tunnel that is still up is left alone.
    pub fn handle_system_event(&mut self, event: SystemEvent) {
        if !self.config.session.reconnect_on_network_change {
            return;
        }
        let reason = match event {
            SystemEvent::Suspending => {
                self.push_log("system is suspending");
                return;
            }
            SystemEvent::Resumed => {
                self.lifecycle.resumed_at = Some(Instant::now());
                ReconnectReason::Resumed
            }
            SystemEvent::NetworkUp => ReconnectReason::NetworkChanged,
        };
        if !self.session_was_lost() {
            if self.connection.state() == VpnState::Connected {
                self.push_log(format!("{}: tunnel still up", reason.label()));
            }
            return;
        }
        self.reconnect_now(reason);
    }

    /// Latest session lifetime reported by the backend.
    pub fn session_info(&self) -> Option<&SessionInfo> {
        self.lifecycle.session.as_ref()
    }

    fn session_was_lost(&self) -> bool {
        self.lifecycle.armed
            && self.lifecycle.established
            && matches!(
                self.connection.state(),
                VpnState::Disconnected | VpnState::Error
            )
            && !self.connection.has_child()
            && self.connection.auth_cancel_reason().is_none()
    }

    fn reconnect_now(&mut self, reason: ReconnectReason) {
        let planned = PlannedReconnect {
            reason,
            attempt: self.lifecycle.attempt,
            gateway: self.lifecycle.gateway_override.clone(),
        };
        self.push_log(format!(
            "{}: reconnecting the dropped session",
            reason.label()
        ));
        self.lifecycle.scheduled = Some((Instant::now(), planned));
        self.check_reconnect(Instant::now());
    }

    fn request_reconnect(&mut self, reason: ReconnectReason, gateway: Option<String>) {
        if self.backend == Backend::None {
            self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            );
            return;
        }
        let state = self.connection.state();
        if state.is_busy() || self.connection.auth_cancel_reason().is_some() {
            self.push_log(format!(
                "{}: wait for the current operation to finish",
                reason.label()
            ));
            return;
        }
        self.lifecycle.armed = true;
        self.lifecycle.attempt = 0;
        self.lifecycle.scheduled = None;
        self.lifecycle.gateway_override = gateway.clone();
        let planned = PlannedReconnect {
            reason,
            attempt: 0,
            gateway,
        };
        if self.connection.has_child() || state == VpnState::Connected {
            self.lifecycle.after_teardown = Some(planned);
            self.push_log(format!(
                "{}: disconnecting first, then signing in again",
                reason.label()
            ));
            match self.backend {
                Backend::Gpclient => self.start_gpclient_disconnect(),
                Backend::Official => self.start_official_disconnect(),
                Backend::None => {}
            }
        } else {
            self.lifecycle.after_teardown = None;
            self.start_planned(planned);
        }
        self.sync_lifecycle_fields();
    }

    fn start_planned(&mut self, planned: PlannedReconnect) {
        self.lifecycle.gateway_override = planned.gateway.clone();
        self.push_log(format!("Reconnecting ({})", planned.reason.label()));
        self.events.push_back(EngineEvent::Reconnecting {
            reason: planned.reason,
            attempt: planned.attempt,
        });
        self.begin_connect();
    }

    fn check_reconnect(&mut self, now: Instant) {
        if !matches!(&self.lifecycle.scheduled, Some((at, _)) if *at <= now) {
            return;
        }
        let Some((_, planned)) = self.lifecycle.scheduled.take() else {
            return;
        };
        if self.connection.is_active()
            || self.connection.has_child()
            || self.connection.auth_cancel_reason().is_some()
        {
            self.push_log("reconnect skipped: a connection is already in progress");
        } else {
            self.start_planned(planned);
        }
        self.sync_lifecycle_fields();
    }

    fn disarm_reconnect(&mut self) {
        let teardown = self.lifecycle.after_teardown.take().is_some();
        let scheduled = self.lifecycle.scheduled.take().is_some();
        self.lifecycle.armed = false;
        self.lifecycle.established = false;
        self.lifecycle.attempt = 0;
        if teardown || scheduled {
            self.push_log("pending reconnect cancelled");
            self.events.push_back(EngineEvent::ReconnectCancelled);
        }
        self.sync_lifecycle_fields();
    }

    fn lifecycle_transition(&mut self, previous: VpnState, state: VpnState) {
        if previous == VpnState::Connected || state == VpnState::Connected {
            // A new or ended tunnel: forget the old lifetime and warnings.
            self.lifecycle.session = None;
            self.lifecycle.warned = None;
        }
        if state == VpnState::Connected {
            if self.lifecycle.armed {
                self.lifecycle.established = true;
            }
            self.lifecycle.attempt = 0;
            return;
        }
        if !matches!(state, VpnState::Disconnected | VpnState::Error) {
            return;
        }
        if let Some(planned) = self.lifecycle.after_teardown.take() {
            if state == VpnState::Disconnected {
                self.lifecycle.scheduled = Some((Instant::now(), planned));
            } else {
                self.push_log("reconnect abandoned: the tunnel could not be stopped");
            }
            return;
        }
        if !previous.is_active() || !self.lifecycle.armed || !self.lifecycle.established {
            return;
        }
        let resumed_recently = self
            .lifecycle
            .resumed_at
            .is_some_and(|at| at.elapsed() <= RESUME_RECONNECT_WINDOW);
        if resumed_recently && self.config.session.reconnect_on_network_change {
            self.lifecycle.resumed_at = None;
            let planned = PlannedReconnect {
                reason: ReconnectReason::Resumed,
                attempt: self.lifecycle.attempt,
                gateway: self.lifecycle.gateway_override.clone(),
            };
            self.push_log("tunnel dropped after resume; reconnecting");
            self.lifecycle.scheduled = Some((Instant::now(), planned));
        } else if self.config.session.auto_reconnect {
            self.schedule_auto_reconnect();
        }
    }

    fn schedule_auto_reconnect(&mut self) {
        let attempt = self.lifecycle.attempt + 1;
        match session::reconnect_delay(attempt) {
            Some(delay) => {
                self.lifecycle.attempt = attempt;
                let planned = PlannedReconnect {
                    reason: ReconnectReason::AutoReconnect,
                    attempt,
                    gateway: self.lifecycle.gateway_override.clone(),
                };
                self.lifecycle.scheduled = Some((Instant::now() + delay, planned));
                self.push_log(format!(
                    "Connection lost; reconnecting in {}s (attempt {attempt}/{MAX_RECONNECT_ATTEMPTS})",
                    delay.as_secs()
                ));
                self.events.push_back(EngineEvent::ReconnectScheduled {
                    reason: ReconnectReason::AutoReconnect,
                    attempt,
                    delay,
                });
            }
            None => {
                let attempts = self.lifecycle.attempt;
                self.lifecycle.attempt = 0;
                self.lifecycle.established = false;
                self.push_log(format!("Auto-reconnect gave up after {attempts} attempts"));
                self.events
                    .push_back(EngineEvent::ReconnectGaveUp { attempts });
            }
        }
    }

    fn check_session_expiry(&mut self, now: SystemTime) {
        if self.connection.state() != VpnState::Connected {
            return;
        }
        let Some(expires_at) = self.lifecycle.session.as_ref().map(|info| info.expires_at) else {
            return;
        };
        let remaining = expires_at.duration_since(now).unwrap_or(Duration::ZERO);
        let Some(warning) = ExpiryWarning::for_remaining(remaining) else {
            return;
        };
        if self.lifecycle.warned.is_some_and(|sent| sent >= warning) {
            return;
        }
        self.lifecycle.warned = Some(warning);
        self.push_log(format!(
            "Session expires in {}",
            session::format_remaining(remaining)
        ));
        self.events.push_back(EngineEvent::SessionExpiring {
            warning,
            expires_at,
        });
    }

    /// Pull the session lifetime and gateway names from the backend after a
    /// poll. The lifetime is only trusted for a tunnel this engine owns, so a
    /// stale log from another run cannot invent an expiry time.
    fn refresh_session_details(&mut self) {
        let state = self.connection.state();
        let backend = match self.backend {
            Backend::Gpclient => Some(self.backends.gpclient().clone()),
            Backend::Official => Some(self.backends.official().clone()),
            Backend::None => None,
        };
        if let Some(backend) = backend {
            let owned = self.connection.has_child() || self.backend == Backend::Official;
            if state == VpnState::Connected && owned && self.lifecycle.session.is_none() {
                if let Some(info) = backend
                    .session_info()
                    .filter(|info| info.expires_at > SystemTime::now())
                {
                    if let Ok(remaining) = info.expires_at.duration_since(SystemTime::now()) {
                        self.push_log(format!(
                            "Session lifetime: expires in {}{}",
                            session::format_remaining(remaining),
                            if info.gateway_allows_extension {
                                " (gateway allows extension)"
                            } else {
                                ""
                            }
                        ));
                    }
                    self.lifecycle.session = Some(info);
                }
            }
            if self.lifecycle.gateways_loaded_for != Some(state) {
                self.lifecycle.gateways_loaded_for = Some(state);
                for gateway in backend.known_gateways() {
                    if !self
                        .lifecycle
                        .known_gateways
                        .iter()
                        .any(|known| known.host == gateway.host)
                    {
                        self.lifecycle.known_gateways.push(gateway);
                    }
                }
            }
        }
        self.sync_lifecycle_fields();
        self.check_session_expiry(SystemTime::now());
    }

    fn gateway_choices(&self) -> Vec<GatewayInfo> {
        let mut gateways = self.lifecycle.known_gateways.clone();
        for (name, host) in [
            ("Configured gateway", self.config.gateway()),
            ("Portal host", self.config.portal()),
        ] {
            let host = normalize_server(host);
            if !host.is_empty() && !gateways.iter().any(|known| known.host == host) {
                gateways.push(GatewayInfo {
                    name: name.to_string(),
                    host,
                });
            }
        }
        gateways
    }

    fn sync_lifecycle_fields(&mut self) {
        let connected = self.connection.state() == VpnState::Connected;
        self.snapshot.session_expires_at = self
            .lifecycle
            .session
            .as_ref()
            .filter(|_| connected)
            .map(|info| info.expires_at);
        let status = |planned: &PlannedReconnect, at: Option<Instant>| ReconnectStatus {
            reason: planned.reason,
            attempt: planned.attempt,
            max_attempts: MAX_RECONNECT_ATTEMPTS,
            at,
        };
        self.snapshot.reconnect = match (&self.lifecycle.scheduled, &self.lifecycle.after_teardown)
        {
            (Some((at, planned)), _) => Some(status(planned, Some(*at))),
            (None, Some(planned)) => Some(status(planned, None)),
            (None, None) => None,
        };
        self.snapshot.known_gateways = self.gateway_choices();
        self.snapshot.can_switch_gateway = self.backend == Backend::Gpclient;
        self.snapshot.can_clear_credentials = self.backend == Backend::Gpclient;
    }

    fn push_log(&mut self, message: impl Into<String>) {
        let message = message.into();
        for line in message.lines() {
            let line = line.trim();
            if !line.is_empty() {
                self.events.push_back(EngineEvent::Log(line.to_string()));
            }
        }
    }

    fn set_error(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.snapshot.error = Some(message.clone());
        self.events.push_back(EngineEvent::Error(message));
    }

    fn clear_error(&mut self) {
        self.snapshot.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake::FakeCall;
    use crate::backend::{BackendError, FakeBackend};
    use crate::connection::{ChildGuard, ProcessIdentity, SudoAction};
    use crate::platform::{
        CommandRunner, LinuxCommandRunner, LinuxProcessInspector, ManagedChild, ProcessInspector,
        ProcessState, SpawnSpec,
    };
    use std::sync::Arc;

    /// Spawns a real child through the platform command runner.
    fn spawn_child(spec: SpawnSpec) -> Box<dyn ManagedChild> {
        LinuxCommandRunner::new()
            .spawn(&spec)
            .expect("spawn test child")
    }

    fn sleeper() -> Box<dyn ManagedChild> {
        spawn_child(SpawnSpec::new("sleep").arg("30"))
    }

    /// True once the process is gone or no longer runs user code (zombie or
    /// dead), observed through the platform inspector.
    fn stopped_process(pid: u32) -> bool {
        let inspector = LinuxProcessInspector::new();
        for _ in 0..200 {
            let alive = inspector
                .inspect(pid)
                .is_ok_and(|info| info.state != ProcessState::Zombie && info.state.is_alive());
            if !alive {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn config_with(backend: &str) -> Config {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.set_gateway("gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.set_username("alice".to_string());
        config.set_backend(backend.to_string());
        config
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            backend: Backend::Gpclient,
            installed: true,
            status: "Connected".to_string(),
            details: Details {
                ip: "10.0.0.5".to_string(),
                gateway: "gw.example.com".to_string(),
                gateway_ip: "203.0.113.9".to_string(),
                protocol: "ESP".to_string(),
                uptime: "01:02:03".to_string(),
                ..Details::default()
            },
            gpa_active: true,
            error: None,
            tunnel_process: None,
        }
    }

    /// Fake official/gpclient pair where only `installed` is detected.
    fn fake_backends(installed: Backend) -> (BackendSet, Arc<FakeBackend>, Arc<FakeBackend>) {
        let official = Arc::new(
            FakeBackend::new(Backend::Official).with_installed(installed == Backend::Official),
        );
        let gpclient = Arc::new(
            FakeBackend::new(Backend::Gpclient).with_installed(installed == Backend::Gpclient),
        );
        let set = BackendSet::new(official.clone(), gpclient.clone());
        (set, official, gpclient)
    }

    fn test_engine_with_fakes(backend: Backend) -> (Engine, Arc<FakeBackend>, Arc<FakeBackend>) {
        let preference = match backend {
            Backend::Official => "official",
            Backend::Gpclient => "gpclient",
            Backend::None => "auto",
        };
        let (set, official, gpclient) = fake_backends(backend);
        let mut engine = Engine::with_backends(config_with(preference), set);
        assert_eq!(engine.backend, backend);
        engine.connection.reset(match backend {
            Backend::None => VpnState::NoBackend,
            _ => VpnState::Disconnected,
        });
        engine.snapshot = EngineSnapshot::from_config(&engine.config, engine.preference, backend);
        engine.snapshot.state = engine.connection.state();
        engine.events.clear();
        (engine, official, gpclient)
    }

    fn test_engine(backend: Backend) -> Engine {
        test_engine_with_fakes(backend).0
    }

    /// Pump worker results until `done` holds for the drained events.
    fn wait_for_events(
        engine: &mut Engine,
        done: impl Fn(&[EngineEvent]) -> bool,
    ) -> Vec<EngineEvent> {
        let mut seen = Vec::new();
        for _ in 0..500 {
            seen.extend(engine.take_events());
            if done(&seen) {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for engine events: {seen:?}");
    }

    fn client_snapshot(status: &str, error: Option<&str>) -> Snapshot {
        Snapshot {
            backend: Backend::Gpclient,
            installed: true,
            status: status.to_string(),
            details: Details::default(),
            gpa_active: false,
            error: error.map(str::to_string),
            tunnel_process: None,
        }
    }

    fn client_snapshot_with_tunnel(
        status: &str,
        tunnel_process: Option<ProcessIdentity>,
    ) -> Snapshot {
        let mut snapshot = client_snapshot(status, None);
        snapshot.tunnel_process = tunnel_process;
        snapshot
    }

    #[test]
    fn maps_client_snapshot_and_config() {
        let config = config_with("gpclient");
        let mapped =
            EngineSnapshot::from_client_snapshot(&config, BackendPreference::Gpclient, &snapshot());

        assert_eq!(mapped.state, VpnState::Connected);
        assert_eq!(mapped.backend_label, "gpclient (openconnect)");
        assert_eq!(mapped.preference, BackendPreference::Gpclient);
        assert!(mapped.installed);
        assert_eq!(mapped.active_profile, "work");
        assert_eq!(mapped.portal, "vpn.example.com");
        assert_eq!(mapped.mode, ConnectMode::Gateway);
        assert_eq!(mapped.gateway, "gw.example.com");
        assert_eq!(mapped.client_os, ClientOs::Windows);
        assert_eq!(mapped.username, "alice");
        assert_eq!(mapped.details.ip, "10.0.0.5");
        assert_eq!(mapped.details.gateway, "gw.example.com");
        assert_eq!(mapped.details.gateway_ip, "203.0.113.9");
        assert_eq!(mapped.details.protocol, "ESP");
        assert_eq!(mapped.details.uptime, "01:02:03");
        assert!(mapped.gpa_active);
        assert_eq!(mapped.error, None);
        assert!(!mapped.auth_cancelling);
    }

    #[test]
    fn maps_missing_backend_and_error_text() {
        let config = config_with("auto");
        let mut client_snapshot = snapshot();
        client_snapshot.backend = Backend::None;
        client_snapshot.installed = false;
        client_snapshot.status = "Not installed".to_string();
        client_snapshot.gpa_active = false;
        client_snapshot.error = Some("no usable backend".to_string());

        let mapped = EngineSnapshot::from_client_snapshot(
            &config,
            BackendPreference::Auto,
            &client_snapshot,
        );

        assert_eq!(mapped.state, VpnState::NoBackend);
        assert_eq!(mapped.backend_label, "none");
        assert!(!mapped.installed);
        assert_eq!(mapped.error.as_deref(), Some("no usable backend"));
    }

    #[test]
    fn config_only_snapshot_depends_on_detected_backend() {
        let config = config_with("official");

        let missing =
            EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::None);
        assert_eq!(missing.state, VpnState::NoBackend);
        assert!(!missing.installed);
        assert_eq!(missing.backend_label, "none");
        assert_eq!(missing.active_profile, "work");
        assert_eq!(missing.mode, ConnectMode::Gateway);

        let detected =
            EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::Official);
        assert_eq!(detected.state, VpnState::Unknown);
        assert!(detected.installed);
        assert_eq!(detected.backend_label, "official globalprotect CLI");
    }

    #[test]
    fn engine_exposes_and_replaces_config_without_commands() {
        let mut engine = test_engine(Backend::Gpclient);
        assert_eq!(engine.preference(), BackendPreference::Gpclient);
        assert_eq!(engine.snapshot().active_profile, "work");
        assert_eq!(engine.snapshot().portal, "vpn.example.com");
        assert_eq!(engine.snapshot().mode, ConnectMode::Gateway);
        assert_eq!(engine.snapshot().gateway, "gw.example.com");
        assert_eq!(engine.snapshot().client_os, ClientOs::Windows);
        assert_eq!(engine.snapshot().username, "alice");
        assert_eq!(engine.snapshot().preference, BackendPreference::Gpclient);
        assert_eq!(engine.config().active_profile().unwrap().name, "work");

        let mut next = Config::default();
        next.add_profile("home".to_string(), "home.example.com".to_string())
            .unwrap();
        next.set_mode(ConnectMode::Portal);
        next.set_client_os(ClientOs::Linux);
        next.set_username("bob".to_string());
        next.set_backend("auto".to_string());

        engine.replace_config(next);

        let snapshot = engine.snapshot();
        assert_eq!(engine.preference(), BackendPreference::Auto);
        assert_eq!(engine.config().active_profile().unwrap().name, "home");
        assert_eq!(snapshot.active_profile, "home");
        assert_eq!(snapshot.portal, "home.example.com");
        assert_eq!(snapshot.mode, ConnectMode::Portal);
        assert_eq!(snapshot.gateway, "");
        assert_eq!(snapshot.client_os, ClientOs::Linux);
        assert_eq!(snapshot.username, "bob");
        assert_eq!(snapshot.preference, BackendPreference::Auto);
        assert!(!snapshot.auth_cancelling);
    }

    #[test]
    fn sudo_purpose_maps_disconnect_and_quit_to_the_gui_actions() {
        assert_eq!(SudoPurpose::from(SudoAction::Connect), SudoPurpose::Connect);
        assert_eq!(
            SudoPurpose::from(SudoAction::Disconnect),
            SudoPurpose::Disconnect
        );
        assert_eq!(SudoPurpose::from(SudoAction::Quit), SudoPurpose::Disconnect);
        assert_eq!(SudoPurpose::Connect.label(), "connect");
        assert_eq!(SudoPurpose::Disconnect.label(), "disconnect");
    }

    #[test]
    fn state_changes_queue_semantic_events() {
        let mut engine = test_engine(Backend::Gpclient);

        engine.connection.begin_auth();
        engine.sync_state();
        assert_eq!(
            engine.take_events(),
            vec![EngineEvent::StateChanged(VpnState::WaitingBrowser)]
        );

        engine.connection.connected();
        engine.sync_state();
        assert_eq!(
            engine.take_events(),
            vec![
                EngineEvent::StateChanged(VpnState::Connected),
                EngineEvent::Connected,
            ]
        );

        engine.connection.begin_disconnect();
        engine.sync_state();
        assert_eq!(
            engine.take_events(),
            vec![EngineEvent::StateChanged(VpnState::Disconnecting)]
        );

        engine.connection.disconnected();
        engine.sync_state();
        assert_eq!(
            engine.take_events(),
            vec![
                EngineEvent::StateChanged(VpnState::Disconnected),
                EngineEvent::Disconnected,
            ]
        );
    }

    #[test]
    fn free_auth_result_requests_sudo_without_starting_a_tunnel() {
        let mut engine = test_engine(Backend::Gpclient);
        let target = engine
            .config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap();
        let (epoch, _control) = engine.connection.begin_auth();
        engine.pending_connect_target = Some(target);
        engine.sync_state();
        engine.take_events();

        engine.handle_worker(WorkerMessage::GpclientAuth(
            epoch,
            Ok(AuthResult {
                cookie: "cookie".to_string(),
                logs: vec!["gpauth log".to_string()],
                sudo_ready: false,
            }),
        ));

        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log("gpauth log".to_string())));
        assert!(events.contains(&EngineEvent::Log("SSO complete".to_string())));
        assert!(events.contains(&EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        }));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
        assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Connect));
        assert!(engine.pending_connect_target.is_some());
    }

    #[test]
    fn sudo_failure_stays_waiting_and_reports_the_error() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.begin_sudo_connect("cookie".to_string());
        engine.take_events();

        let epoch = engine.connection.begin_sudo_auth();
        engine.sudo_inflight = Some(epoch);
        engine.handle_worker(WorkerMessage::SudoAuth(
            epoch,
            Err("incorrect password".to_string()),
        ));

        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Error("incorrect password".to_string())));
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
        assert_eq!(
            engine.snapshot().error.as_deref(),
            Some("incorrect password")
        );
        assert!(engine.sudo_inflight.is_none());
    }

    #[test]
    fn stale_sudo_result_does_not_clear_a_newer_attempt() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.begin_sudo_connect("cookie".to_string());
        engine.take_events();

        let old = engine.connection.begin_sudo_auth();
        engine.sudo_inflight = Some(old);
        let current = engine.connection.begin_sudo_auth();
        engine.sudo_inflight = Some(current);

        engine.handle_worker(WorkerMessage::SudoAuth(old, Err("old".to_string())));

        assert_eq!(engine.sudo_inflight, Some(current));
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
        assert!(engine.take_events().is_empty());
    }

    #[test]
    fn submit_sudo_validates_without_spawning_a_worker() {
        let mut engine = test_engine(Backend::Gpclient);
        assert_eq!(
            engine.submit_sudo(b"secret".to_vec()),
            Err("no sudo prompt is active".to_string())
        );

        engine.begin_sudo_connect("cookie".to_string());
        engine.take_events();
        assert_eq!(
            engine.submit_sudo(Vec::new()),
            Err("password cannot be empty".to_string())
        );
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
        assert!(engine.sudo_inflight.is_none());
    }

    #[test]
    fn cancelling_sudo_restores_the_previous_state() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.begin_sudo_connect("cookie".to_string());
        engine.take_events();

        engine.cancel_auth();

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(engine.pending_connect_target.is_none());
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));

        engine.connection.connected();
        engine.sync_state();
        engine.take_events();
        engine
            .connection
            .begin_waiting_sudo(SudoAction::Disconnect, None);
        engine.sync_state();
        engine.take_events();

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Connected);
        assert!(engine
            .take_events()
            .contains(&EngineEvent::StateChanged(VpnState::Connected)));
    }

    #[test]
    fn cancelling_a_snapshot_only_browser_phase_is_immediate() {
        let mut engine = test_engine(Backend::Official);
        engine.connection.reset(VpnState::WaitingBrowser);
        engine.snapshot.state = VpnState::WaitingBrowser;
        engine.take_events();

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));
    }

    #[test]
    fn stalled_auth_cancellation_times_out_and_ignores_the_late_worker() {
        let mut engine = test_engine(Backend::Gpclient);
        let target = engine
            .config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap();
        let (epoch, _control) = engine.connection.begin_auth();
        engine.pending_connect_target = Some(target);
        engine.sync_state();
        engine.take_events();

        engine.cancel_auth();
        assert!(engine.snapshot().auth_cancelling);
        engine
            .connection
            .backdate_auth_cancel(AUTH_CANCEL_TIMEOUT + Duration::from_millis(50));

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
        assert!(engine.pending_connect_target.is_none());
        assert!(events.contains(&EngineEvent::Log(
            "Cancellation timed out; connection reset".to_string()
        )));
        assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));

        // A late result from the superseded auth worker is ignored.
        engine.handle_worker(WorkerMessage::GpclientAuth(
            epoch,
            Err(backend::AUTH_CANCELLED.to_string()),
        ));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
    }

    #[test]
    fn cancelling_auth_sets_the_snapshot_flag_until_the_worker_confirms() {
        let mut engine = test_engine(Backend::Gpclient);
        let target = engine
            .config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap();
        let (epoch, _control) = engine.connection.begin_auth();
        engine.pending_connect_target = Some(target);
        engine.sync_state();
        engine.take_events();
        assert!(!engine.snapshot().auth_cancelling);

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
        assert!(engine.snapshot().auth_cancelling);
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log(
            "Cancelling authentication...".to_string()
        )));
        assert!(!events
            .iter()
            .any(|event| matches!(event, EngineEvent::StateChanged(_))));

        // A second cancel does not log or transition again while the worker
        // is still exiting.
        engine.cancel_auth();
        assert!(engine.take_events().is_empty());
        assert!(engine.snapshot().auth_cancelling);
        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

        engine.replace_config(config_with("gpclient"));
        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
        assert!(engine.snapshot().auth_cancelling);

        engine.handle_worker(WorkerMessage::GpclientAuth(
            epoch,
            Err(backend::AUTH_CANCELLED.to_string()),
        ));

        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
        assert!(engine.pending_connect_target.is_none());
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));
        assert!(!events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_))));
    }

    #[test]
    fn cancelling_connecting_terminates_the_owned_child_without_poll_resurrection() {
        let mut engine = test_engine(Backend::Gpclient);
        let target = engine
            .config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap();
        engine.pending_connect_target = Some(target);
        engine.sudo_inflight = Some(7);
        let child = sleeper();
        let pid = child.pid();
        engine.connection.start_gpclient(ChildGuard::new(child));
        engine.sync_state();
        engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Connecting);
        assert!(engine.snapshot().has_child);
        assert!(!engine.snapshot().auth_cancelling);

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
        assert!(!engine.snapshot().has_child);
        assert!(!engine.connection.has_child());
        assert!(stopped_process(pid));
        assert!(engine.pending_connect_target.is_none());
        assert!(engine.sudo_inflight.is_none());
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));

        // A later poll with the stale Disconnected status must stay
        // Disconnected; the cleared child cannot turn it back into Connecting.
        engine.apply_client_snapshot(client_snapshot("Disconnected", None));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().has_child);

        // Repeating the cancel is a no-op.
        engine.cancel_auth();
        assert!(engine.take_events().is_empty());
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    }

    #[test]
    fn cancelling_poll_derived_connecting_without_backend_clears_state() {
        let mut engine = test_engine(Backend::None);
        engine.connection.reconcile(VpnState::Connecting, false);
        engine.sync_state();
        engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Connecting);
        assert!(!engine.snapshot().has_child);

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().auth_cancelling);
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));

        engine.cancel_auth();
        assert!(engine.take_events().is_empty());
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    }

    #[test]
    fn cancel_while_already_disconnecting_is_a_no_op() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
        assert!(!engine.snapshot().auth_cancelling);
        assert!(engine.take_events().is_empty());
    }

    #[test]
    fn free_disconnect_success_queues_disconnected() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.reset(VpnState::Connected);
        engine.snapshot.state = VpnState::Connected;
        let epoch = engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();

        engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));
        assert!(events.contains(&EngineEvent::Log("gpclient: disconnected".to_string())));
    }

    #[test]
    fn expired_sudo_on_disconnect_requests_the_password_again() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.reset(VpnState::Connected);
        engine.snapshot.state = VpnState::Connected;
        let epoch = engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();

        engine.handle_worker(WorkerMessage::GpclientDisconnected(
            epoch,
            Err("sudo: a password is required".to_string()),
        ));

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
        assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Disconnect));
        assert!(events.contains(&EngineEvent::SudoRequired {
            purpose: SudoPurpose::Disconnect,
        }));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
    }

    #[test]
    fn official_connect_and_disconnect_results_queue_semantic_events() {
        let mut engine = test_engine(Backend::Official);
        let epoch = engine.connection.begin_official_connect();
        engine.sync_state();
        engine.take_events();

        engine.handle_worker(WorkerMessage::OfficialConnect(
            epoch,
            Ok(vec!["connected".to_string()]),
        ));

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Connected);
        assert!(events.contains(&EngineEvent::Log("connected".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Connected)));
        assert!(events.contains(&EngineEvent::Connected));

        let epoch = engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();
        engine.handle_worker(WorkerMessage::OfficialDisconnect(
            epoch,
            Ok(vec!["disconnected".to_string()]),
        ));

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(events.contains(&EngineEvent::Log("disconnected".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        assert!(events.contains(&EngineEvent::Disconnected));
    }

    #[test]
    fn stale_worker_results_are_ignored() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.reset(VpnState::Connected);
        engine.snapshot.state = VpnState::Connected;
        engine.take_events();

        engine.handle_worker(WorkerMessage::GpclientDisconnected(42, Ok(())));
        engine.handle_worker(WorkerMessage::GpclientAuth(
            42,
            Ok(AuthResult {
                cookie: "cookie".to_string(),
                logs: Vec::new(),
                sudo_ready: true,
            }),
        ));
        engine.handle_worker(WorkerMessage::SudoAuth(42, Err("old".to_string())));

        assert_eq!(engine.snapshot().state, VpnState::Connected);
        assert!(engine.take_events().is_empty());
    }

    #[test]
    fn busy_state_cannot_be_regressed_by_a_stale_snapshot() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.begin_auth();
        engine.sync_state();
        engine.take_events();

        engine.apply_client_snapshot(client_snapshot("Disconnected", None));
        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

        engine
            .connection
            .begin_waiting_sudo(SudoAction::Connect, None);
        engine.sync_state();
        engine.take_events();
        engine.apply_client_snapshot(client_snapshot("Connected", None));
        assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    }

    #[test]
    fn a_successful_poll_clears_only_its_own_error() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.set_error("connect failed");
        engine
            .connection
            .set_poll_error(Some("pgrep timed out".to_string()));
        engine.take_events();

        engine.apply_client_snapshot(client_snapshot("Unknown", Some("pgrep timed out")));
        assert_eq!(engine.snapshot().error.as_deref(), Some("connect failed"));

        engine.apply_client_snapshot(client_snapshot("Disconnected", None));
        assert_eq!(engine.snapshot().error.as_deref(), Some("connect failed"));
    }

    #[test]
    fn polling_errors_are_reported_and_clear_again() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.reset(VpnState::Disconnected);
        engine.snapshot.state = VpnState::Disconnected;
        engine.take_events();

        engine.apply_client_snapshot(client_snapshot("Unknown", Some("ip timed out")));
        assert_eq!(engine.snapshot().error.as_deref(), Some("ip timed out"));
        assert!(engine
            .take_events()
            .contains(&EngineEvent::Error("ip timed out".to_string())));

        engine.apply_client_snapshot(client_snapshot("Disconnected", None));
        assert!(engine.snapshot().error.is_none());
    }

    #[test]
    fn connecting_requires_a_configured_target_and_runs_nothing() {
        let (set, _official, _gpclient) = fake_backends(Backend::Gpclient);
        let mut engine = Engine::with_backends(Config::default(), set);
        engine.backend = Backend::Gpclient;
        engine.preference = BackendPreference::Gpclient;
        engine.connection.reset(VpnState::Disconnected);
        engine.snapshot =
            EngineSnapshot::from_config(&engine.config, engine.preference, Backend::Gpclient);
        engine.snapshot.state = VpnState::Disconnected;
        engine.events.clear();

        engine.connect();

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_))));
        assert!(!events.contains(&EngineEvent::AuthStarted));
    }

    #[test]
    fn connect_while_busy_is_only_logged() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.begin_auth();
        engine.sync_state();
        engine.take_events();

        engine.connect();

        let events = engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
        assert_eq!(
            events,
            vec![EngineEvent::Log("already connected or busy".to_string())]
        );
    }

    #[test]
    fn take_events_drains_and_splits_log_lines() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.push_log("first\nsecond");
        assert_eq!(
            engine.take_events(),
            vec![
                EngineEvent::Log("first".to_string()),
                EngineEvent::Log("second".to_string()),
            ]
        );
        assert!(engine.take_events().is_empty());
    }

    #[test]
    fn replacing_config_while_connected_keeps_the_connection_state() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.connected();
        engine.snapshot.state = VpnState::Connected;
        engine.take_events();

        engine.replace_config(config_with("official"));

        assert_eq!(engine.snapshot().state, VpnState::Connected);
        assert_eq!(engine.snapshot().active_profile, "work");
    }

    #[test]
    fn cancelling_owned_connecting_kills_a_new_session_descendant() {
        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        let pid_file = std::env::temp_dir().join(format!(
            "gp-gui-engine-session-descendant-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&pid_file);
        let script = format!(
            "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
            pid_file.display()
        );
        let child = spawn_child(
            SpawnSpec::new("sh")
                .args(["-c", &script])
                .process_group(true),
        );
        let leader = child.pid();
        let descendant = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    break pid;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // The fake backend hands the engine the platform child exactly like
        // the real gpclient backend does.
        gpclient.set_gpclient_start(Ok(GpclientStart::Running(child)));
        let target = engine
            .config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap();
        engine.pending_connect_target = Some(target);
        engine.start_gpclient("cookie".to_string());
        assert!(gpclient.calls().contains(&FakeCall::GpclientStart {
            host: "gw.example.com".to_string(),
        }));
        engine.take_events();
        assert_eq!(engine.snapshot().state, VpnState::Connecting);
        assert!(engine.snapshot().has_child);

        engine.cancel_auth();

        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(!engine.snapshot().has_child);
        assert!(stopped_process(leader));
        assert!(stopped_process(descendant));
        let events = engine.take_events();
        assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
        let _ = std::fs::remove_file(&pid_file);
    }

    #[test]
    fn official_connect_and_disconnect_run_through_the_injected_backend() {
        let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Official);
        official.set_connect_result(Ok(vec!["fake connected".to_string()]));
        official.set_disconnect_result(Ok(vec!["fake disconnected".to_string()]));

        engine.connect();
        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        assert!(events.contains(&EngineEvent::AuthStarted));
        assert!(events.contains(&EngineEvent::Log("fake connected".to_string())));
        assert_eq!(engine.snapshot().state, VpnState::Connected);

        engine.disconnect();
        wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Disconnected)
        });
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);

        assert_eq!(
            official.calls(),
            vec![
                FakeCall::Connect {
                    portal: "vpn.example.com".to_string(),
                    username: "alice".to_string(),
                },
                FakeCall::Disconnect,
            ]
        );
        assert!(gpclient.calls().is_empty());
    }

    #[test]
    fn official_connect_warns_about_unsupported_profile_options() {
        let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
        official.set_connect_result(Ok(Vec::new()));
        let mut config = engine.config.clone();
        config.set_options(crate::config::ConnectionOptions {
            hip: true,
            mtu: Some(1300),
            ..Default::default()
        });
        engine.config = config;

        engine.connect();
        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        assert!(events.contains(&EngineEvent::Log(
            "warning: not supported by the official backend, ignored: HIP report, MTU".to_string()
        )));
    }

    #[test]
    fn gpclient_auth_failure_and_disconnect_use_the_injected_backend() {
        let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
        gpclient.set_gpclient_disconnect_result(Ok(()));

        engine.connect();
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });
        assert!(events.contains(&EngineEvent::Log(
            "> fake-gpauth gw.example.com".to_string()
        )));
        assert!(events.contains(&EngineEvent::Error("no browser".to_string())));

        engine.connection.connected();
        engine.sync_state();
        engine.take_events();
        engine.disconnect();
        wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Disconnected)
        });

        let calls = gpclient.calls();
        assert!(calls.contains(&FakeCall::GpclientAuth {
            host: "gw.example.com".to_string(),
        }));
        assert!(calls.contains(&FakeCall::GpclientDisconnect));
        assert!(official.calls().is_empty());
    }

    #[test]
    fn refresh_and_detection_use_the_injected_backend() {
        let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::None);
        assert_eq!(engine.backend(), Backend::None);
        assert_eq!(engine.snapshot().state, VpnState::NoBackend);
        engine.refresh();
        assert_eq!(engine.snapshot().state, VpnState::NoBackend);
        assert!(official.calls().is_empty() && gpclient.calls().is_empty());

        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_snapshot(client_snapshot("Connected", None));
        engine.refresh();
        assert_eq!(engine.snapshot().state, VpnState::Connected);
        // The poll also refreshes gateway names once per state; the session
        // lifetime is only read for a tunnel this engine owns.
        assert_eq!(
            gpclient.calls(),
            vec![FakeCall::Snapshot, FakeCall::KnownGateways]
        );
    }

    #[test]
    fn poll_for_a_stopped_tunnel_escalates_to_explicit_error() {
        let mut engine = test_engine(Backend::Gpclient);
        let identity = ProcessIdentity {
            pid: 4242,
            start_ticks: 99,
        };
        engine.take_events();

        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Connecting);
        engine.take_events();

        // Mirror the poll-derived cancel path: remember the verified tunnel
        // process before the backend disconnect operation completes.
        engine.connection.suppress_stale_polls();
        engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();
        let epoch = engine.connection.operation_epoch();
        engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        engine.take_events();

        // Repeated stale polls for the same process never resurrect Connecting.
        for _ in 0..3 {
            engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
            assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        }
        engine.take_events();

        // After the confirmation timeout the same process becomes an explicit
        // Error instead of looping.
        engine
            .connection
            .backdate_stop_suppression(Duration::from_secs(11));
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Error);
        let events = engine.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            EngineEvent::Error(message) if message.contains("4242")
        )));
        assert!(events.contains(&EngineEvent::StateChanged(VpnState::Error)));

        // Subsequent polls for that same process stay in Error without new
        // state churn; a different verified tunnel process is adopted.
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Error);
        assert!(engine.take_events().is_empty());

        let other = ProcessIdentity {
            pid: 4243,
            start_ticks: 100,
        };
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(other)));
        assert_eq!(engine.snapshot().state, VpnState::Connecting);
    }

    #[test]
    fn failed_poll_derived_disconnect_stays_error_without_bouncing() {
        let mut engine = test_engine(Backend::Gpclient);
        let identity = ProcessIdentity {
            pid: 5151,
            start_ticks: 12,
        };
        engine.take_events();
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        engine.take_events();

        engine.connection.suppress_stale_polls();
        engine.connection.begin_disconnect();
        engine.sync_state();
        engine.take_events();
        let epoch = engine.connection.operation_epoch();
        engine.handle_worker(WorkerMessage::GpclientDisconnected(
            epoch,
            Err("gpclient process 5151 is running without a valid lock file".to_string()),
        ));
        assert_eq!(engine.snapshot().state, VpnState::Error);
        assert!(engine
            .snapshot()
            .error
            .as_deref()
            .is_some_and(|error| error.contains("without a valid lock file")));
        engine.take_events();

        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Error);
        assert!(engine.take_events().is_empty());
    }

    #[test]
    fn replacing_config_never_starts_a_connection() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.take_events();

        engine.replace_config(config_with("gpclient"));

        let events = engine.take_events();
        assert!(!events
            .iter()
            .any(|event| matches!(event, EngineEvent::AuthStarted | EngineEvent::Connected)));
        engine.apply_client_snapshot(client_snapshot("Disconnected", None));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        let events = engine.take_events();
        assert!(!events
            .iter()
            .any(|event| matches!(event, EngineEvent::AuthStarted)));
        assert!(!engine.snapshot().auth_cancelling);
    }

    // -----------------------------------------------------------------
    // Session lifecycle
    // -----------------------------------------------------------------

    fn session_expiring(events: &[EngineEvent]) -> Vec<ExpiryWarning> {
        events
            .iter()
            .filter_map(|event| match event {
                EngineEvent::SessionExpiring { warning, .. } => Some(*warning),
                _ => None,
            })
            .collect()
    }

    fn scheduled(events: &[EngineEvent]) -> Vec<(u32, Duration)> {
        events
            .iter()
            .filter_map(|event| match event {
                EngineEvent::ReconnectScheduled { attempt, delay, .. } => Some((*attempt, *delay)),
                _ => None,
            })
            .collect()
    }

    fn info_expiring_in(remaining: Duration) -> SessionInfo {
        SessionInfo {
            expires_at: SystemTime::now() + remaining,
            lifetime: Some(Duration::from_secs(3600)),
            warning_prior: None,
            gateway_allows_extension: false,
        }
    }

    /// Official fake engine that connected through `connect()`, so the
    /// session is armed and established. Events are drained.
    fn connected_official_engine() -> (Engine, Arc<FakeBackend>) {
        let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
        official.set_connect_result(Ok(vec![]));
        official.set_disconnect_result(Ok(vec![]));
        engine.connect();
        wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        official.clear_calls();
        (engine, official)
    }

    /// Simulate the tunnel dying on its own (e.g. gpclient exited non-zero).
    fn drop_tunnel(engine: &mut Engine) -> Vec<EngineEvent> {
        engine.connection.failed();
        engine.sync_state();
        engine.take_events()
    }

    #[test]
    fn session_expiry_emits_ten_and_two_minute_warnings_once() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.connected();
        engine.sync_state();
        engine.take_events();

        engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(3600)));
        engine.sync_lifecycle_fields();
        assert!(engine.snapshot().session_expires_at.is_some());
        let expires_at = engine.lifecycle.session.as_ref().unwrap().expires_at;

        engine.check_session_expiry(expires_at - Duration::from_secs(11 * 60));
        assert!(session_expiring(&engine.take_events()).is_empty());

        engine.check_session_expiry(expires_at - Duration::from_secs(9 * 60));
        let events = engine.take_events();
        assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);
        assert!(events.contains(&EngineEvent::SessionExpiring {
            warning: ExpiryWarning::TenMinutes,
            expires_at,
        }));
        engine.check_session_expiry(expires_at - Duration::from_secs(8 * 60));
        assert!(session_expiring(&engine.take_events()).is_empty());

        engine.check_session_expiry(expires_at - Duration::from_secs(90));
        assert_eq!(
            session_expiring(&engine.take_events()),
            vec![ExpiryWarning::TwoMinutes]
        );
        engine.check_session_expiry(expires_at - Duration::from_secs(30));
        assert!(session_expiring(&engine.take_events()).is_empty());

        // Leaving Connected forgets the lifetime and the warnings.
        engine.connection.disconnected();
        engine.sync_state();
        assert!(engine.lifecycle.session.is_none());
        assert!(engine.snapshot().session_expires_at.is_none());
    }

    #[test]
    fn late_first_observation_emits_only_the_most_urgent_warning() {
        let mut engine = test_engine(Backend::Gpclient);
        engine.connection.connected();
        engine.sync_state();
        engine.take_events();
        engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(60)));

        engine.check_session_expiry(SystemTime::now());
        assert_eq!(
            session_expiring(&engine.take_events()),
            vec![ExpiryWarning::TwoMinutes]
        );
        engine.check_session_expiry(SystemTime::now());
        assert!(session_expiring(&engine.take_events()).is_empty());
    }

    #[test]
    fn refresh_reads_the_session_lifetime_for_an_owned_tunnel() {
        let (mut engine, official) = connected_official_engine();
        official.set_snapshot(Snapshot {
            backend: Backend::Official,
            ..client_snapshot("Connected", None)
        });
        official.set_session_info(Some(info_expiring_in(Duration::from_secs(5 * 60))));

        engine.refresh();
        let events = engine.take_events();

        assert!(engine.snapshot().session_expires_at.is_some());
        assert!(official.calls().contains(&FakeCall::SessionInfo));
        // Already inside the 10 minute window on first sight.
        assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);

        // An expired lifetime from a stale log is ignored.
        let (mut stale, official) = connected_official_engine();
        official.set_snapshot(Snapshot {
            backend: Backend::Official,
            ..client_snapshot("Connected", None)
        });
        official.set_session_info(Some(SessionInfo {
            expires_at: SystemTime::now() - Duration::from_secs(1),
            ..info_expiring_in(Duration::ZERO)
        }));
        stale.refresh();
        assert!(stale.snapshot().session_expires_at.is_none());
    }

    #[test]
    fn unexpected_drop_does_not_reconnect_unless_opted_in() {
        let (mut engine, official) = connected_official_engine();
        assert!(!engine.config.session.auto_reconnect);

        let events = drop_tunnel(&mut engine);

        assert!(scheduled(&events).is_empty());
        assert!(engine.snapshot().reconnect.is_none());
        assert!(official.calls().is_empty());
    }

    #[test]
    fn auto_reconnect_backs_off_and_gives_up() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;
        official.set_connect_result(Err(BackendError::failed("gateway unreachable")));

        let events = drop_tunnel(&mut engine);
        assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
        let status = engine.snapshot().reconnect.expect("pending reconnect");
        assert_eq!(status.reason, ReconnectReason::AutoReconnect);
        assert_eq!((status.attempt, status.max_attempts), (1, 5));

        // Nothing happens before the backoff elapses.
        engine.check_reconnect(Instant::now());
        assert!(official.calls().is_empty());

        let expected = [10, 20, 40, 60];
        for (index, delay) in expected.iter().enumerate() {
            let attempt = index as u32 + 1;
            engine.check_reconnect(Instant::now() + Duration::from_secs(61));
            let events = wait_for_events(&mut engine, |events| {
                events
                    .iter()
                    .any(|event| matches!(event, EngineEvent::ReconnectScheduled { .. }))
            });
            assert!(events.contains(&EngineEvent::Reconnecting {
                reason: ReconnectReason::AutoReconnect,
                attempt,
            }));
            assert_eq!(
                scheduled(&events),
                vec![(attempt + 1, Duration::from_secs(*delay))]
            );
        }

        engine.check_reconnect(Instant::now() + Duration::from_secs(61));
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::ReconnectGaveUp { .. }))
        });
        assert!(events.contains(&EngineEvent::ReconnectGaveUp { attempts: 5 }));
        assert!(engine.snapshot().reconnect.is_none());
        let connects = official
            .calls()
            .iter()
            .filter(|call| matches!(call, FakeCall::Connect { .. }))
            .count();
        assert_eq!(connects, 5);
    }

    #[test]
    fn successful_auto_reconnect_resets_the_backoff() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;

        drop_tunnel(&mut engine);
        engine.check_reconnect(Instant::now() + Duration::from_secs(6));
        wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        assert_eq!(engine.lifecycle.attempt, 0);

        official.set_connect_result(Err(BackendError::failed("down")));
        let events = drop_tunnel(&mut engine);
        assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
    }

    #[test]
    fn user_disconnect_never_auto_reconnects() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;

        engine.disconnect();
        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Disconnected)
        });

        assert!(scheduled(&events).is_empty());
        assert!(engine.snapshot().reconnect.is_none());
        engine.check_reconnect(Instant::now() + Duration::from_secs(120));
        assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
    }

    #[test]
    fn user_cancel_drops_a_pending_reconnect() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;
        drop_tunnel(&mut engine);
        assert!(engine.snapshot().reconnect.is_some());

        engine.cancel_auth();
        let events = engine.take_events();

        assert!(events.contains(&EngineEvent::ReconnectCancelled));
        assert!(engine.snapshot().reconnect.is_none());
        engine.check_reconnect(Instant::now() + Duration::from_secs(120));
        assert!(official.calls().is_empty());
    }

    #[test]
    fn cancelling_an_auto_reconnect_sign_in_stops_the_cycle() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;
        official.set_connect_result(Err(BackendError::Cancelled));
        drop_tunnel(&mut engine);

        engine.check_reconnect(Instant::now() + Duration::from_secs(6));
        assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
        engine.cancel_auth();
        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::StateChanged(VpnState::Disconnected))
        });

        // The unchanged cancel path finished the sign-in; no new attempt.
        assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
        assert!(scheduled(&events).is_empty());
        assert!(engine.snapshot().reconnect.is_none());
        assert!(!engine.lifecycle.armed);
    }

    #[test]
    fn turning_auto_reconnect_off_drops_a_pending_attempt() {
        let (mut engine, _official) = connected_official_engine();
        engine.config.session.auto_reconnect = true;
        drop_tunnel(&mut engine);
        assert!(engine.snapshot().reconnect.is_some());

        let config = config_with("official");
        engine.replace_config(config);

        assert!(engine.snapshot().reconnect.is_none());
    }

    #[test]
    fn retry_while_connected_disconnects_then_signs_in_again() {
        let (mut engine, official) = connected_official_engine();

        engine.retry();
        assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
        let pending = engine
            .snapshot()
            .reconnect
            .expect("reconnect after teardown");
        assert_eq!(pending.reason, ReconnectReason::Retry);
        assert_eq!(pending.at, None);

        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        assert!(events.contains(&EngineEvent::Disconnected));
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::Retry,
            attempt: 0,
        }));
        assert_eq!(
            official.calls(),
            vec![
                FakeCall::Disconnect,
                FakeCall::Connect {
                    portal: "vpn.example.com".to_string(),
                    username: "alice".to_string(),
                },
            ]
        );
    }

    #[test]
    fn extend_session_reauthenticates_and_a_failed_teardown_abandons_it() {
        let (mut engine, official) = connected_official_engine();
        official.set_disconnect_result(Err(BackendError::failed("busy")));

        engine.extend_session();
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });

        assert!(events.contains(&EngineEvent::Log(
            "reconnect abandoned: the tunnel could not be stopped".to_string()
        )));
        assert!(engine.snapshot().reconnect.is_none());
        assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
    }

    #[test]
    fn switch_gateway_signs_in_directly_to_the_chosen_gateway() {
        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        engine.config.set_mode(ConnectMode::Portal);
        gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
        gpclient.set_known_gateways(vec![GatewayInfo {
            name: "Backup".to_string(),
            host: "gw2.example.com".to_string(),
        }]);
        engine.refresh();
        let hosts: Vec<String> = engine
            .snapshot()
            .known_gateways
            .iter()
            .map(|gateway| gateway.host.clone())
            .collect();
        assert_eq!(
            hosts,
            vec!["gw2.example.com", "gw.example.com", "vpn.example.com"]
        );
        assert!(engine.snapshot().can_switch_gateway);
        engine.take_events();

        engine.switch_gateway("https://gw2.example.com/");
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::SwitchGateway,
            attempt: 0,
        }));
        assert!(gpclient.calls().contains(&FakeCall::GpclientAuth {
            host: "gw2.example.com".to_string(),
        }));

        // Retry keeps the switched gateway; a plain Connect forgets it.
        engine.retry();
        wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });
        engine.connect();
        wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });
        let hosts: Vec<String> = gpclient
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                FakeCall::GpclientAuth { host } => Some(host),
                _ => None,
            })
            .collect();
        assert_eq!(
            hosts,
            vec!["gw2.example.com", "gw2.example.com", "vpn.example.com"]
        );
    }

    #[test]
    fn switch_gateway_is_refused_for_the_official_backend() {
        let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
        engine.switch_gateway("gw2.example.com");
        assert!(engine.snapshot().error.is_some());
        assert!(official.calls().is_empty());
        assert!(!engine.snapshot().can_switch_gateway);
    }

    #[test]
    fn clear_credentials_and_retry_clears_then_reconnects() {
        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_clear_credentials_result(Ok(CredentialClearReport {
            removed: vec![std::path::PathBuf::from(
                "/home/u/.local/share/com.yuezk.gpauth",
            )],
            failed: Vec::new(),
            notes: Vec::new(),
        }));
        gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));

        engine.clear_credentials_and_retry();
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Error(_)))
        });

        assert!(events.contains(&EngineEvent::CredentialsCleared {
            removed: 1,
            failed: 0,
        }));
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::ClearCredentials,
            attempt: 0,
        }));
        let calls = gpclient.calls();
        let cleared = calls
            .iter()
            .position(|call| *call == FakeCall::ClearCredentials)
            .unwrap();
        let auth = calls
            .iter()
            .position(|call| matches!(call, FakeCall::GpclientAuth { .. }))
            .unwrap();
        assert!(cleared < auth);
    }

    #[test]
    fn clear_credentials_discards_a_held_cookie_and_failures_do_not_retry() {
        let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
        engine.clear_credentials_and_retry();
        assert!(official.calls().contains(&FakeCall::ClearCredentials));
        assert!(!official
            .calls()
            .iter()
            .any(|call| matches!(call, FakeCall::Connect { .. })));

        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_clear_credentials_result(Ok(CredentialClearReport::default()));
        engine.begin_sudo_connect("cookie".to_string());
        engine.take_events();
        engine.clear_credentials().expect("cleared");
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
        assert!(engine.connection.sudo_action().is_none());
    }

    #[test]
    fn network_up_reconnects_only_a_dropped_session_when_enabled() {
        let (mut engine, official) = connected_official_engine();

        // Still connected: nothing to do even when enabled.
        engine.config.session.reconnect_on_network_change = true;
        engine.handle_system_event(SystemEvent::NetworkUp);
        assert!(official.calls().is_empty());

        drop_tunnel(&mut engine);
        engine.config.session.reconnect_on_network_change = false;
        engine.handle_system_event(SystemEvent::NetworkUp);
        assert!(official.calls().is_empty());

        engine.config.session.reconnect_on_network_change = true;
        engine.handle_system_event(SystemEvent::NetworkUp);
        let events = wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        });
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::NetworkChanged,
            attempt: 0,
        }));
    }

    #[test]
    fn network_up_after_a_user_disconnect_does_nothing() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.reconnect_on_network_change = true;
        engine.disconnect();
        wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Disconnected)
        });
        official.clear_calls();

        engine.handle_system_event(SystemEvent::Resumed);
        engine.handle_system_event(SystemEvent::NetworkUp);
        assert!(official.calls().is_empty());
    }

    #[test]
    fn a_drop_right_after_resume_reconnects_immediately() {
        let (mut engine, official) = connected_official_engine();
        engine.config.session.reconnect_on_network_change = true;

        engine.handle_system_event(SystemEvent::Suspending);
        engine.handle_system_event(SystemEvent::Resumed);
        assert!(official.calls().is_empty(), "tunnel still up after resume");

        let mut events = drop_tunnel(&mut engine);
        events.extend(wait_for_events(&mut engine, |events| {
            events.contains(&EngineEvent::Connected)
        }));
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::Resumed,
            attempt: 0,
        }));
    }
}
