//! Backend port, DTOs and shared parsers for the environment backends.
//!
//! The client facade in [`crate::client`] keeps the historical public API and
//! delegates to [`OfficialBackend`] / [`GpclientBackend`]. Both adapters run on
//! top of [`crate::platform`] ports so all OS/tool details stay behind the
//! platform layer.

pub mod fake;
pub mod gpclient;
pub mod official;
#[cfg(test)]
pub(crate) mod test_support;

pub use fake::FakeBackend;
pub use gpclient::GpclientBackend;
pub use official::OfficialBackend;

use crate::config::ConnectTarget;
use crate::connection::{AuthControl, ProcessIdentity};
use crate::platform::{EnvSnapshot, ManagedChild, Platform, ToolId};
use crate::session::{CredentialClearReport, CredentialLocation, GatewayInfo, SessionInfo};
use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Error used by workers to tell the UI that a cancellation stopped the
/// authentication process, rather than the operation failing on its own.
pub const AUTH_CANCELLED: &str = "authentication cancelled";

/// Backend selected for a connection attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Official,
    Gpclient,
    None,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::Official => "official globalprotect CLI",
            Backend::Gpclient => "gpclient (openconnect)",
            Backend::None => "none",
        }
    }
}

/// User preference for backend selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendPreference {
    Auto,
    Official,
    Gpclient,
}

impl BackendPreference {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "official" => Self::Official,
            "gpclient" => Self::Gpclient,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Official => "official",
            Self::Gpclient => "gpclient",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Official => "official only",
            Self::Gpclient => "gpclient only",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Official,
            Self::Official => Self::Gpclient,
            Self::Gpclient => Self::Auto,
        }
    }
}

/// Connection details displayed by the UI.
#[derive(Debug, Clone, Default)]
pub struct Details {
    pub ip: String,
    pub gateway: String,
    pub gateway_ip: String,
    pub protocol: String,
    pub uptime: String,
    /// Gateways the backend reported for the current portal (gpclient only).
    pub gateways: Vec<crate::config::KnownGateway>,
}

/// Polled backend state.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub backend: Backend,
    pub installed: bool,
    pub status: String,
    pub details: Details,
    pub gpa_active: bool,
    pub error: Option<String>,
    /// Verified gpclient tunnel process identity, when the backend found one.
    /// This lets a frontend ignore polls that still describe a process it just
    /// asked to stop, without ignoring a genuinely new external tunnel.
    pub tunnel_process: Option<ProcessIdentity>,
}

impl Snapshot {
    pub(crate) fn not_installed(preference: BackendPreference) -> Self {
        Self {
            backend: Backend::None,
            installed: false,
            status: "Not installed".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: Some(format!(
                "no usable backend for '{}'; install the official client or globalprotect-openconnect",
                preference.as_str()
            )),
            tunnel_process: None,
        }
    }

    /// Snapshot used when no backend is installed.
    pub fn not_installed_for(preference: BackendPreference) -> Self {
        Self::not_installed(preference)
    }
}

/// Gpclient browser authentication result.
#[derive(Debug, Clone)]
pub struct AuthResult {
    pub cookie: String,
    pub logs: Vec<String>,
    /// Whether `sudo -n gpclient connect` can run without a password prompt.
    /// Probed in the worker so message handling never waits on sudo.
    pub sudo_ready: bool,
}

/// Result of launching the background tunnel.
pub enum GpclientStart {
    /// The child survived the startup grace period and is considered running.
    /// It stays a platform [`ManagedChild`] end-to-end.
    Running(Box<dyn ManagedChild>),
    /// The child exited immediately. The cookie has already been consumed from
    /// stdin, so the caller still owns the original cookie and can retry it
    /// after refreshing sudo credentials.
    EarlyExit(GpclientEarlyExit),
}

impl fmt::Debug for GpclientStart {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Running(child) => formatter
                .debug_struct("Running")
                .field("pid", &child.pid())
                .field("grouped", &child.is_grouped())
                .finish(),
            Self::EarlyExit(exit) => formatter.debug_tuple("EarlyExit").field(exit).finish(),
        }
    }
}

