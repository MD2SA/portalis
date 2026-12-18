//! Scripted fake backend for tests and future engine wiring.

use crate::backend::{
    AuthResult, Backend, BackendError, BackendPreference, Details, GpclientStart, Snapshot,
    VpnBackend,
};
use crate::config::{ConnectTarget, ConnectionOptions};
use crate::connection::AuthControl;
use crate::session::{CredentialClearReport, CredentialLocation, GatewayInfo, SessionInfo};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Recorded fake backend interaction (never includes secret bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeCall {
    Snapshot,
    Connect { portal: String, username: String },
    Disconnect,
    GpaActive,
    StartGpa,
    CollectLog,
    SslOnlyStatus,
    SetSslOnly(bool),
    GpclientAuth { host: String },
    GpclientStart { host: String },
    GpclientDisconnect,
    SudoAuthenticate { password_len: usize },
    SudoConnectReady,
    DescribeGpauth { host: String },
    DescribeGpclient { host: String },
    LogPath,
    LogTail(usize),
    SessionInfo,
    KnownGateways,
    CredentialLocations,
    ClearCredentials,
}

struct FakeState {
    installed: bool,
    snapshot: Snapshot,
    calls: Vec<FakeCall>,
    connect: Result<Vec<String>, BackendError>,
    disconnect: Result<Vec<String>, BackendError>,
    gpa_active: bool,
    start_gpa: Result<(), BackendError>,
    collect_log: Result<String, BackendError>,
    ssl_only_status: Result<bool, BackendError>,
    set_ssl_only: Result<(), BackendError>,
    gpclient_auth: Result<AuthResult, BackendError>,
    gpclient_start: Option<Result<GpclientStart, BackendError>>,
    last_gpclient_stdin: Vec<u8>,
    gpclient_disconnect: Result<(), BackendError>,
    sudo_authenticate: Result<(), BackendError>,
    sudo_connect_ready: bool,
    log_path: Option<PathBuf>,
    log_tail: Result<Vec<String>, BackendError>,
    session_info: Option<SessionInfo>,
    known_gateways: Vec<GatewayInfo>,
    credential_locations: Vec<CredentialLocation>,
    clear_credentials: Result<CredentialClearReport, BackendError>,
}

fn default_error(kind: Backend, operation: &str) -> BackendError {
    BackendError::unsupported(format!(
        "{} backend does not support {operation}",
        kind.label()
    ))
}

fn default_snapshot(kind: Backend) -> Snapshot {
    if kind == Backend::None {
        return Snapshot::not_installed_for(BackendPreference::Auto);
    }
    Snapshot {
        backend: kind,
        installed: true,
        status: "Disconnected".to_string(),
        details: Details::default(),
        gpa_active: false,
        error: None,
        tunnel_process: None,
    }
}

/// Configurable in-memory [`VpnBackend`] with call recording.
pub struct FakeBackend {
    kind: Backend,
    state: Mutex<FakeState>,
}

impl FakeBackend {
    pub fn new(kind: Backend) -> Self {
        let error = default_error(kind, "operation");
        Self {
            kind,
            state: Mutex::new(FakeState {
                installed: kind != Backend::None,
                snapshot: default_snapshot(kind),
                calls: Vec::new(),
                connect: Err(error.clone()),
                disconnect: Err(error.clone()),
                gpa_active: false,
                start_gpa: Err(error.clone()),
                collect_log: Err(error.clone()),
                ssl_only_status: Err(error.clone()),
                set_ssl_only: Err(error.clone()),
                gpclient_auth: Err(error.clone()),
                gpclient_start: None,
                last_gpclient_stdin: Vec::new(),
                gpclient_disconnect: Err(error.clone()),
                sudo_authenticate: Err(error.clone()),
                sudo_connect_ready: false,
                log_path: None,
                log_tail: Err(error.clone()),
                session_info: None,
                known_gateways: Vec::new(),
                credential_locations: Vec::new(),
                clear_credentials: Err(error),
            }),
        }
    }

    fn with_state(self, update: impl FnOnce(&mut FakeState)) -> Self {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            update(&mut state);
        }
        self
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .calls
            .clone()
    }

    pub fn clear_calls(&self) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .calls
            .clear();
    }

    pub fn set_snapshot(&self, snapshot: Snapshot) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot = snapshot;
    }

    pub fn set_connect_result(&self, result: Result<Vec<String>, BackendError>) {
        self.update(|state| state.connect = result);
    }

    pub fn set_disconnect_result(&self, result: Result<Vec<String>, BackendError>) {
        self.update(|state| state.disconnect = result);
    }

    pub fn set_gpclient_auth_result(&self, result: Result<AuthResult, BackendError>) {
        self.update(|state| state.gpclient_auth = result);
    }

    /// Script the next `gpclient_start` result (consumed by one call).
    pub fn set_gpclient_start(&self, result: Result<GpclientStart, BackendError>) {
        self.update(|state| state.gpclient_start = Some(result));
    }

    pub fn last_gpclient_stdin(&self) -> Vec<u8> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_gpclient_stdin
            .clone()
    }

    pub fn set_gpclient_disconnect_result(&self, result: Result<(), BackendError>) {
        self.update(|state| state.gpclient_disconnect = result);
    }

    pub fn set_sudo_connect_ready(&self, ready: bool) {
        self.update(|state| state.sudo_connect_ready = ready);
    }

    pub fn set_session_info(&self, info: Option<SessionInfo>) {
        self.update(|state| state.session_info = info);
    }

    pub fn set_known_gateways(&self, gateways: Vec<GatewayInfo>) {
        self.update(|state| state.known_gateways = gateways);
    }

    pub fn set_clear_credentials_result(
        &self,
        result: Result<CredentialClearReport, BackendError>,
    ) {
        self.update(|state| state.clear_credentials = result);
    }

    pub fn with_credential_locations(self, locations: Vec<CredentialLocation>) -> Self {
        self.with_state(|state| state.credential_locations = locations)
    }

    fn update(&self, change: impl FnOnce(&mut FakeState)) {
        change(
            &mut self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
    }

    pub fn with_installed(self, installed: bool) -> Self {
        self.with_state(|state| state.installed = installed)
    }

    pub fn with_snapshot(self, snapshot: Snapshot) -> Self {
        self.with_state(|state| state.snapshot = snapshot)
    }

    pub fn with_connect_result(self, result: Result<Vec<String>, BackendError>) -> Self {
        self.with_state(|state| state.connect = result)
    }

    pub fn with_disconnect_result(self, result: Result<Vec<String>, BackendError>) -> Self {
        self.with_state(|state| state.disconnect = result)
    }

    pub fn with_gpa_active(self, active: bool) -> Self {
        self.with_state(|state| state.gpa_active = active)
    }

    pub fn with_start_gpa_result(self, result: Result<(), BackendError>) -> Self {
        self.with_state(|state| state.start_gpa = result)
    }

    pub fn with_collect_log_result(self, result: Result<String, BackendError>) -> Self {
        self.with_state(|state| state.collect_log = result)
    }

    pub fn with_ssl_only_result(self, result: Result<bool, BackendError>) -> Self {
        self.with_state(|state| state.ssl_only_status = result)
    }

    pub fn with_set_ssl_only_result(self, result: Result<(), BackendError>) -> Self {
        self.with_state(|state| state.set_ssl_only = result)
    }

    pub fn with_gpclient_auth_result(self, result: Result<AuthResult, BackendError>) -> Self {
        self.with_state(|state| state.gpclient_auth = result)
    }

    pub fn with_gpclient_start_result(self, result: Result<GpclientStart, BackendError>) -> Self {
        self.with_state(|state| state.gpclient_start = Some(result))
    }

    pub fn with_gpclient_disconnect_result(self, result: Result<(), BackendError>) -> Self {
        self.with_state(|state| state.gpclient_disconnect = result)
    }

    pub fn with_sudo_authenticate_result(self, result: Result<(), BackendError>) -> Self {
        self.with_state(|state| state.sudo_authenticate = result)
    }

    pub fn with_sudo_connect_ready(self, ready: bool) -> Self {
        self.with_state(|state| state.sudo_connect_ready = ready)
    }

    pub fn with_log_path(self, path: Option<PathBuf>) -> Self {
        self.with_state(|state| state.log_path = path)
    }

    pub fn with_log_tail_result(self, result: Result<Vec<String>, BackendError>) -> Self {
        self.with_state(|state| state.log_tail = result)
    }

    fn record(&self, call: FakeCall) -> std::sync::MutexGuard<'_, FakeState> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.calls.push(call);
        state
    }
}

