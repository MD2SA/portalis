pub mod fake;
pub mod gpclient;
pub mod official;
#[cfg(test)]
pub(crate) mod test_support;

mod error;
mod output;
mod selection;

pub use fake::FakeBackend;
pub use gpclient::{current_username, GpclientBackend};
pub use official::OfficialBackend;

pub(crate) use error::tool_unavailable_error;
use error::unsupported_operation;
pub use error::BackendError;
pub use output::{clean_output, parse_details, parse_ssl_only, parse_status};
pub(crate) use output::{combine_bytes, error_message, lines, plain_command};
pub(crate) use selection::default_catalog;
#[cfg(test)]
pub(crate) use selection::BackendCatalog;
pub use selection::{
    default_platform, detect_backend_with, refresh_default_platform, Backend, BackendPreference,
    BackendSet,
};

use crate::config::{ConnectTarget, ConnectionOptions};
use crate::connection::{AuthControl, ProcessIdentity};
use crate::failure::Failure;
use crate::platform::ManagedChild;
#[cfg(test)]
use crate::platform::{Platform, ToolId};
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

pub fn sudo_needs_password(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("password is required")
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
