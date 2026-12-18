//! State and connection engine shared by the GPUI app and future frontends.
//!

use crate::backend::{
    self, AuthResult, Backend, BackendPreference, BackendSet, Details, GpclientStart, Snapshot,
};
use crate::config::{normalize_server, AuthMethod, ClientOs, Config, ConnectMode, ConnectTarget};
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

const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
// If a cancelled auth worker never confirms exit, force Disconnected so the UI cannot stay stuck
// on "Cancelling...".
const AUTH_CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
// A drop noticed this soon after resume counts as caused by the suspend.
const RESUME_RECONNECT_WINDOW: Duration = Duration::from_secs(120);

/// Everything a frontend needs to render the current state.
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
    // Offer Disconnect even when the visible state is Error while a child is still tracked.
    /// True while an owned tunnel child is still tracked after the last state change.
    pub has_child: bool,
    /// True after cancellation of an in-flight authentication has been requested and until the worker confirms that the auth process exited or the engine resets/starts a new authentication.
    pub auth_cancelling: bool,
    /// When the gateway ends the current session, if the backend reports it.
    pub session_expires_at: Option<SystemTime>,
    /// Pending reconnect (user recovery action or auto-reconnect backoff).
    pub reconnect: Option<ReconnectStatus>,
    /// Gateways seen for this portal.
    pub known_gateways: Vec<GatewayInfo>,
    /// Whether the active backend can connect to a chosen gateway.
    pub can_switch_gateway: bool,
    /// Whether the active backend owns sign-in caches portalis can clear.
    pub can_clear_credentials: bool,
}

/// A reconnect the engine will start on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectStatus {
    pub reason: ReconnectReason,
    /// 1-based auto-reconnect attempt; 0 for user-requested reconnects.
    pub attempt: u32,
    pub max_attempts: u32,
    /// When the attempt starts; `None` while the old tunnel is still being torn down.
    pub at: Option<Instant>,
}

impl EngineSnapshot {
    /// Snapshot for a freshly loaded config, before the first refresh.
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

