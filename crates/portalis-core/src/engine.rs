use crate::backend::{
    self, AuthResult, Backend, BackendPreference, BackendSet, Details, GpclientStart, Snapshot,
};
use crate::config::{normalize_server, AuthMethod, ClientOs, Config, ConnectMode, ConnectTarget};
use crate::connection::{AuthCancelReason, ChildGuard, Connection, ReconcileOutcome, SudoAction};
use crate::failure::Failure;
use crate::platform::SystemEvent;
use crate::session::{
    self, CredentialClearReport, ExpiryWarning, GatewayInfo, ReconnectReason, SessionInfo,
    MAX_RECONNECT_ATTEMPTS,
};
use crate::vpn_state::VpnState;
use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use zeroize::Zeroize;

const AUTH_TIMEOUT: Duration = Duration::from_secs(180);
// A cancelled auth worker that never confirms exit would leave the UI stuck on "Cancelling...".
const AUTH_CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RESUME_RECONNECT_WINDOW: Duration = Duration::from_secs(120);

mod cancellation;
mod connect;
mod event;
mod lifecycle;
mod quit;
mod snapshot;
mod worker;

pub use event::{EngineEvent, SudoPurpose};
use lifecycle::*;
pub use quit::QuitStop;
pub use snapshot::{EngineSnapshot, ReconnectStatus};
use worker::*;

fn zero_string(value: &mut String) {
    value.zeroize();
}

fn log_hint(path: Option<&std::path::Path>) -> String {
    path.map(|path| format!(". See {}", path.display()))
        .unwrap_or_default()
}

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
    quit_stop: QuitStop,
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
        // Do not leave a worker running with no frontend to report to.
        if let Some(control) = self.connection.auth_control() {
            let _ = control.cancel_now();
        }
        let _ = self.connection.cancel_auth();
        let _ = self.connection.cancel_sudo();
    }
}

impl Engine {
    pub fn new(config: Config) -> Self {
        Self::with_backends(config, BackendSet::system())
    }

    pub fn with_backends(config: Config, backends: BackendSet) -> Self {
        let preference = BackendPreference::parse(config.backend());
        let backend = backends.detect(preference);
        let snapshot = EngineSnapshot::from_config(&config, preference, backend);
        let connection = Connection::new(snapshot.state);
        let (worker_tx, worker_rx) = mpsc::channel();
        let engine = Self {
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
            quit_stop: QuitStop::default(),
        };
        engine.sync_quit_target();
        engine
    }

    pub fn redetect_backends(&mut self) {
        if self.connection.is_active() || self.connection.has_child() {
            return;
        }
        self.backends = BackendSet::from_platform(backend::refresh_default_platform());
        self.preference = BackendPreference::parse(self.config.backend());
        self.backend = self.backends.detect(self.preference);
        self.sync_quit_target();
        self.refresh();
    }

    // Reconcile polls with local actions so a stale poll cannot regress an active phase.
    pub fn refresh(&mut self) {
        self.pump();
        let snapshot = self.backends.snapshot(self.preference);
        self.apply_client_snapshot(snapshot);
        self.sync_quit_target();
        self.refresh_session_details();
    }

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

    pub fn sudo_purpose(&self) -> Option<SudoPurpose> {
        self.connection.sudo_action().map(SudoPurpose::from)
    }

    pub fn take_events(&mut self) -> Vec<EngineEvent> {
        self.pump();
        self.events.drain(..).collect()
    }

    // Keep the active connection's state and child so editing settings cannot kill a tunnel.
    pub fn replace_config(&mut self, config: Config) {
        let previous_state = self.snapshot.state;
        let active = self.connection.is_active() || self.connection.has_child();
        self.config = config;
        self.preference = BackendPreference::parse(self.config.backend());
        self.backend = self.backends.detect(self.preference);
        self.sync_quit_target();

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
            self.push_log("auto-reconnect turned off, pending attempt dropped");
        }
        self.sync_lifecycle_fields();
    }

    fn pump(&mut self) {
        self.reap_child();
        while let Ok(message) = self.worker_rx.try_recv() {
            self.handle_worker(message);
        }
        self.check_disconnect_timeout();
        self.check_auth_timeout();
        self.check_reconnect(Instant::now());
        self.check_session_expiry(SystemTime::now());
    }

    fn check_disconnect_timeout(&mut self) {
        if !self
            .connection
            .disconnect_elapsed()
            .is_some_and(|elapsed| elapsed >= DISCONNECT_TIMEOUT)
        {
            return;
        }
        self.connection.force_disconnected();
        self.push_log("disconnect timed out, treating the tunnel as down");
        self.sync_state();
    }

    fn sync_state(&mut self) {
        let previous = self.snapshot.state;
        let state = self.connection.state();
        self.snapshot.state = state;
        self.snapshot.has_child = self.connection.has_child();
        self.snapshot.auth_cancelling = self.connection.is_auth_cancelling();
        self.transition_state(previous, state);
        self.sync_lifecycle_fields();
        self.sync_quit_target();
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
                let message = "no backend installed, nothing to clear".to_string();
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

    fn push_log(&mut self, message: impl Into<String>) {
        let message = message.into();
        for line in message.lines() {
            let line = line.trim();
            if !line.is_empty() {
                self.events.push_back(EngineEvent::Log(line.to_string()));
            }
        }
    }

    fn set_failure(&mut self, failure: Failure) {
        self.snapshot.error = Some(failure.clone());
        self.events.push_back(EngineEvent::Error(failure));
    }

    fn set_error(&mut self, message: impl Into<String>) {
        self.set_failure(Failure::local(message));
    }

    fn clear_error(&mut self) {
        self.snapshot.error = None;
    }
}

#[cfg(test)]
mod tests;