/// Details of an immediate tunnel startup exit.
#[derive(Debug)]
pub struct GpclientEarlyExit {
    pub status: ExitStatus,
    pub log: Vec<String>,
    /// True when a fresh `sudo -n` probe also fails. That is decided from the
    /// probe's exit status rather than from localized sudo output, so a
    /// password-required race is recognized in any locale.
    pub needs_sudo: bool,
}

/// Typed backend operation error. The public client facade stringifies these
/// for compatibility with the current engine/UI while future wiring can match
/// variants directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Unsupported { message: String },
    Unavailable { message: String },
    CredentialsRequired { message: String },
    Timeout { message: String },
    Failed { message: String },
    Cancelled,
}

impl BackendError {
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported {
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable {
            message: message.into(),
        }
    }

    pub fn credentials_required(message: impl Into<String>) -> Self {
        Self::CredentialsRequired {
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::Timeout {
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { message }
            | Self::Unavailable { message }
            | Self::CredentialsRequired { message }
            | Self::Timeout { message }
            | Self::Failed { message } => message,
            Self::Cancelled => AUTH_CANCELLED,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for BackendError {}

fn unsupported_operation(kind: Backend, operation: &str) -> BackendError {
    BackendError::unsupported(format!(
        "{} backend does not support {operation}",
        kind.label()
    ))
}

/// Port implemented by connection backends.
///
/// Official and gpclient implementations only fill in the operations they own;
/// the default methods return a typed [`BackendError::Unsupported`].
pub trait VpnBackend: Send + Sync {
    fn kind(&self) -> Backend;

    /// Whether the backend's required tools are available.
    fn is_installed(&self) -> bool;

    /// Poll the current backend state.
    fn snapshot(&self) -> Snapshot;

    /// Official-style portal connect flow with browser authentication.
    fn connect(
        &self,
        portal: &str,
        username: &str,
        control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError>;

    /// Disconnect flow (official disconnect or gpclient disconnect).
    fn disconnect(&self) -> Result<Vec<String>, BackendError>;

    fn gpa_active(&self) -> bool {
        false
    }

    fn start_gpa(&self) -> Result<(), BackendError> {
        Err(unsupported_operation(self.kind(), "start_gpa"))
    }

    fn collect_log(&self) -> Result<String, BackendError> {
        Err(unsupported_operation(self.kind(), "collect_log"))
    }

    fn ssl_only_status(&self) -> Result<bool, BackendError> {
        Err(unsupported_operation(self.kind(), "ssl_only_status"))
    }

    fn set_ssl_only(&self, _enabled: bool) -> Result<(), BackendError> {
        Err(unsupported_operation(self.kind(), "set_ssl_only"))
    }

    fn toggle_ssl_only(&self, current: bool) -> Result<bool, BackendError> {
        self.set_ssl_only(!current)?;
        self.ssl_only_status()
    }

    /// Run `gpauth` for the gpclient backend and return the cookie.
    fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        let _ = (target, control);
        Err(unsupported_operation(self.kind(), "gpclient_auth"))
    }

    /// Spawn the gpclient tunnel process.
    fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        let _ = (cookie, target);
        Err(unsupported_operation(self.kind(), "gpclient_start"))
    }

    /// Initiate `sudo -n gpclient disconnect`.
    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        Err(unsupported_operation(self.kind(), "gpclient_disconnect"))
    }

    /// Validate/cached sudo credentials through the privilege broker.
    fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        let _ = password;
        Err(unsupported_operation(self.kind(), "sudo_authenticate"))
    }

    /// Probe whether elevated gpclient connect can run without a prompt.
    fn sudo_connect_ready(&self) -> bool {
        false
    }

    fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        plain_command("gpauth", &gpclient::gpauth_args(target))
    }

    fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        plain_command("gpclient", &gpclient::gpclient_connect_args(target))
    }

    fn gpclient_log_path(&self) -> Option<PathBuf> {
        None
    }

    fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        let _ = max;
        Err(unsupported_operation(self.kind(), "gpclient_log_tail"))
    }

    /// Authentication lifetime of the running tunnel, when the backend
    /// reports one. `None` means unknown, not "never expires".
    fn session_info(&self) -> Option<SessionInfo> {
        None
    }

    /// Gateways this backend has seen for the current portal (minimal list
    /// for recovery; the portal config itself needs an authenticated cookie).
    fn known_gateways(&self) -> Vec<GatewayInfo> {
        Vec::new()
    }

    /// On-disk sign-in caches this backend owns for the current user.
    fn credential_locations(&self) -> Vec<CredentialLocation> {
        Vec::new()
    }

    /// Remove the sign-in caches listed by [`Self::credential_locations`].
    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        Err(unsupported_operation(self.kind(), "clear_credentials"))
    }

    /// Plain-text log files this backend writes that a log viewer can follow.
    /// Paths may not exist yet; followers must tolerate that.
    fn log_files(&self) -> Vec<BackendLogFile> {
        self.gpclient_log_path()
            .map(|path| BackendLogFile {
                label: "gpclient".to_string(),
                path,
            })
            .into_iter()
            .collect()
    }
}

