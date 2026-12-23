pub mod fake;
pub mod gpclient;
pub mod official;
#[cfg(test)]
pub(crate) mod test_support;

pub use fake::FakeBackend;
pub use gpclient::{current_username, GpclientBackend};
pub use official::OfficialBackend;

use crate::config::{ConnectTarget, ConnectionOptions};
use crate::connection::{AuthControl, ProcessIdentity};
use crate::failure::Failure;
use crate::platform::{
    EnvSnapshot, ManagedChild, Platform, ToolId, Unavailable, UnavailableReason,
};
use crate::session::{CredentialClearReport, CredentialLocation, GatewayInfo, SessionInfo};
use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

pub const AUTH_CANCELLED: &str = "authentication cancelled";

const READER_GRACE: Duration = Duration::from_millis(500);

// gpauth prints the login cookie here. Growing the buffer would free unwiped copies of it.
const CAPTURE_CAPACITY: usize = 64 * 1024;

type CaptureBuffer = Arc<Mutex<Zeroizing<Vec<u8>>>>;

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

#[derive(Debug, Clone, Default)]
pub struct Details {
    pub ip: String,
    pub gateway: String,
    pub gateway_ip: String,
    pub protocol: String,
    pub uptime: String,
    pub gateways: Vec<crate::config::KnownGateway>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub backend: Backend,
    pub installed: bool,
    pub status: String,
    pub details: Details,
    pub gpa_active: bool,
    pub error: Option<Failure>,
    // Lets a frontend ignore polls for a process it just asked to stop, not a new tunnel.
    pub tunnel_process: Option<ProcessIdentity>,
}

impl Snapshot {
    pub(crate) fn not_installed(preference: BackendPreference) -> Self {
        let detail = format!(
            "no usable backend for '{}'. Install the official client or globalprotect-openconnect",
            preference.as_str()
        );
        Self {
            backend: Backend::None,
            installed: false,
            status: "Not installed".to_string(),
            details: Details::default(),
            gpa_active: false,
            error: Some(Failure::no_backend(detail)),
            tunnel_process: None,
        }
    }
}

#[derive(Clone)]
pub struct AuthResult {
    pub cookie: String,
    pub logs: Vec<String>,
    // Probed in the worker so message handling never waits on sudo.
    pub sudo_ready: bool,
}

impl fmt::Debug for AuthResult {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthResult")
            .field("cookie", &"<redacted>")
            .field("logs", &self.logs)
            .field("sudo_ready", &self.sudo_ready)
            .finish()
    }
}

pub enum GpclientStart {
    Running(Box<dyn ManagedChild>),
    // The cookie was consumed from stdin, so the caller keeps its copy for a sudo retry.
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

#[derive(Debug)]
pub struct GpclientEarlyExit {
    pub status: ExitStatus,
    pub log: Vec<String>,
    // Decided from the probe exit status, not localized sudo output, so it works in any locale.
    pub needs_sudo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Unsupported {
        message: String,
    },
    Unavailable {
        message: String,
        failure: Option<Failure>,
    },
    CredentialsRequired {
        message: String,
    },
    Timeout {
        message: String,
        failure: Option<Failure>,
    },
    Failed {
        message: String,
        failure: Option<Failure>,
    },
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
            failure: None,
        }
    }

    pub fn no_backend(message: impl Into<String>) -> Self {
        let message = message.into();
        let failure = Failure::no_backend(&message);
        Self::Unavailable {
            message,
            failure: Some(failure),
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
            failure: None,
        }
    }

    pub fn sign_in_timed_out(message: impl Into<String>) -> Self {
        let message = message.into();
        let failure = Failure::sign_in_timed_out(&message);
        Self::Timeout {
            message,
            failure: Some(failure),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
            failure: None,
        }
    }

    pub fn classified(failure: Failure) -> Self {
        let message = failure.technical_text().to_string();
        Self::Failed {
            message,
            failure: Some(failure),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { message }
            | Self::Unavailable { message, .. }
            | Self::CredentialsRequired { message }
            | Self::Timeout { message, .. }
            | Self::Failed { message, .. } => message,
            Self::Cancelled => AUTH_CANCELLED,
        }
    }

    pub fn failure(&self) -> Failure {
        match self {
            Self::Unavailable {
                failure: Some(failure),
                ..
            }
            | Self::Timeout {
                failure: Some(failure),
                ..
            }
            | Self::Failed {
                failure: Some(failure),
                ..
            } => failure.clone(),
            Self::Timeout { message, .. } => Failure::client_not_responding(message),
            Self::Failed { message, .. } => Failure::from_output(message),
            Self::Unsupported { message }
            | Self::Unavailable { message, .. }
            | Self::CredentialsRequired { message } => Failure::unknown(message),
            Self::Cancelled => Failure::unknown(AUTH_CANCELLED),
        }
    }
}

