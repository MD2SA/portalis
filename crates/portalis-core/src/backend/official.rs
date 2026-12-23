use crate::backend::{
    combine_bytes, error_message, lines, parse_details, parse_ssl_only, parse_status,
    tool_unavailable_error, Backend, BackendError, BackendLogFile, Details, Snapshot, VpnBackend,
};
use crate::connection::AuthControl;
use crate::failure::Failure;
use crate::platform::{
    CommandError, CommandSpec, Platform, Service, ServiceError, ServiceState, SpawnSpec,
    SpawnStdio, StdioConfig, ToolId,
};
use crate::session::CredentialClearReport;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const RUN_TIMEOUT_SECS: u64 = 60;
const STATUS_TIMEOUT_SECS: u64 = 10;
const CONNECT_TIMEOUT_SECS: u64 = 300;
const DISCONNECT_TIMEOUT_SECS: u64 = 60;

fn is_session_conflict(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("already established from this linux system")
}

pub struct OfficialBackend {
    platform: Arc<Platform>,
}

impl OfficialBackend {
    pub fn new(platform: Arc<Platform>) -> Self {
        Self { platform }
    }

    pub fn platform(&self) -> &Platform {
        &self.platform
    }

    pub fn is_installed(&self) -> bool {
        self.platform.tools.is_available(ToolId::Globalprotect)
    }

    fn resolve_binary(&self) -> Result<PathBuf, BackendError> {
        self.platform
            .tools
            .resolve(ToolId::Globalprotect)
            .map(|tool| tool.path)
            .map_err(|error| tool_unavailable_error("globalprotect", error))
    }