/// One followable backend log file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendLogFile {
    /// Short source label shown in the log viewer (`gpclient`, `PanGPA`).
    pub label: String,
    pub path: PathBuf,
}

/// Detect which backend is available using injected platform tools.
///
/// `Auto` prefers the official CLI, then gpclient when both `gpauth` and
/// `gpclient` resolve. Explicit preferences only select their own backend.
pub fn detect_backend_with(platform: &Platform, preference: BackendPreference) -> Backend {
    let official = platform.tools.is_available(ToolId::Globalprotect);
    let gpclient = platform.tools.is_available(ToolId::Gpclient)
        && platform.tools.is_available(ToolId::Gpauth);

    match preference {
        BackendPreference::Auto if official => Backend::Official,
        BackendPreference::Auto if gpclient => Backend::Gpclient,
        BackendPreference::Official if official => Backend::Official,
        BackendPreference::Gpclient if gpclient => Backend::Gpclient,
        _ => Backend::None,
    }
}

/// Bundles the platform facade and both backend adapters.
pub struct BackendCatalog {
    platform: Arc<Platform>,
    official: OfficialBackend,
    gpclient: GpclientBackend,
}

impl BackendCatalog {
    pub fn new(platform: Arc<Platform>) -> Self {
        let official = OfficialBackend::new(Arc::clone(&platform));
        let gpclient = GpclientBackend::new(Arc::clone(&platform));
        Self {
            platform,
            official,
            gpclient,
        }
    }

    pub fn platform(&self) -> &Arc<Platform> {
        &self.platform
    }

    pub fn official(&self) -> &OfficialBackend {
        &self.official
    }

    pub fn gpclient(&self) -> &GpclientBackend {
        &self.gpclient
    }

    pub fn detect(&self, preference: BackendPreference) -> Backend {
        detect_backend_with(&self.platform, preference)
    }

    pub fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

/// The two environment backends an engine drives, behind the [`VpnBackend`]
/// port so a frontend or test can inject any implementation (for example
/// [`FakeBackend`]) without touching the host.
///
/// Detection asks each backend whether it [`VpnBackend::is_installed`]; no
/// distro or package-manager knowledge is involved.
#[derive(Clone)]
pub struct BackendSet {
    official: Arc<dyn VpnBackend>,
    gpclient: Arc<dyn VpnBackend>,
}

impl BackendSet {
    /// Pairs an official-CLI backend with a gpclient backend.
    pub fn new(official: Arc<dyn VpnBackend>, gpclient: Arc<dyn VpnBackend>) -> Self {
        Self { official, gpclient }
    }

    /// Real adapters running on top of `platform`.
    pub fn from_platform(platform: Arc<Platform>) -> Self {
        Self::new(
            Arc::new(OfficialBackend::new(Arc::clone(&platform))),
            Arc::new(GpclientBackend::new(platform)),
        )
    }

    /// Real adapters on the process-wide detected platform.
    pub fn system() -> Self {
        Self::from_platform(default_platform())
    }

    pub fn official(&self) -> &Arc<dyn VpnBackend> {
        &self.official
    }

    pub fn gpclient(&self) -> &Arc<dyn VpnBackend> {
        &self.gpclient
    }

    /// Select a backend: `Auto` prefers official, then gpclient; explicit
    /// preferences only select their own backend.
    pub fn detect(&self, preference: BackendPreference) -> Backend {
        let official = self.official.is_installed();
        let gpclient = self.gpclient.is_installed();
        match preference {
            BackendPreference::Auto if official => Backend::Official,
            BackendPreference::Auto if gpclient => Backend::Gpclient,
            BackendPreference::Official if official => Backend::Official,
            BackendPreference::Gpclient if gpclient => Backend::Gpclient,
            _ => Backend::None,
        }
    }