pub(crate) fn tool_unavailable_error(action: &str, error: Unavailable) -> BackendError {
    let message = format!("failed to run {action}: {error}");
    if matches!(error.reason, UnavailableReason::NotFound { .. }) {
        BackendError::no_backend(message)
    } else {
        BackendError::unavailable(message)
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

pub trait VpnBackend: Send + Sync {
    fn kind(&self) -> Backend;

    fn is_installed(&self) -> bool;

    fn snapshot(&self) -> Snapshot;

    fn connect(
        &self,
        portal: &str,
        username: &str,
        control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError>;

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

    fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        let _ = (target, control);
        Err(unsupported_operation(self.kind(), "gpclient_auth"))
    }

    fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        let _ = (cookie, target);
        Err(unsupported_operation(self.kind(), "gpclient_start"))
    }

    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        Err(unsupported_operation(self.kind(), "gpclient_disconnect"))
    }

    fn disconnect_detached(&self) -> Result<(), BackendError> {
        Err(unsupported_operation(self.kind(), "disconnect_detached"))
    }

    fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        let _ = password;
        Err(unsupported_operation(self.kind(), "sudo_authenticate"))
    }

    fn sudo_connect_ready(&self) -> bool {
        false
    }

    fn sudo_connect_ready_for(&self, _options: &ConnectionOptions) -> bool {
        self.sudo_connect_ready()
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

    // `None` means unknown, not "never expires".
    fn session_info(&self) -> Option<SessionInfo> {
        None
    }

    // The portal config needs a cookie, so this is only a minimal recovery list.
    fn known_gateways(&self) -> Vec<GatewayInfo> {
        Vec::new()
    }

    fn credential_locations(&self) -> Vec<CredentialLocation> {
        Vec::new()
    }

    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        Err(unsupported_operation(self.kind(), "clear_credentials"))
    }

    // Paths may not exist yet; followers must tolerate that.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendLogFile {
    pub label: String,
    pub path: PathBuf,
}

fn select_backend(preference: BackendPreference, official: bool, gpclient: bool) -> Backend {
    match preference {
        BackendPreference::Auto if official => Backend::Official,
        BackendPreference::Auto if gpclient => Backend::Gpclient,
        BackendPreference::Official if official => Backend::Official,
        BackendPreference::Gpclient if gpclient => Backend::Gpclient,
        _ => Backend::None,
    }
}

pub fn detect_backend_with(platform: &Platform, preference: BackendPreference) -> Backend {
    let official = platform.tools.is_available(ToolId::Globalprotect);
    let gpclient = platform.tools.is_available(ToolId::Gpclient)
        && platform.tools.is_available(ToolId::Gpauth);
    select_backend(preference, official, gpclient)
}

pub(crate) struct BackendCatalog {
    platform: Arc<Platform>,
    official: OfficialBackend,
    gpclient: GpclientBackend,
}

impl BackendCatalog {
    pub(crate) fn new(platform: Arc<Platform>) -> Self {
        let official = OfficialBackend::new(Arc::clone(&platform));
        let gpclient = GpclientBackend::new(Arc::clone(&platform));
        Self {
            platform,
            official,
            gpclient,
        }
    }

    #[cfg(test)]
    fn platform(&self) -> &Arc<Platform> {
        &self.platform
    }

    pub(crate) fn official(&self) -> &OfficialBackend {
        &self.official
    }

    pub(crate) fn gpclient(&self) -> &GpclientBackend {
        &self.gpclient
    }

    pub(crate) fn detect(&self, preference: BackendPreference) -> Backend {
        detect_backend_with(&self.platform, preference)
    }