    fn command_spec(&self, args: &[&str], timeout_secs: u64) -> Result<CommandSpec, BackendError> {
        let binary = self.resolve_binary()?;
        Ok(CommandSpec::new(binary)
            .args(args.iter().map(|arg| arg.to_string()))
            .timeout(Duration::from_secs(timeout_secs))
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C"))
    }

    fn cli_failure(&self, text: &str, label: &str) -> BackendError {
        let message = error_message(text, label);
        if is_session_conflict(&message) {
            self.session_conflict_error(&message)
        } else {
            BackendError::failed(message)
        }
    }

    fn session_conflict_error(&self, raw: &str) -> BackendError {
        let mut detail = String::from(
            "GlobalProtect is already running for another user or a stale session on this Linux system.",
        );
        detail.push(' ');
        detail.push_str(&self.pan_gpa_diagnostic());
        detail.push_str(" Sign out other users or reboot, then retry.");
        if self.gpclient_installed() {
            detail.push_str(" You can also switch Backend to gpclient in Settings › Servers.");
        }
        detail.push_str(&format!(" The official CLI said: {raw}"));
        BackendError::classified(Failure::session_conflict(detail, self.gpclient_installed()))
    }

    fn pan_gpa_diagnostic(&self) -> String {
        let processes = match self.platform.processes.list_named("PanGPA") {
            Ok(processes) => processes,
            Err(error) => {
                return format!("Could not inspect PanGPA processes: {error}.");
            }
        };
        let current_uid = self.platform.processes.current_uid();
        let mut owners: Vec<_> = processes
            .into_iter()
            .filter(|process| process.state.is_alive())
            .collect();
        owners.sort_by_key(|process| (process.uid, process.pid));
        if owners.is_empty() {
            return "No PanGPA process is visible.".to_string();
        }
        let list = owners
            .into_iter()
            .map(|process| {
                let label = if process.uid == 0 {
                    "uid 0 (root)".to_string()
                } else if process.uid == current_uid {
                    format!("uid {} (you)", process.uid)
                } else {
                    format!("uid {}", process.uid)
                };
                format!("{label} pid {}", process.pid)
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("Visible PanGPA processes: {list}.")
    }

    fn gpclient_installed(&self) -> bool {
        self.platform.tools.is_available(ToolId::Gpclient)
            && self.platform.tools.is_available(ToolId::Gpauth)
    }

    fn run_command(
        &self,
        args: &[&str],
        timeout_secs: u64,
        failure_label: Option<&str>,
    ) -> Result<String, BackendError> {
        let action = format!("globalprotect {}", args.join(" "));
        let label = failure_label.unwrap_or(&action);
        let spec = self.command_spec(args, timeout_secs)?;
        let output = self
            .platform
            .commands
            .run(&spec)
            .map_err(|error| map_command_error(error, &action, timeout_secs))?;
        let text = combine_bytes(&output.stdout, &output.stderr);
        if output.status.success() {
            Ok(text)
        } else {
            Err(self.cli_failure(&text, label))
        }
    }

    // GlobalProtect can reject every command when PanGPA belongs to another user. Check
    // before spawning connect, because connect can otherwise hang until the auth timeout.
    fn check_session_conflict(&self) -> Result<(), BackendError> {
        let spec = self.command_spec(&["show", "--status"], STATUS_TIMEOUT_SECS)?;
        let Ok(output) = self.platform.commands.run(&spec) else {
            return Ok(());
        };
        let text = combine_bytes(&output.stdout, &output.stderr);
        let message = error_message(&text, "globalprotect show --status");
        if is_session_conflict(&message) {
            return Err(self.session_conflict_error(&message));
        }
        Ok(())
    }

    pub fn describe_command(&self, args: &[&str]) -> String {
        format!("globalprotect {}", args.join(" "))
    }

    pub fn describe_connect(&self, portal: &str, username: &str) -> String {
        let mut text = format!("globalprotect connect --portal {}", portal.trim());
        if !username.trim().is_empty() {
            text.push_str(" --username ");
            text.push_str(username.trim());
        }
        text
    }

    pub fn snapshot(&self) -> Snapshot {
        if !self.is_installed() {
            let error = self
                .resolve_binary()
                .err()
                .map(|error| error.to_string())
                .unwrap_or_else(|| "globalprotect unavailable".to_string());
            return Snapshot {
                backend: Backend::Official,
                installed: false,
                status: "Not installed".to_string(),
                details: Details::default(),
                gpa_active: self.gpa_active(),
                error: Some(Failure::no_backend(error)),
                tunnel_process: None,
            };
        }

        let status_text = match self.run_command(&["show", "--status"], STATUS_TIMEOUT_SECS, None) {
            Ok(text) => text,
            Err(error) => {
                return Snapshot {
                    backend: Backend::Official,
                    installed: true,
                    status: "Error".to_string(),
                    details: Details::default(),
                    gpa_active: self.gpa_active(),
                    error: Some(error.failure()),
                    tunnel_process: None,
                };
            }
        };

        let details = self
            .run_command(&["show", "--details"], STATUS_TIMEOUT_SECS, None)
            .map(|text| parse_details(&text))
            .unwrap_or_default();

        Snapshot {
            backend: Backend::Official,
            installed: true,
            status: parse_status(&status_text),
            details,
            gpa_active: self.gpa_active(),
            error: None,
            tunnel_process: None,
        }
    }

    pub fn connect(
        &self,
        portal: &str,
        username: &str,
        control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        let binary = self.resolve_binary()?;
        if control.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let preflight = self.check_session_conflict();
        if control.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        preflight?;
        let mut args = vec![
            "connect".to_string(),
            "--portal".to_string(),
            portal.trim().to_string(),
        ];
        if !username.trim().is_empty() {
            args.push("--username".to_string());
            args.push(username.trim().to_string());
        }
        let spec = SpawnSpec::new(binary)
            .args(args)
            .process_group(true)
            .terminate_on_parent_death(true)
            .stdin(SpawnStdio::Null)
            .stdout(SpawnStdio::Piped)
            .stderr(SpawnStdio::Piped)
            .env("LC_ALL", "C");
        let child = self.platform.commands.spawn(&spec).map_err(|error| {
            map_command_error(error, "globalprotect connect", CONNECT_TIMEOUT_SECS)
        })?;
        let _ = control.register_child(child.pid());
        let outcome = crate::backend::run_controlled_child(
            child,
            &control,
            Duration::from_secs(CONNECT_TIMEOUT_SECS),
        );
        control.complete();

        let output = match outcome {
            Ok(output) => output,
            Err(crate::backend::ControlledError::Cancelled) => return Err(BackendError::Cancelled),
            Err(crate::backend::ControlledError::TimedOut) => {
                return Err(BackendError::sign_in_timed_out(format!(
                    "globalprotect connect timed out after {CONNECT_TIMEOUT_SECS}s"
                )))
            }
            Err(crate::backend::ControlledError::Wait(error)) => {
                return Err(BackendError::failed(format!(
                    "waiting for globalprotect: {error}"
                )))
            }
        };
        let text = combine_bytes(&output.stdout, &output.stderr);
        if output.status.success() {
            Ok(lines(&text))
        } else {
            Err(self.cli_failure(&text, "connect"))
        }
    }

    pub fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        self.run_command(&["disconnect"], DISCONNECT_TIMEOUT_SECS, Some("disconnect"))
            .map(|text| lines(&text))
    }

    pub fn disconnect_detached(&self) -> Result<(), BackendError> {
        let binary = self.resolve_binary()?;
        let spec = CommandSpec::new(binary)
            .arg("disconnect")
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        self.platform
            .commands
            .spawn_detached(&spec)
            .map_err(|error| {
                BackendError::failed(format!("failed to start globalprotect disconnect: {error}"))
            })
    }

    pub fn gpa_active(&self) -> bool {
        matches!(
            self.platform.services.status(Service::Gpa),
            Ok(ServiceState::Active)
        )
    }

    pub fn start_gpa(&self) -> Result<(), BackendError> {
        self.platform
            .services
            .start(Service::Gpa)
            .map_err(map_service_error)
    }

    pub fn collect_log(&self) -> Result<String, BackendError> {
        self.run_command(&["collect-log"], RUN_TIMEOUT_SECS, None)
            .map(|text| {
                let text = text.trim().to_string();
                if text.is_empty() {
                    "log bundle written to ~/.GlobalProtect".to_string()
                } else {
                    text
                }
            })
    }

    pub fn ssl_only_status(&self) -> Result<bool, BackendError> {
        let text = self.run_command(&["show", "--ssl-only"], RUN_TIMEOUT_SECS, None)?;
        parse_ssl_only(&text).ok_or_else(|| {
            BackendError::failed(format!(
                "unexpected 'show --ssl-only' output: {}",
                text.trim()
            ))
        })
    }

    pub fn set_ssl_only(&self, enabled: bool) -> Result<(), BackendError> {
        if enabled {
            self.run_command(&["set-config", "--ssl-only"], RUN_TIMEOUT_SECS, None)
                .map(|_| ())
        } else {
            self.run_command(&["set-config"], RUN_TIMEOUT_SECS, None)
                .map(|_| ())
        }
    }

    pub fn toggle_ssl_only(&self, current: bool) -> Result<bool, BackendError> {
        self.set_ssl_only(!current)?;
        self.ssl_only_status()
    }
}

impl VpnBackend for OfficialBackend {
    fn kind(&self) -> Backend {
        Backend::Official
    }

    fn is_installed(&self) -> bool {
        OfficialBackend::is_installed(self)
    }

    fn snapshot(&self) -> Snapshot {
        OfficialBackend::snapshot(self)
    }

    fn connect(
        &self,
        portal: &str,
        username: &str,
        control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        OfficialBackend::connect(self, portal, username, control)
    }

    fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        OfficialBackend::disconnect(self)
    }

    fn disconnect_detached(&self) -> Result<(), BackendError> {
        OfficialBackend::disconnect_detached(self)
    }

    fn gpa_active(&self) -> bool {
        OfficialBackend::gpa_active(self)
    }

    fn start_gpa(&self) -> Result<(), BackendError> {
        OfficialBackend::start_gpa(self)
    }

    fn collect_log(&self) -> Result<String, BackendError> {
        OfficialBackend::collect_log(self)
    }

    fn log_files(&self) -> Vec<BackendLogFile> {
        self.platform
            .paths
            .official_log_files()
            .into_iter()
            .map(|path| BackendLogFile {
                label: path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "GlobalProtect".to_string()),
                path,
            })
            .collect()
    }