    /// Poll the backend selected for `preference`.
    pub fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

/// True when a privilege helper refused because credentials are required.
pub fn sudo_needs_password(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("password is required")
}

/// Lazily detected process-wide platform shared by the compatibility facade.
///
/// The cached platform is keyed by the process environment snapshot so tests
/// or embedders that change `PATH`, XDG variables or overrides between calls
/// get a fresh runtime detection without paying for repeated systemd probes
/// when the environment is stable.
pub fn default_platform() -> Arc<Platform> {
    static PLATFORM: Mutex<Option<(EnvSnapshot, Arc<Platform>)>> = Mutex::new(None);
    let env = EnvSnapshot::from_process();
    let mut guard = PLATFORM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_env, platform)) = guard.as_ref() {
        if cached_env == &env {
            return Arc::clone(platform);
        }
    }
    let platform = Arc::new(Platform::detect_linux_with_env(env.clone()));
    *guard = Some((env, Arc::clone(&platform)));
    Arc::clone(&platform)
}

/// Backend catalog backed by [`default_platform`]. Cheap to construct (both
/// adapters only hold an `Arc<Platform>`).
pub fn default_catalog() -> BackendCatalog {
    BackendCatalog::new(default_platform())
}

/// Parse `globalprotect show --status` output.
pub fn parse_status(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.contains("disconnected") {
        "Disconnected".to_string()
    } else if lower.contains("connected") {
        "Connected".to_string()
    } else if lower.contains("connecting") {
        "Connecting".to_string()
    } else {
        "Unknown".to_string()
    }
}

/// Parse `globalprotect show --details` output.
pub fn parse_details(text: &str) -> Details {
    let mut details = Details::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().to_string();
        match key {
            "Assigned IP Address" => details.ip = value,
            "Gateway Name" => details.gateway = value,
            "Gateway IP Address" => details.gateway_ip = value,
            "Protocol" => details.protocol = value,
            "Uptime(sec)" => details.uptime = format_uptime(&value),
            _ => {}
        }
    }
    details
}

fn format_uptime(value: &str) -> String {
    let Ok(seconds) = value.parse::<u64>() else {
        return value.to_string();
    };
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

/// Parse `globalprotect show --ssl-only` output.
pub fn parse_ssl_only(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    if !(lower.contains("ssl only") || lower.contains("ssl-only")) {
        return None;
    }
    if lower.contains("yes") || lower.contains("enabled") {
        Some(true)
    } else if lower.contains("no") || lower.contains("disabled") {
        Some(false)
    } else {
        None
    }
}

/// Remove ANSI escape sequences, carriage returns and backspaces.
pub fn clean_output(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for character in chars.by_ref() {
                        if ('@'..='~').contains(&character) {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            '\x08' => {
                output.pop();
            }
            _ => output.push(character),
        }
    }
    output
}

pub(crate) fn combine_bytes(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stdout).to_string();
    text.push_str(&String::from_utf8_lossy(stderr));
    clean_output(&text)
}

pub(crate) fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn error_message(text: &str, action: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        format!("{action} failed")
    } else {
        text.to_string()
    }
}

pub(crate) fn plain_command(program: &str, args: &[String]) -> String {
    let mut text = program.to_string();
    for arg in args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

/// Captured output of a controlled child.
pub(crate) struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Failure while waiting on a controlled child.
#[derive(Debug)]
pub(crate) enum ControlledError {
    Cancelled,
    TimedOut,
    Wait(std::io::Error),
}

fn drain(mut reader: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        buffer
    })
}