    pub(crate) fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

#[derive(Clone)]
pub struct BackendSet {
    official: Arc<dyn VpnBackend>,
    gpclient: Arc<dyn VpnBackend>,
}

impl BackendSet {
    pub fn new(official: Arc<dyn VpnBackend>, gpclient: Arc<dyn VpnBackend>) -> Self {
        Self { official, gpclient }
    }

    pub fn from_platform(platform: Arc<Platform>) -> Self {
        Self::new(
            Arc::new(OfficialBackend::new(Arc::clone(&platform))),
            Arc::new(GpclientBackend::new(platform)),
        )
    }

    pub fn system() -> Self {
        Self::from_platform(default_platform())
    }

    pub fn official(&self) -> &Arc<dyn VpnBackend> {
        &self.official
    }

    pub fn gpclient(&self) -> &Arc<dyn VpnBackend> {
        &self.gpclient
    }

    pub fn detect(&self, preference: BackendPreference) -> Backend {
        select_backend(
            preference,
            self.official.is_installed(),
            self.gpclient.is_installed(),
        )
    }

    pub fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

pub fn sudo_needs_password(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("password is required")
}

static DEFAULT_PLATFORM: Mutex<Option<(EnvSnapshot, Arc<Platform>)>> = Mutex::new(None);

pub fn default_platform() -> Arc<Platform> {
    let env = EnvSnapshot::from_process();
    let mut guard = DEFAULT_PLATFORM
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

pub fn refresh_default_platform() -> Arc<Platform> {
    let env = EnvSnapshot::from_process();
    let platform = Arc::new(Platform::detect_linux_with_env(env.clone()));
    let mut guard = DEFAULT_PLATFORM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some((env, Arc::clone(&platform)));
    Arc::clone(&platform)
}

pub(crate) fn default_catalog() -> BackendCatalog {
    BackendCatalog::new(default_platform())
}

pub fn parse_status(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.contains("disconnected") || lower.contains("not connected") {
        "Disconnected".to_string()
    } else if lower.contains("disconnecting") {
        // VpnState::from_snapshot does not recognize Disconnecting yet.
        "Unknown".to_string()
    } else if lower.contains("connected") {
        "Connected".to_string()
    } else if lower.contains("connecting") {
        "Connecting".to_string()
    } else {
        "Unknown".to_string()
    }
}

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

pub(crate) struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum ControlledError {
    Cancelled,
    TimedOut,
    Wait(std::io::Error),
}

fn capture_reader(reader: Option<Box<dyn Read + Send>>) -> (CaptureBuffer, Receiver<()>) {
    let buffer = Arc::new(Mutex::new(Zeroizing::new(Vec::with_capacity(
        CAPTURE_CAPACITY,
    ))));
    let (done_tx, done_rx) = mpsc::channel();
    match reader {
        Some(mut reader) => {
            let sink = Arc::clone(&buffer);
            thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(count) => {
                            if let Ok(mut guard) = sink.lock() {
                                guard.extend_from_slice(&chunk[..count]);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                chunk.zeroize();
                let _ = done_tx.send(());
            });
        }
        None => {
            let _ = done_tx.send(());
        }
    }
    (buffer, done_rx)
}

fn collect_capture(buffer: &CaptureBuffer, done: &Receiver<()>, deadline: Instant) -> Vec<u8> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let _ = done.recv_timeout(remaining);
    let mut captured = buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    std::mem::take(&mut **captured)
}

// Pipe readers are detached so an inherited pipe holder cannot stall cancellation reporting.
pub(crate) fn run_controlled_child(
    mut child: Box<dyn ManagedChild>,
    control: &AuthControl,
    limit: Duration,
) -> Result<CapturedOutput, ControlledError> {
    let (stdout_buffer, stdout_done) = capture_reader(child.take_stdout());
    let (stderr_buffer, stderr_done) = capture_reader(child.take_stderr());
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
            // A helper or browser may still hold inherited pipes open.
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

    let reader_deadline = Instant::now() + READER_GRACE;
    let stdout = collect_capture(&stdout_buffer, &stdout_done, reader_deadline);
    let stderr = collect_capture(&stderr_buffer, &stderr_done, reader_deadline);
    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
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
mod tests;