    fn ssl_only_status(&self) -> Result<bool, BackendError> {
        OfficialBackend::ssl_only_status(self)
    }

    fn set_ssl_only(&self, enabled: bool) -> Result<(), BackendError> {
        OfficialBackend::set_ssl_only(self, enabled)
    }

    fn toggle_ssl_only(&self, current: bool) -> Result<bool, BackendError> {
        OfficialBackend::toggle_ssl_only(self, current)
    }

    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        Err(BackendError::unsupported(
            "the official GlobalProtect client keeps its own saved sign-in. Clear it from that client",
        ))
    }
}

fn map_command_error(error: CommandError, action: &str, timeout_secs: u64) -> BackendError {
    let rendered = error.to_string();
    match error {
        CommandError::Timeout { .. } => {
            BackendError::timeout(format!("{action} timed out after {timeout_secs}s"))
        }
        CommandError::NotFound { .. } => {
            BackendError::no_backend(format!("failed to run globalprotect: {rendered}"))
        }
        CommandError::PermissionDenied { .. } => {
            BackendError::unavailable(format!("failed to run globalprotect: {rendered}"))
        }
        other => BackendError::failed(format!("failed to run globalprotect: {other}")),
    }
}

fn map_service_error(error: ServiceError) -> BackendError {
    let message = error.to_string();
    match error {
        ServiceError::Unsupported { .. } => BackendError::unsupported(message),
        ServiceError::Unavailable { .. } => BackendError::unavailable(message),
        ServiceError::Timeout { .. } => BackendError::timeout(message),
        ServiceError::Failed { .. } | ServiceError::Io { .. } => BackendError::failed(message),
    }
}

#[cfg(test)]
mod tests;