impl VpnBackend for FakeBackend {
    fn kind(&self) -> Backend {
        self.kind
    }

    fn is_installed(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .installed
    }

    fn snapshot(&self) -> Snapshot {
        self.record(FakeCall::Snapshot).snapshot.clone()
    }

    fn connect(
        &self,
        portal: &str,
        username: &str,
        _control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        let state = self.record(FakeCall::Connect {
            portal: portal.to_string(),
            username: username.to_string(),
        });
        state.connect.clone()
    }

    fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        self.record(FakeCall::Disconnect).disconnect.clone()
    }

    fn gpa_active(&self) -> bool {
        self.record(FakeCall::GpaActive).gpa_active
    }

    fn start_gpa(&self) -> Result<(), BackendError> {
        self.record(FakeCall::StartGpa).start_gpa.clone()
    }

    fn collect_log(&self) -> Result<String, BackendError> {
        self.record(FakeCall::CollectLog).collect_log.clone()
    }

    fn ssl_only_status(&self) -> Result<bool, BackendError> {
        self.record(FakeCall::SslOnlyStatus).ssl_only_status.clone()
    }

    fn set_ssl_only(&self, enabled: bool) -> Result<(), BackendError> {
        self.record(FakeCall::SetSslOnly(enabled))
            .set_ssl_only
            .clone()
    }

    fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        _control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        let state = self.record(FakeCall::GpclientAuth {
            host: target.host.clone(),
        });
        state.gpclient_auth.clone()
    }

    fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        let mut state = self.record(FakeCall::GpclientStart {
            host: target.host.clone(),
        });
        state.last_gpclient_stdin = cookie.as_bytes().to_vec();
        match state.gpclient_start.take() {
            Some(result) => result,
            None => Err(default_error(self.kind, "gpclient_start")),
        }
    }

    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        self.record(FakeCall::GpclientDisconnect)
            .gpclient_disconnect
            .clone()
    }

    fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        self.record(FakeCall::SudoAuthenticate {
            password_len: password.len(),
        })
        .sudo_authenticate
        .clone()
    }

    fn sudo_connect_ready(&self) -> bool {
        self.record(FakeCall::SudoConnectReady).sudo_connect_ready
    }

    fn sudo_connect_ready_for(&self, _options: &ConnectionOptions) -> bool {
        self.sudo_connect_ready()
    }

    fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        drop(self.record(FakeCall::DescribeGpauth {
            host: target.host.clone(),
        }));
        format!("fake-gpauth {}", target.host)
    }

    fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        drop(self.record(FakeCall::DescribeGpclient {
            host: target.host.clone(),
        }));
        format!("fake-sudo gpclient {}", target.host)
    }

    fn gpclient_log_path(&self) -> Option<PathBuf> {
        self.record(FakeCall::LogPath).log_path.clone()
    }

    fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        self.record(FakeCall::LogTail(max)).log_tail.clone()
    }

    fn session_info(&self) -> Option<SessionInfo> {
        self.record(FakeCall::SessionInfo).session_info.clone()
    }

    fn known_gateways(&self) -> Vec<GatewayInfo> {
        self.record(FakeCall::KnownGateways).known_gateways.clone()
    }

    fn credential_locations(&self) -> Vec<CredentialLocation> {
        self.record(FakeCall::CredentialLocations)
            .credential_locations
            .clone()
    }

    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        self.record(FakeCall::ClearCredentials)
            .clear_credentials
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_calls_and_returns_scripted_results() {
        let backend = FakeBackend::new(Backend::Official)
            .with_installed(true)
            .with_connect_result(Ok(vec!["connected".to_string()]))
            .with_snapshot(Snapshot {
                backend: Backend::Official,
                installed: true,
                status: "Connected".to_string(),
                details: Details::default(),
                gpa_active: true,
                error: None,
                tunnel_process: None,
            });
        assert_eq!(backend.kind(), Backend::Official);
        assert!(backend.is_installed());
        assert_eq!(backend.snapshot().status, "Connected");
        let control = Arc::new(AuthControl::new());
        assert_eq!(
            backend
                .connect("vpn.example.com", "alice", control)
                .unwrap(),
            vec!["connected".to_string()]
        );
        assert_eq!(
            backend.calls(),
            vec![
                FakeCall::Snapshot,
                FakeCall::Connect {
                    portal: "vpn.example.com".to_string(),
                    username: "alice".to_string(),
                },
            ]
        );
        assert!(matches!(
            backend.disconnect(),
            Err(BackendError::Unsupported { .. })
        ));
    }

    #[test]
    fn fake_gpclient_script_records_redacted_sudo_password() {
        let backend = FakeBackend::new(Backend::Gpclient)
            .with_sudo_authenticate_result(Ok(()))
            .with_sudo_connect_ready(true);
        backend.sudo_authenticate(b"secret").expect("scripted auth");
        assert!(backend.sudo_connect_ready());
        let calls = backend.calls();
        assert_eq!(calls[0], FakeCall::SudoAuthenticate { password_len: 6 });
        assert_eq!(calls[1], FakeCall::SudoConnectReady);
        assert!(!format!("{calls:?}").contains("secret"));
    }
}