    /// Pure mapping from a backend snapshot; used by [`Engine::refresh`] and directly by tests that cannot rely on a host backend.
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

fn zero_string(value: &mut String) {
    let mut bytes = std::mem::take(value).into_bytes();
    bytes.fill(0);
}

fn send_gpclient_auth_result(
    tx: &Sender<WorkerMessage>,
    epoch: u64,
    result: Result<AuthResult, String>,
) {
    if let Err(mpsc::SendError(WorkerMessage::GpclientAuth(_, Ok(mut auth)))) =
        tx.send(WorkerMessage::GpclientAuth(epoch, result))
    {
        zero_string(&mut auth.cookie);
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
    AuthStarted,
    SudoRequired {
        purpose: SudoPurpose,
    },
    PasswordRequired,
    Connected,
    Disconnected,
    Error(String),
    /// The password prompt rejected the credentials (or could not validate them). It belongs to the
    /// open sudo prompt, so frontends must not surface it as a connection error.
    SudoAuthFailed(String),
    /// The user asked for a teardown (disconnect, cancel, retry, gateway switch, clear
    /// credentials), so the tunnel going down is expected and must not be reported as a loss.
    UserStop,
    Log(String),
    StateChanged(VpnState),
    SessionExpiring {
        warning: ExpiryWarning,
        expires_at: SystemTime,
    },
    ReconnectScheduled {
        reason: ReconnectReason,
        attempt: u32,
        delay: Duration,
    },
    Reconnecting {
        reason: ReconnectReason,
        attempt: u32,
    },
    ReconnectGaveUp {
        attempts: u32,
    },
    ReconnectCancelled,
    CredentialsCleared {
        removed: usize,
        failed: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PlannedReconnect {
    reason: ReconnectReason,
    attempt: u32,
    gateway: Option<String>,
}

#[derive(Debug, Default)]
struct Lifecycle {
    armed: bool,
    established: bool,
    attempt: u32,
    gateway_override: Option<String>,
    after_teardown: Option<PlannedReconnect>,
    scheduled: Option<(Instant, PlannedReconnect)>,
    session: Option<SessionInfo>,
    warned: Option<ExpiryWarning>,
    known_gateways: Vec<GatewayInfo>,
    gateways_loaded_for: Option<VpnState>,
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
pub struct Engine {
    config: Config,
    preference: BackendPreference,
    backend: Backend,
    backends: BackendSet,
    snapshot: EngineSnapshot,
    connection: Connection,
    pending_connect_target: Option<ConnectTarget>,
    sudo_inflight: Option<u64>,
    password_pending: Option<u64>,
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
        let _ = self.connection.cancel_sudo();
    }
}

impl Engine {
    /// Load the config and detect the backend.
    pub fn new(config: Config) -> Self {
        Self::with_backends(config, BackendSet::system())
    }

    /// Like [`Engine::new`] with explicit backends.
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
            password_pending: None,
            events: VecDeque::new(),
            worker_tx,
            worker_rx,
            lifecycle: Lifecycle::default(),
        }
    }

    // The poll is reconciled with local actions so a stale poll cannot regress
    // WaitingBrowser/WaitingSudo/Connecting/Disconnecting.
    /// Process finished workers, reap a dead tunnel and then poll the backend once.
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

    /// Start connecting with the detected backend.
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

    /// Disconnect with the detected backend.
    pub fn disconnect(&mut self) {
        self.disarm_reconnect();
        if self.connection.state().is_busy() {
            self.push_log("already connecting or disconnecting");
            return;
        }
        // UserStop only marks a teardown that actually starts, and must precede
        // its Disconnecting transition.
        match self.backend {
            Backend::Gpclient => {
                self.events.push_back(EngineEvent::UserStop);
                self.start_gpclient_disconnect();
            }
            Backend::Official => {
                self.events.push_back(EngineEvent::UserStop);
                self.start_official_disconnect();
            }
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    /// Cancel an in-flight browser/SAML authentication, a pending sudo prompt or an in-progress tunnel startup.
    pub fn cancel_auth(&mut self) {
        // A user cancel always wins over any pending or future reconnect; the
        // cancellation paths below are unchanged.
        self.disarm_reconnect();
        if self.connection.sudo_action().is_some() {
            self.connection.cancel_sudo();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.password_pending = None;
            self.push_log("sudo authentication cancelled");
            self.sync_state();
            return;
        }
        if self.password_pending.take().is_some() {
            // No worker owns this auth phase yet, so finish cancellation immediately.
            let _ = self.connection.cancel_auth();
            let _ = self.connection.auth_cancelled();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.events.push_back(EngineEvent::UserStop);
            self.push_log("Authentication cancelled");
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
                if let Some(report) = self.connection.cancel_connecting() {
                    self.events.push_back(EngineEvent::UserStop);
                    self.pending_connect_target = None;
                    self.sudo_inflight = None;
                    self.password_pending = None;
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
                self.events.push_back(EngineEvent::UserStop);
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.password_pending = None;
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
                self.events.push_back(EngineEvent::UserStop);
                self.pending_connect_target = None;
                self.password_pending = None;
                self.push_log("Authentication cancelled");
                self.sync_state();
            }
            return;
        }
        self.events.push_back(EngineEvent::UserStop);
        self.push_log("Cancelling authentication...");
        self.sync_state();
    }

    // The password is zeroed after `sudo -S -v` finishes; the engine never stores it.
    /// Hand a sudo password to the worker.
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

    // `--passwd-on-stdin` reuses the cookie handoff through AuthResult; the
    // password is zeroed as soon as the engine finishes with it.
    /// Hand a VPN username/password sign-in password to the auth worker.
    pub fn submit_vpn_password(&mut self, password: impl Into<Vec<u8>>) -> Result<(), String> {
        let mut password = password.into();
        if self.password_pending.is_none() {
            password.fill(0);
            return Err("no password prompt is active".to_string());
        }
        if password.is_empty() {
            password.fill(0);
            return Err("password cannot be empty".to_string());
        }
        let Some(target) = self.pending_connect_target.clone() else {
            password.fill(0);
            self.password_pending = None;
            return Err("connection target expired; reconnect".to_string());
        };
        let password = match String::from_utf8(password) {
            Ok(password) => password,
            Err(error) => {
                let mut bytes = error.into_bytes();
                bytes.fill(0);
                return Err("password must be valid UTF-8".to_string());
            }
        };
        let Some(epoch) = self.password_pending.take() else {
            let mut bytes = password.into_bytes();
            bytes.fill(0);
            return Err("no password prompt is active".to_string());
        };

        self.clear_error();
        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let sudo_ready = backends.gpclient().sudo_connect_ready_for(&target.options);
            let result = AuthResult {
                cookie: password,
                logs: Vec::new(),
                sudo_ready,
            };
            send_gpclient_auth_result(&tx, epoch, Ok(result));
        });
        Ok(())
    }

    /// Process worker results and return every queued event.
    pub fn take_events(&mut self) -> Vec<EngineEvent> {
        self.pump();
        self.events.drain(..).collect()
    }

    // An active connection keeps its state and tracked child so editing settings cannot silently
    // kill a tunnel.
    /// Swap in a config that was edited elsewhere (for future settings writes).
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
            self.password_pending = None;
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
        self.password_pending = None;
        if target.options.auth_method == AuthMethod::Password {
            if target.username.trim().is_empty() {
                self.set_error(
                    "Username and password sign-in needs a username; set it in Settings › Connection.",
                );
                return;
            }
            let (epoch, _control) = self.connection.begin_auth();
            self.pending_connect_target = Some(target);
            self.password_pending = Some(epoch);
            self.push_log("enter the VPN password to continue");
            self.events.push_back(EngineEvent::AuthStarted);
            self.events.push_back(EngineEvent::PasswordRequired);
            self.sync_state();
            return;
        }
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
            send_gpclient_auth_result(&tx, epoch, result);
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

    fn start_gpclient(&mut self, mut cookie: String) {
        let Some(target) = self.pending_connect_target.clone() else {
            zero_string(&mut cookie);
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
                zero_string(&mut cookie);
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
                    zero_string(&mut cookie);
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
                zero_string(&mut cookie);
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
        let Some(mut request) = self.connection.take_sudo_request() else {
            return;
        };
        self.sudo_inflight = None;
        self.clear_error();
        self.push_log("sudo authenticated");

        let action = request.action;
        match action {
            SudoAction::Connect => {
                if let Some(cookie) = request.cookie.take() {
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
                    if let Ok(mut auth) = result {
                        zero_string(&mut auth.cookie);
                    }
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    let succeeded = match result {
                        Ok(mut auth) => {
                            zero_string(&mut auth.cookie);
                            true
                        }
                        Err(_) => false,
                    };
                    self.connection.auth_cancelled();
                    self.pending_connect_target = None;
                    self.password_pending = None;
                    self.sync_state();
                    self.report_auth_cancelled(reason, succeeded);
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
                        self.events.push_back(EngineEvent::SudoAuthFailed(error));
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
                self.password_pending = None;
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
            self.password_pending = None;
            self.push_log("Authentication timed out; cancelling...");
            self.sync_state();
        } else if self.connection.state() != previous {
            self.pending_connect_target = None;
            self.password_pending = None;
            self.set_error("authentication timed out");
            self.sync_state();
        }
    }

    fn complete_cancellation(&mut self) -> AuthCancelReason {
        self.password_pending = None;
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

    /// Retry the connection now.
    pub fn retry(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::Retry, gateway);
    }

    /// Reconnect directly to `gateway` (gpclient `--as-gateway`).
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

    // No backend can extend in place, so this re-authenticates (brief downtime).
    /// "Extend session".
    pub fn extend_session(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::ExtendSession, gateway);
    }

    // Frontends must confirm with the user first.
    /// Remove the active backend's cached sign-in data and any cookie this engine still holds for a pending sudo step.
    pub fn clear_credentials(&mut self) -> Result<CredentialClearReport, String> {
        if self.connection.sudo_action() == Some(SudoAction::Connect) {
            self.connection.cancel_sudo();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.password_pending = None;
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

    /// [`Engine::clear_credentials`], then [`Engine::retry`] when clearing succeeded.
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

    /// Feed a platform [`SystemEvent`].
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
            if reason.is_user_initiated() {
                self.events.push_back(EngineEvent::UserStop);
            }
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

    // The lifetime is only trusted for a tunnel this engine owns, so a stale log from another run
    // cannot invent an expiry.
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
mod tests;