/// Waits for a platform-managed child while observing an [`AuthControl`].
///
/// Cancellation and the deadline both terminate and reap the child before this
/// function returns. Pipe readers are detached on cancellation/deadline so an
/// inherited pipe holder cannot stall reporting.
pub(crate) fn run_controlled_child(
    mut child: Box<dyn ManagedChild>,
    control: &AuthControl,
    limit: Duration,
) -> Result<CapturedOutput, ControlledError> {
    let stdout = child.take_stdout().map(drain);
    let stderr = child.take_stderr().map(drain);
    let deadline = Instant::now() + limit;
    let mut cancelled = false;
    let mut timed_out = false;
    let mut status = None;

    loop {
        if !cancelled && control.is_cancelled() {
            cancelled = true;
            status = terminate_status(&mut *child)?;
        }
        if !timed_out && status.is_none() && Instant::now() >= deadline {
            timed_out = true;
            status = terminate_status(&mut *child)?;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(found)) => status = Some(found),
                Ok(None) => {}
                Err(error) => return Err(ControlledError::Wait(error)),
            }
        }
        if status.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    let status = status.expect("wait loop only exits with a status");
    let cancelled = cancelled || control.is_cancelled();
    if cancelled || timed_out {
        if status.success() {
            // The process exited normally around cancellation/deadline, but a
            // helper or browser may still hold inherited pipes open.
            return Ok(CapturedOutput {
                status,
                stdout: Vec::new(),
                stderr: Vec::new(),
            });
        }
        return Err(if timed_out {
            ControlledError::TimedOut
        } else {
            ControlledError::Cancelled
        });
    }

    let stdout = stdout.map(|handle| handle.join().unwrap_or_default());
    let stderr = stderr.map(|handle| handle.join().unwrap_or_default());
    Ok(CapturedOutput {
        status,
        stdout: stdout.unwrap_or_default(),
        stderr: stderr.unwrap_or_default(),
    })
}

fn terminate_status(child: &mut dyn ManagedChild) -> Result<Option<ExitStatus>, ControlledError> {
    match child.terminate() {
        Ok(Some(status)) => Ok(Some(status)),
        Ok(None) => match child.try_wait() {
            Ok(status) => Ok(status),
            Err(error) => Err(ControlledError::Wait(error)),
        },
        Err(error) => Err(ControlledError::Wait(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::{
        locator_for, platform_with, FakeNetworkProbe, FakePrivilegeBroker, FakeProcessInspector,
        FakeServiceManager,
    };
    use crate::config::{ClientOs, ConnectMode};
    use crate::platform::linux::test_support::{
        fake_output, write_fake_executable, FakeRunner, TempDir,
    };
    use crate::platform::{
        CommandRunner, EnvSnapshot, LinuxCommandRunner, PrivilegeKind, SpawnSpec, SpawnStdio,
    };

    fn backend_platform(dir: &TempDir, runner: Arc<dyn CommandRunner>) -> Arc<Platform> {
        platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            runner,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None)),
            Arc::new(FakeServiceManager::new()),
        )
    }

    #[test]
    fn detect_backend_prefers_official_then_gpclient() {
        let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));

        let both = TempDir::new("backend-detect-both");
        write_fake_executable(both.path(), "globalprotect");
        write_fake_executable(both.path(), "gpclient");
        write_fake_executable(both.path(), "gpauth");
        let platform = backend_platform(&both, runner.clone());
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Auto),
            Backend::Official
        );
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Official),
            Backend::Official
        );
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Gpclient),
            Backend::Gpclient
        );

        let gp_only = TempDir::new("backend-detect-gpclient");
        write_fake_executable(gp_only.path(), "gpclient");
        write_fake_executable(gp_only.path(), "gpauth");
        let platform = backend_platform(&gp_only, runner.clone());
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Auto),
            Backend::Gpclient
        );
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Official),
            Backend::None
        );

        let official_only = TempDir::new("backend-detect-official");
        write_fake_executable(official_only.path(), "globalprotect");
        let platform = backend_platform(&official_only, runner.clone());
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Gpclient),
            Backend::None
        );

        let missing_auth = TempDir::new("backend-detect-no-gpauth");
        write_fake_executable(missing_auth.path(), "gpclient");
        let platform = backend_platform(&missing_auth, runner);
        assert_eq!(
            detect_backend_with(&platform, BackendPreference::Gpclient),
            Backend::None
        );
    }

    #[test]
    fn catalog_snapshots_selected_backend_or_reports_not_installed() {
        let empty = TempDir::new("backend-catalog-empty");
        let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
        let catalog = BackendCatalog::new(backend_platform(&empty, runner.clone()));
        assert_eq!(catalog.detect(BackendPreference::Auto), Backend::None);
        let snapshot = catalog.snapshot(BackendPreference::Auto);
        assert_eq!(snapshot.backend, Backend::None);
        assert!(!snapshot.installed);
        assert_eq!(snapshot.status, "Not installed");
        assert!(snapshot
            .error
            .as_deref()
            .is_some_and(|error| error.contains("no usable backend for 'auto'")));

        let dir = TempDir::new("backend-catalog-official");
        write_fake_executable(dir.path(), "globalprotect");
        let runner = FakeRunner::new(|spec| {
            let args: Vec<String> = spec
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            match args
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice()
            {
                ["show", "--status"] => Ok(fake_output(0, "GlobalProtect status: Connected", "")),
                ["show", "--details"] => Ok(fake_output(0, "", "")),
                _ => Ok(fake_output(1, "", "")),
            }
        });
        let command_runner: Arc<dyn CommandRunner> = runner.clone();
        let catalog = BackendCatalog::new(backend_platform(&dir, command_runner));
        assert_eq!(catalog.detect(BackendPreference::Auto), Backend::Official);
        let snapshot = catalog.snapshot(BackendPreference::Auto);
        assert_eq!(snapshot.backend, Backend::Official);
        assert!(snapshot.installed);
        assert_eq!(snapshot.status, "Connected");
        assert!(runner.calls().len() >= 2);
        assert_eq!(catalog.official().kind(), Backend::Official);
        assert_eq!(catalog.gpclient().kind(), Backend::Gpclient);
        assert!(catalog.platform().tools.is_available(ToolId::Globalprotect));
    }

    fn spawn_script(script: &str) -> Box<dyn ManagedChild> {
        let runner = LinuxCommandRunner::new();
        runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args(["-c", script])
                    .stdout(SpawnStdio::Piped)
                    .stderr(SpawnStdio::Piped),
            )
            .expect("spawn shell")
    }

    fn gone(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn controlled_child_cancels_reaps_and_does_not_join_pipe_holders() {
        let control = Arc::new(AuthControl::new());
        let child = spawn_script("(sleep 5) & exec sleep 30");
        let pid = child.pid();
        assert!(!control.register_child(pid));
        let canceller = {
            let control = Arc::clone(&control);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                control.cancel();
            })
        };
        let started = Instant::now();
        let result = run_controlled_child(child, &control, Duration::from_secs(30));
        canceller.join().expect("cancel thread");
        control.complete();
        assert!(matches!(result, Err(ControlledError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(gone(pid));
        assert_eq!(control.pid(), 0);
    }

    #[test]
    fn controlled_child_deadline_reaps_child() {
        let control = Arc::new(AuthControl::new());
        let child = spawn_script("exec sleep 30");
        let pid = child.pid();
        assert!(!control.register_child(pid));
        let result = run_controlled_child(child, &control, Duration::from_millis(100));
        control.complete();
        assert!(matches!(result, Err(ControlledError::TimedOut)));
        assert!(gone(pid));
        assert_eq!(control.pid(), 0);
    }

    #[test]
    fn controlled_child_successful_exit_ignores_cancel_and_pipe_holders() {
        let control = Arc::new(AuthControl::new());
        let child = spawn_script("(sleep 5) & exit 0");
        let pid = child.pid();
        assert!(!control.register_child(pid));
        thread::sleep(Duration::from_millis(100));
        control.cancel();
        let started = Instant::now();
        let result = run_controlled_child(child, &control, Duration::from_secs(30));
        control.complete();
        assert!(result.is_ok());
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(gone(pid));
    }

    #[test]
    fn controlled_child_joins_readers_on_normal_exit() {
        let control = Arc::new(AuthControl::new());
        let child = spawn_script("printf out; printf err >&2");
        assert!(!control.register_child(child.pid()));
        let output =
            run_controlled_child(child, &control, Duration::from_secs(5)).expect("normal exit");
        control.complete();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
    }

    #[test]
    fn backend_error_display_and_cancelled_constant() {
        assert_eq!(BackendError::Cancelled.to_string(), AUTH_CANCELLED);
        assert_eq!(
            BackendError::credentials_required("sudo: a password is required").message(),
            "sudo: a password is required"
        );
        let target = ConnectTarget {
            mode: ConnectMode::Portal,
            host: "vpn.example.com".to_string(),
            username: String::new(),
            client_os: ClientOs::Linux,
            options: Default::default(),
        };
        assert!(gpclient::gpclient_connect_args(&target).contains(&"connect".to_string()));
    }
}
