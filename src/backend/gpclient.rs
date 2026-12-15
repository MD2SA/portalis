//! gpclient/gpauth backend backed by the platform adapters.

use crate::backend::{
    clean_output, lines, plain_command, run_controlled_child, AuthResult, Backend, BackendError,
    ControlledError, GpclientEarlyExit, GpclientStart, Snapshot, VpnBackend,
};
use crate::config::{ClientOs, ConnectMode, ConnectTarget, ConnectionOptions, KnownGateway};
use crate::connection::{process_identity, AuthControl, ChildGuard, ProcessIdentity};
use crate::options::expand_home;
use crate::platform::{
    Platform, PrivilegeError, ProcessError, ProcessInfo, SpawnOptions, SpawnSpec, SpawnStdio,
    ToolId,
};
use crate::session::{
    clear_credential_locations, parse_gpclient_gateways, parse_gpclient_session_info,
    CredentialClearReport, CredentialLocation, GatewayInfo, SessionInfo,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const AUTH_TIMEOUT: Duration = Duration::from_secs(300);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to watch a freshly spawned tunnel before calling it running.
/// Log lines scanned for gateway names while a tunnel is up.
const GATEWAY_LOG_LINES: usize = 400;
const GPCLIENT_START_GRACE: Duration = Duration::from_millis(500);
/// Log lines scanned for session lifetime and gateway names.
const SESSION_LOG_SCAN_LINES: usize = 2000;

/// Linux gpclient/gpauth backend.
pub struct GpclientBackend {
    platform: Arc<Platform>,
    lock_candidates: Option<Vec<PathBuf>>,
}

impl GpclientBackend {
    pub fn new(platform: Arc<Platform>) -> Self {
        Self {
            platform,
            lock_candidates: None,
        }
    }

    pub fn platform(&self) -> &Platform {
        &self.platform
    }

    /// Override the lock candidate list for tests/embedding. Production reads
    /// [`crate::platform::PlatformPaths::gpclient_lock_candidates`].
    pub fn with_lock_candidates(mut self, candidates: Vec<PathBuf>) -> Self {
        self.lock_candidates = Some(candidates);
        self
    }

    pub fn lock_candidates(&self) -> Vec<PathBuf> {
        self.lock_candidates
            .clone()
            .unwrap_or_else(|| self.platform.paths.gpclient_lock_candidates())
    }

    pub fn is_installed(&self) -> bool {
        self.platform.tools.is_available(ToolId::Gpclient)
            && self.platform.tools.is_available(ToolId::Gpauth)
    }

    fn resolve_tool(&self, tool: ToolId, action: &str) -> Result<PathBuf, BackendError> {
        self.platform
            .tools
            .resolve(tool)
            .map(|resolved| resolved.path)
            .map_err(|error| BackendError::unavailable(format!("failed to run {action}: {error}")))
    }

    fn resolve_gpclient(&self) -> Result<PathBuf, BackendError> {
        self.resolve_tool(ToolId::Gpclient, "gpclient")
    }

    pub fn snapshot(&self) -> Snapshot {
        let running = self.gpclient_running();
        let ip = self.tun_ip();

        let (status, error, ip) = match (&running, &ip) {
            (RunningProbe::Running(_), IpProbe::Found(address)) => {
                (gpclient_status(true, true), None, Some(address.clone()))
            }
            (RunningProbe::Running(_), IpProbe::Absent) => {
                (gpclient_status(true, false), None, None)
            }
            (RunningProbe::Running(_), IpProbe::Unknown(message)) => {
                ("Unknown", Some(message.clone()), None)
            }
            (RunningProbe::NotRunning, _) => {
                // A tun* address by itself proves nothing: another VPN client
                // may own it. Only a verified gpclient process makes it ours.
                ("Disconnected", None, None)
            }
            (RunningProbe::Unknown(message), _) => ("Unknown", Some(message.clone()), None),
        };
        let tunnel_process = match &running {
            RunningProbe::Running(identity) => Some(*identity),
            _ => None,
        };

        // The gateway list only comes from our own gpclient log, so only read
        // it while a verified tunnel process is running.
        let gateway_log = match &running {
            RunningProbe::Running(_) => self
                .gpclient_log_tail(GATEWAY_LOG_LINES)
                .map(|lines| parse_gateway_log(&lines.join("\n")))
                .unwrap_or_default(),
            _ => GatewayLog::default(),
        };

        Snapshot {
            backend: Backend::Gpclient,
            installed: true,
            status: status.to_string(),
            details: crate::backend::Details {
                ip: ip.unwrap_or_default(),
                protocol: "SSL".to_string(),
                gateway: gateway_log
                    .current
                    .as_ref()
                    .map(KnownGateway::label)
                    .unwrap_or_default(),
                gateways: gateway_log.gateways,
                ..crate::backend::Details::default()
            },
            gpa_active: false,
            error,
            tunnel_process,
        }
    }

    fn gpclient_running(&self) -> RunningProbe {
        self.gpclient_running_for(&self.lock_candidates())
    }

    fn gpclient_running_for(&self, candidates: &[PathBuf]) -> RunningProbe {
        let mut inspect_error: Option<String> = None;
        for path in candidates {
            match fs::read_to_string(path) {
                Ok(text) => {
                    if let Some(pid) = lock_pid(&text) {
                        match self.inspect_process(pid) {
                            ProcessProbe::Gpclient(identity) => {
                                return RunningProbe::Running(identity)
                            }
                            ProcessProbe::NotGpclient | ProcessProbe::Missing => {}
                            ProcessProbe::Unknown(error) => {
                                inspect_error = Some(error);
                            }
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    // Lock unreadable (for example root-only mode 0600): fall
                    // back to native process inspection below.
                }
            }
        }

        match self.scan_gpclient_processes() {
            RunningProbe::Running(identity) => RunningProbe::Running(identity),
            RunningProbe::NotRunning => match inspect_error {
                Some(error) => RunningProbe::Unknown(error),
                None => RunningProbe::NotRunning,
            },
            RunningProbe::Unknown(error) => RunningProbe::Unknown(error),
        }
    }

    fn scan_gpclient_processes(&self) -> RunningProbe {
        let processes = match self.platform.processes.list_named("gpclient") {
            Ok(processes) => processes,
            Err(error) => {
                return RunningProbe::Unknown(format!("process inspection failed: {error}"));
            }
        };
        let mut probe_error = None;
        for info in processes {
            match self.verify_process_info(info) {
                ProcessProbe::Gpclient(identity) => {
                    return RunningProbe::Running(identity);
                }
                ProcessProbe::NotGpclient | ProcessProbe::Missing => {}
                ProcessProbe::Unknown(error) => probe_error = Some(error),
            }
        }
        match probe_error {
            Some(error) => RunningProbe::Unknown(error),
            None => RunningProbe::NotRunning,
        }
    }

    fn inspect_process(&self, pid: u32) -> ProcessProbe {
        match self.platform.processes.inspect(pid) {
            Ok(info) => self.verify_process_info(info),
            Err(ProcessError::NotFound { .. }) => ProcessProbe::Missing,
            Err(ProcessError::PermissionDenied { path, detail, .. }) => ProcessProbe::Unknown(
                format!("reading {}: permission denied: {detail}", path.display()),
            ),
            Err(ProcessError::Io { path, detail, .. }) => {
                ProcessProbe::Unknown(format!("reading {}: {detail}", path.display()))
            }
            Err(ProcessError::Unsupported { detail }) => {
                ProcessProbe::Unknown(format!("process inspection unavailable: {detail}"))
            }
        }
    }

    fn verify_process_info(&self, info: ProcessInfo) -> ProcessProbe {
        if info.name != "gpclient" {
            return ProcessProbe::NotGpclient;
        }
        let self_uid = Some(self.platform.processes.current_uid());
        if !process_uid_allowed(info.uid, self_uid) {
            return ProcessProbe::NotGpclient;
        }
        if !info.state.is_alive() {
            return ProcessProbe::Missing;
        }
        let mut cmdline = Vec::new();
        for arg in &info.argv {
            cmdline.extend_from_slice(arg.as_bytes());
            cmdline.push(0);
        }
        if info.argv.is_empty() || !is_gpclient_tunnel_cmdline(&cmdline) {
            return ProcessProbe::NotGpclient;
        }
        let identity = match self.platform.processes.start_ticks(info.pid) {
            Ok(Some(start_ticks)) => ProcessIdentity {
                pid: info.pid,
                start_ticks,
            },
            Ok(None) => match process_identity(&*self.platform.processes, info.pid) {
                Some(identity) => identity,
                // Injected/custom inspectors may not expose procfs start ticks.
                None => ProcessIdentity {
                    pid: info.pid,
                    start_ticks: 0,
                },
            },
            Err(ProcessError::NotFound { .. }) => return ProcessProbe::Missing,
            Err(error) => {
                return ProcessProbe::Unknown(format!("reading process identity: {error}"));
            }
        };
        ProcessProbe::Gpclient(identity)
    }

    fn tun_ip(&self) -> IpProbe {
        match self.platform.network.tunnel_ipv4() {
            Ok(Some(address)) => IpProbe::Found(address.to_string()),
            Ok(None) => IpProbe::Absent,
            Err(error) => IpProbe::Unknown(format!("tunnel address probe failed: {error}")),
        }
    }

    /// Human-readable `gpauth` command line using the resolved tool path.
    pub fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        let program = self
            .platform
            .tools
            .resolve(ToolId::Gpauth)
            .map(|tool| tool.path.display().to_string())
            .unwrap_or_else(|_| "gpauth".to_string());
        plain_command(&program, &gpauth_args(target))
    }

    /// Human-readable elevated gpclient command using the resolved helper and
    /// absolute gpclient path.
    pub fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        let program = self
            .platform
            .tools
            .resolve(ToolId::Gpclient)
            .map(|tool| tool.path)
            .unwrap_or_else(|_| PathBuf::from("gpclient"));
        self.platform
            .privileges
            .describe(&program, &gpclient_connect_args(target))
    }

    pub fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        let binary = self.resolve_tool(ToolId::Gpauth, "gpauth")?;
        let spec = SpawnSpec::new(binary)
            .args(gpauth_args(target))
            .stdin(SpawnStdio::Null)
            .stdout(SpawnStdio::Piped)
            .stderr(SpawnStdio::Piped)
            .env("LC_ALL", "C");
        let child = self
            .platform
            .commands
            .spawn(&spec)
            .map_err(|error| BackendError::failed(format!("failed to run gpauth: {error}")))?;
        let _ = control.register_child(child.pid());
        let outcome = run_controlled_child(child, &control, AUTH_TIMEOUT);
        control.complete();

        let output = match outcome {
            Ok(output) => output,
            Err(ControlledError::Cancelled) => return Err(BackendError::Cancelled),
            Err(ControlledError::TimedOut) => {
                return Err(BackendError::timeout(format!(
                    "gpauth timed out after {}s",
                    AUTH_TIMEOUT.as_secs()
                )))
            }
            Err(ControlledError::Wait(error)) => {
                return Err(BackendError::failed(format!("waiting for gpauth: {error}")))
            }
        };
        if control.is_cancelled() {
            return Err(BackendError::Cancelled);
        }

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = clean_output(&String::from_utf8_lossy(&output.stderr));
        let mut logs = lines(&stderr);

        if !output.status.success() {
            let message = stderr.trim();
            return Err(BackendError::failed(if message.is_empty() {
                format!("gpauth failed (exit {})", output.status)
            } else {
                message.to_string()
            }));
        }

        let cookie = stdout.trim().to_string();
        if cookie.is_empty() {
            return Err(BackendError::failed("gpauth returned an empty cookie"));
        }
        if let Some(error) = gpauth_failure(&cookie) {
            return Err(BackendError::failed(error));
        }

        if control.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        let ignore_tls = target.options.ignore_tls_errors;
        let sudo_ready = self.sudo_connect_ready_for(ignore_tls);
        if !sudo_ready && ignore_tls {
            logs.push(
                "passwordless sudo not available for `gpclient --ignore-tls-errors connect`; \
                 a sudoers rule must allow `gpclient --ignore-tls-errors connect *`"
                    .to_string(),
            );
        }
        if control.is_cancelled() {
            return Err(BackendError::Cancelled);
        }
        Ok(AuthResult {
            cookie,
            logs,
            sudo_ready,
        })
    }

    pub fn sudo_connect_ready(&self) -> bool {
        self.sudo_connect_ready_for(false)
    }

    /// Probe sudo with the same argv shape the real connect will use.
    pub fn sudo_connect_ready_for(&self, ignore_tls_errors: bool) -> bool {
        let Ok(binary) = self.resolve_gpclient() else {
            return false;
        };
        let args = sudo_probe_args(ignore_tls_errors);
        self.platform.privileges.probe_ready(&binary, &args)
    }

    pub fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        self.platform
            .privileges
            .authenticate(password)
            .map_err(map_privilege_error)
    }

    pub fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        let log_path = self
            .gpclient_log_path()
            .ok_or_else(|| BackendError::unavailable("cannot determine cache directory"))?;
        if let Some(parent) = log_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                BackendError::failed(format!("creating {}: {error}", parent.display()))
            })?;
        }
        let log = fs::File::create(&log_path).map_err(|error| {
            BackendError::failed(format!("creating {}: {error}", log_path.display()))
        })?;
        let mut permissions = log
            .metadata()
            .map_err(|error| {
                BackendError::failed(format!("reading {} metadata: {error}", log_path.display()))
            })?
            .permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(&log_path, permissions).map_err(|error| {
            BackendError::failed(format!("securing {}: {error}", log_path.display()))
        })?;
        let log_err = log
            .try_clone()
            .map_err(|error| BackendError::failed(format!("cloning log handle: {error}")))?;

        let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient")?;
        let options = SpawnOptions::new()
            .process_group(true)
            .stdin(SpawnStdio::Piped)
            .stdout(SpawnStdio::File(log))
            .stderr(SpawnStdio::File(log_err))
            .env("LC_ALL", "C");
        let mut managed = self
            .platform
            .privileges
            .spawn_privileged(&binary, &gpclient_connect_args(target), options)
            .map_err(|error| {
                BackendError::failed(format!("failed to run sudo gpclient: {error}"))
            })?;

        // If sudo exits before gpclient reads the cookie the write can fail
        // with EPIPE. Keep the error: an early exit is classified below, and a
        // child that is still running without its cookie must not be treated
        // as healthy.
        let write_error = managed.write_stdin(cookie.as_bytes()).err();

        let mut guard = ChildGuard::new_group(managed);
        if let Some(status) = wait_for_early_exit(&mut guard, GPCLIENT_START_GRACE) {
            let log = log_tail_from(&log_path, 20);
            // Ask sudo again instead of parsing its (possibly localized)
            // message.
            let needs_sudo = !status.success() && !self.sudo_connect_ready();
            return Ok(GpclientStart::EarlyExit(GpclientEarlyExit {
                status,
                log,
                needs_sudo,
            }));
        }

        if let Some(error) = write_error {
            let _ = guard.terminate();
            return Err(BackendError::failed(format!(
                "failed to pass the cookie to gpclient: {error}"
            )));
        }

        let child = guard
            .into_child()
            .ok_or_else(|| BackendError::failed("gpclient exited before it was ready"))?;
        Ok(GpclientStart::Running(child))
    }

    pub fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        self.gpclient_disconnect_with(&self.lock_candidates())
    }

    /// Disconnect using an explicit lock candidate list (tests/embedding).
    pub fn gpclient_disconnect_with(&self, candidates: &[PathBuf]) -> Result<(), BackendError> {
        let mut verified = false;
        let mut permission_denied = false;
        let mut read_error: Option<String> = None;
        for path in candidates {
            match fs::read_to_string(path) {
                Ok(text) => {
                    if let Some(pid) = lock_pid(&text) {
                        if matches!(self.inspect_process(pid), ProcessProbe::Gpclient(_)) {
                            verified = true;
                            break;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    // The lock exists but is readable only by root; sudo
                    // gpclient disconnect can read it itself.
                    permission_denied = true;
                }
                Err(error) => {
                    if read_error.is_none() {
                        read_error = Some(format!("reading {}: {error}", path.display()));
                    }
                }
            }
        }

        if !verified && !permission_denied {
            if let Some(error) = read_error {
                return Err(BackendError::failed(error));
            }
            let lock_display = candidates
                .first()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "/run/gpclient.lock".to_string());
            return match self.gpclient_running_for(candidates) {
                RunningProbe::NotRunning => Ok(()),
                RunningProbe::Running(identity) => Err(BackendError::failed(format!(
                    "gpclient process {} is running without a valid lock file at {}; it may still be connecting",
                    identity.pid, lock_display
                ))),
                RunningProbe::Unknown(error) => Err(BackendError::failed(format!(
                    "cannot verify gpclient state before disconnect: {error}"
                ))),
            };
        }

        let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient")?;
        let args = vec!["disconnect".to_string()];
        match self
            .platform
            .privileges
            .run_privileged(DISCONNECT_TIMEOUT, &binary, &args)
        {
            Ok(_) => Ok(()),
            Err(PrivilegeError::CredentialsRequired { message }) => {
                Err(BackendError::credentials_required(message))
            }
            Err(PrivilegeError::Timeout { .. }) => Err(BackendError::timeout(format!(
                "gpclient disconnect timed out after {}s",
                DISCONNECT_TIMEOUT.as_secs()
            ))),
            Err(PrivilegeError::Unsupported { message }) => Err(BackendError::unsupported(message)),
            Err(PrivilegeError::Failed { message, .. }) => {
                let message = if let Some(rest) = message.strip_prefix("sudo failed (") {
                    format!("sudo gpclient disconnect failed ({rest}")
                } else {
                    message
                };
                Err(BackendError::failed(message))
            }
            Err(PrivilegeError::Unavailable { message })
            | Err(PrivilegeError::InvalidCommand { message })
            | Err(PrivilegeError::Io { message }) => Err(BackendError::failed(message)),
        }
    }

    pub fn gpclient_log_path(&self) -> Option<PathBuf> {
        self.platform.paths.gpclient_log_file()
    }

    /// Session lifetime from the `VPN session info:` line gpclient 3.x logs
    /// once the tunnel is up. Older gpclient versions do not log it.
    pub fn session_info(&self) -> Option<SessionInfo> {
        let path = self.gpclient_log_path()?;
        let lines = read_log_tail(&path, SESSION_LOG_SCAN_LINES).ok()?;
        parse_gpclient_session_info(&lines)
    }

    /// Gateways gpclient tried during the last run (from its log).
    pub fn known_gateways(&self) -> Vec<GatewayInfo> {
        self.gpclient_log_path()
            .and_then(|path| read_log_tail(&path, SESSION_LOG_SCAN_LINES).ok())
            .map(|lines| parse_gpclient_gateways(&lines))
            .unwrap_or_default()
    }

    /// User-owned sign-in caches of gpauth/gpclient. gp-tui itself never
    /// persists cookies or passwords (the cookie lives only in memory and on
    /// gpclient's stdin), and neither tool uses the desktop keyring.
    pub fn credential_locations(&self) -> Vec<CredentialLocation> {
        let paths = &self.platform.paths;
        [
            (
                paths.gpauth_data_dir(),
                "gpauth embedded-browser cookies and site data",
            ),
            (paths.gpauth_cache_dir(), "gpauth embedded-browser cache"),
            (
                paths.gpclient_cookie_cache_file(),
                "gpclient remembered portal cookie",
            ),
        ]
        .into_iter()
        .filter_map(|(path, description)| path.map(|path| CredentialLocation { path, description }))
        .collect()
    }

    pub fn clear_credentials(&self) -> CredentialClearReport {
        let mut report = clear_credential_locations(&self.credential_locations());
        report.notes.push(
            "Your external browser keeps its own SSO session; sign out there to force a fresh login."
                .to_string(),
        );
        report
    }

    pub fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        let path = self
            .gpclient_log_path()
            .ok_or_else(|| BackendError::unavailable("cannot determine cache directory"))?;
        read_log_tail(&path, max).map_err(BackendError::failed)
    }
}

impl VpnBackend for GpclientBackend {
    fn kind(&self) -> Backend {
        Backend::Gpclient
    }

    fn is_installed(&self) -> bool {
        GpclientBackend::is_installed(self)
    }

    fn snapshot(&self) -> Snapshot {
        GpclientBackend::snapshot(self)
    }

    fn connect(
        &self,
        _portal: &str,
        _username: &str,
        _control: Arc<AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        Err(BackendError::unsupported(
            "gpclient backend uses gpclient_auth + gpclient_start instead of connect",
        ))
    }

    fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        GpclientBackend::gpclient_disconnect(self).map(|()| Vec::new())
    }

    fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        GpclientBackend::gpclient_auth(self, target, control)
    }

    fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        GpclientBackend::gpclient_start(self, cookie, target)
    }

    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        GpclientBackend::gpclient_disconnect(self)
    }

    fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        GpclientBackend::sudo_authenticate(self, password)
    }

    fn sudo_connect_ready(&self) -> bool {
        GpclientBackend::sudo_connect_ready(self)
    }

    fn describe_gpauth(&self, target: &ConnectTarget) -> String {
        GpclientBackend::describe_gpauth(self, target)
    }

    fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        GpclientBackend::describe_gpclient(self, target)
    }

    fn gpclient_log_path(&self) -> Option<PathBuf> {
        GpclientBackend::gpclient_log_path(self)
    }

    fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        GpclientBackend::gpclient_log_tail(self, max)
    }

    fn session_info(&self) -> Option<SessionInfo> {
        GpclientBackend::session_info(self)
    }

    fn known_gateways(&self) -> Vec<GatewayInfo> {
        GpclientBackend::known_gateways(self)
    }

    fn credential_locations(&self) -> Vec<CredentialLocation> {
        GpclientBackend::credential_locations(self)
    }

    fn clear_credentials(&self) -> Result<CredentialClearReport, BackendError> {
        Ok(GpclientBackend::clear_credentials(self))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RunningProbe {
    Running(ProcessIdentity),
    NotRunning,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IpProbe {
    Found(String),
    Absent,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProcessProbe {
    Gpclient(ProcessIdentity),
    NotGpclient,
    Missing,
    Unknown(String),
}

fn gpclient_status(running: bool, has_ip: bool) -> &'static str {
    if running {
        if has_ip {
            "Connected"
        } else {
            "Connecting"
        }
    } else {
        "Disconnected"
    }
}

/// Returns `true` when a `gpclient` cmdline byte buffer invokes the `connect`
/// subcommand, allowing the global flags gpclient may place before it.
pub(crate) fn is_gpclient_tunnel_cmdline(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mut args = bytes.strip_suffix(&[0]).unwrap_or(bytes).split(|&b| b == 0);
    if args.next().is_none() {
        return false;
    }
    while let Some(arg) = args.next() {
        if arg == b"--fix-openssl"
            || arg == b"--ignore-tls-errors"
            || arg.starts_with(b"--lock-file=")
            || arg.starts_with(b"--log-format=")
            || arg.starts_with(b"--background-worker-fd=")
            || is_repeated_short_flag(arg, b'v')
            || is_repeated_short_flag(arg, b'q')
        {
            continue;
        }
        if arg == b"--lock-file" || arg == b"--log-format" || arg == b"--background-worker-fd" {
            if args.next().is_none() {
                return false;
            }
            continue;
        }
        return arg == b"connect";
    }
    false
}

fn is_repeated_short_flag(arg: &[u8], flag: u8) -> bool {
    arg.len() >= 2 && arg[0] == b'-' && arg[1..].iter().all(|&byte| byte == flag)
}

fn process_uid_allowed(uid: u32, self_uid: Option<u32>) -> bool {
    uid == 0 || self_uid == Some(uid)
}

fn lock_pid(text: &str) -> Option<u32> {
    text.trim().split(':').next()?.trim().parse().ok()
}

/// Fallback parser for `ip -brief addr` output (kept for tests/diagnostics;
/// runtime probing uses `getifaddrs` through the platform network port).
pub fn parse_tun_ip(text: &str) -> Option<String> {
    crate::platform::parse_tun_ip(text)
}

/// `gpauth` 2.6 reports browser/auth failures as JSON on stdout and can still
/// exit successfully. Do not let that payload reach gpclient as a cookie.
fn gpauth_failure(stdout: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    value
        .get("failure")
        .and_then(|message| message.as_str())
        .map(|message| format!("gpauth failed: {message}"))
}

pub(crate) fn gpauth_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec![target.host.trim().to_string(), "--browser".to_string()];
    if target.mode == ConnectMode::Gateway {
        args.push("--gateway".to_string());
    }
    if target.client_os != ClientOs::Linux {
        args.push("--os".to_string());
        args.push(target.client_os.as_arg().to_string());
    }
    push_shared_option_args(&mut args, &target.options);
    if target.options.ignore_tls_errors {
        args.push("--ignore-tls-errors".to_string());
    }
    args
}

/// Options that `gpauth` and `gpclient connect` both accept. Values use the
/// `--flag=value` form so a path or value can never be parsed as a separate
/// argument (or a positional server).
fn push_shared_option_args(args: &mut Vec<String>, options: &ConnectionOptions) {
    let version = options.client_version.trim();
    if !version.is_empty() {
        args.push(format!("--client-version={version}"));
    }
    let certificate = options.certificate.trim();
    if !certificate.is_empty() {
        args.push(format!("--certificate={}", expand_home(certificate)));
        let key = options.ssl_key.trim();
        if !key.is_empty() {
            args.push(format!("--sslkey={}", expand_home(key)));
        }
    }
}

/// Name of the invoking user, so a custom HIP script is not run as root.
fn current_username() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage or null; the
    // name is copied before any other passwd call can overwrite it.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*entry).pw_name)
            .to_str()
            .ok()
            .map(str::to_string)
    }
}

/// Probe argv matching the real connect: the top-level flag precedes `connect`.
fn sudo_probe_args(ignore_tls_errors: bool) -> Vec<String> {
    let mut args = Vec::new();
    if ignore_tls_errors {
        args.push("--ignore-tls-errors".to_string());
    }
    args.push("connect".to_string());
    args.push("--help".to_string());
    args
}

/// gpclient arguments without the program name.
///
/// `--ignore-tls-errors` is a top-level gpclient option and must come before
/// the `connect` subcommand; narrow sudoers rules of the form
/// `gpclient connect *` do not match that command line.
pub(crate) fn gpclient_connect_args(target: &ConnectTarget) -> Vec<String> {
    gpclient_connect_args_for(target, current_username())
}

fn gpclient_connect_args_for(target: &ConnectTarget, hip_user: Option<String>) -> Vec<String> {
    let options = &target.options;
    let mut args = Vec::new();
    if options.ignore_tls_errors {
        args.push("--ignore-tls-errors".to_string());
    }
    args.push("connect".to_string());
    // Validated by `ConnectionOptions::validate`: every entry is a single
    // option token, never a positional or a flag the flow manages.
    args.extend(options.extra_args.iter().cloned());
    if options.hip {
        let script = options.hip_script.trim();
        if script.is_empty() {
            // `--hip` takes an optional value; the bare form must never be
            // followed by the positional server, so it is always
            // followed by `--cookie-on-stdin`.
            args.push("--hip".to_string());
        } else {
            args.push(format!("--hip={}", expand_home(script)));
            if let Some(user) = hip_user.filter(|user| user != "root") {
                args.push(format!("--hip-user={user}"));
            }
        }
    }
    args.push("--cookie-on-stdin".to_string());
    match target.mode {
        ConnectMode::Portal => {
            // Gateways that reject the portal auth cookie trigger a second SAML
            // login. Select the same external browser that gpauth used for the
            // portal so that login reuses the browser's SSO session; otherwise
            // gpclient opens its own embedded WebKit window with an empty cookie
            // jar and Okta asks for credentials again.
            args.push("--browser=auto".to_string());
            let gateway = options.selected_gateway.trim();
            if gateway.is_empty() {
                // Without a gateway selection prompt (stdin carries the
                // cookie), try gateways in the server-provided priority order.
                args.push("--auto-gateway".to_string());
            } else {
                args.push(format!("--gateway={gateway}"));
            }
        }
        ConnectMode::Gateway => {
            // Direct gateway auth produces its own cookie. `--as-gateway`
            // skips the portal entirely; `--browser` (no value) is the form
            // recommended for gpclient 2.6.x with external browsers.
            args.push("--as-gateway".to_string());
        }
    }
    if target.client_os != ClientOs::Linux {
        args.push("--os".to_string());
        args.push(target.client_os.as_arg().to_string());
    }
    push_shared_option_args(&mut args, options);
    if let Some(mtu) = options.mtu {
        args.push(format!("--mtu={mtu}"));
    }
    if let Some(dpd) = options.dpd_interval {
        args.push(format!("--force-dpd={dpd}"));
    }
    if let Some(timeout) = options.reconnect_timeout {
        args.push(format!("--reconnect-timeout={timeout}"));
    }
    if options.no_dtls {
        args.push("--no-dtls".to_string());
    }
    if !target.username.trim().is_empty() {
        args.push("--user".to_string());
        args.push(target.username.trim().to_string());
    }
    args.push(target.host.trim().to_string());
    if target.mode == ConnectMode::Gateway {
        // `--browser` takes an optional value. Put it after the positional
        // server so clap cannot mistake the gateway host for a browser name.
        args.push("--browser".to_string());
    }
    args
}

/// Gateway information gpclient wrote to its log for the current run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GatewayLog {
    /// Number of gateways the portal config listed ("Found N gateways").
    pub portal_count: Option<usize>,
    /// Every gateway gpclient named, in log order, without duplicates.
    pub gateways: Vec<KnownGateway>,
    /// The gateway of the most recent connection attempt.
    pub current: Option<KnownGateway>,
}

/// Parse a gateway mention such as `VPN East (gw1.example.com)` or a bare
/// address.
fn parse_gateway_mention(text: &str) -> Option<KnownGateway> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(stripped) = text.strip_suffix(')') {
        if let Some(open) = stripped.rfind(" (") {
            let name = stripped[..open].trim();
            let address = stripped[open + 2..].trim();
            if !address.is_empty() && !address.contains(char::is_whitespace) {
                return Some(KnownGateway {
                    name: name.to_string(),
                    address: address.to_string(),
                });
            }
        }
    }
    if text.contains(char::is_whitespace) {
        return None;
    }
    Some(KnownGateway {
        name: String::new(),
        address: text.to_string(),
    })
}

/// Extract the gateway list gpclient (2.x/3.x) logs while it reads the portal
/// config and selects a gateway. gpclient does not print the full portal list,
/// only the count and each gateway it tries, so the result can be partial.
pub fn parse_gateway_log(text: &str) -> GatewayLog {
    const MARKERS: &[&str] = &[
        "Auto-gateway: attempting gateway ",
        "Connecting to the selected gateway: ",
        "Connecting to the only available gateway: ",
    ];
    let mut log = GatewayLog::default();
    for line in text.lines() {
        if let Some(index) = line.find("Found ") {
            let rest = &line[index + "Found ".len()..];
            if let Some(count) = rest.strip_suffix(" gateways in portal config") {
                if let Ok(count) = count.trim().parse() {
                    log.portal_count = Some(count);
                }
                continue;
            }
        }
        for marker in MARKERS {
            let Some(index) = line.find(marker) else {
                continue;
            };
            if let Some(gateway) = parse_gateway_mention(&line[index + marker.len()..]) {
                if !log
                    .gateways
                    .iter()
                    .any(|known| known.address.eq_ignore_ascii_case(&gateway.address))
                {
                    log.gateways.push(gateway.clone());
                }
                log.current = Some(gateway);
            }
            break;
        }
    }
    log
}

/// gpclient arguments including the historical leading program name.
pub fn gpclient_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec!["gpclient".to_string()];
    args.extend(gpclient_connect_args(target));
    args
}

fn wait_for_early_exit(
    child: &mut ChildGuard,
    grace: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn log_tail_from(path: &Path, max: usize) -> Vec<String> {
    read_log_tail(path, max).unwrap_or_default()
}

fn read_log_tail(path: &Path, max: usize) -> Result<Vec<String>, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("reading {}: {error}", path.display()))?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let start = lines.len().saturating_sub(max);
    Ok(lines.split_off(start))
}

fn map_privilege_error(error: PrivilegeError) -> BackendError {
    let message = error.message().to_string();
    match error {
        PrivilegeError::CredentialsRequired { .. } => BackendError::credentials_required(message),
        PrivilegeError::Unsupported { .. } => BackendError::unsupported(message),
        PrivilegeError::Unavailable { .. } => BackendError::unavailable(message),
        PrivilegeError::Timeout { .. } => BackendError::timeout(message),
        PrivilegeError::Failed { .. }
        | PrivilegeError::InvalidCommand { .. }
        | PrivilegeError::Io { .. } => BackendError::failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::{
        fake_process, locator_for, ok_output, platform_with, unused_runner, FakeNetworkProbe,
        FakePrivilegeBroker, FakeProcessInspector, FakeServiceManager, PrivilegeCall,
    };
    use crate::backend::AUTH_CANCELLED;
    use crate::connection::managed_std_child;
    use crate::platform::linux::test_support::{write_fake_executable, TempDir};
    use crate::platform::{
        CommandOutput, CommandRunner, EnvSnapshot, LinuxCommandRunner, NetworkError, NetworkProbe,
        Platform, PrivilegeBroker, PrivilegeError, PrivilegeKind, ProcessError, ProcessInspector,
        ProcessState, SudoPrivilegeBroker,
    };
    use std::net::Ipv4Addr;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::sync::Arc;

    fn target(host: &str, mode: ConnectMode, client_os: ClientOs) -> ConnectTarget {
        ConnectTarget {
            mode,
            host: host.to_string(),
            username: String::new(),
            client_os,
            options: Default::default(),
        }
    }

    fn no_privileges() -> Arc<dyn PrivilegeBroker> {
        Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None))
    }

    fn snapshot_platform(
        dir: &TempDir,
        processes: Arc<dyn ProcessInspector>,
        network: Arc<dyn NetworkProbe>,
        env: EnvSnapshot,
    ) -> Arc<Platform> {
        let commands: Arc<dyn CommandRunner> = unused_runner();
        platform_with(
            env,
            Arc::new(locator_for(dir.path())),
            commands,
            processes,
            network,
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        )
    }

    fn verified_inspector(pid: u32, start_ticks: u64, argv: &[&str]) -> FakeProcessInspector {
        FakeProcessInspector::new(1000).with_process(
            fake_process(pid, "gpclient", 1000, ProcessState::Sleeping, argv),
            start_ticks,
        )
    }

    fn lock_file(dir: &TempDir, name: &str, pid: u32) -> PathBuf {
        dir.write_file(name, format!("{pid}:1234\n").as_bytes(), 0o600)
    }

    #[test]
    fn parses_gpclient_lock_and_status() {
        assert_eq!(lock_pid("1234\n"), Some(1234));
        assert_eq!(lock_pid("1234:8080"), Some(1234));
        assert_eq!(lock_pid("not-a-pid"), None);
        assert_eq!(gpclient_status(true, true), "Connected");
        assert_eq!(gpclient_status(true, false), "Connecting");
        assert_eq!(gpclient_status(false, true), "Disconnected");
        assert_eq!(gpclient_status(false, false), "Disconnected");
        assert!(process_uid_allowed(0, Some(1000)));
        assert!(process_uid_allowed(1000, Some(1000)));
        assert!(!process_uid_allowed(1001, Some(1000)));
    }

    #[test]
    fn builds_gpclient_and_gpauth_args() {
        let portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
        assert_eq!(
            gpclient_args(&portal),
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "--browser=auto",
                "--auto-gateway",
                "vpn.example.com"
            ]
        );
        let mut with_user = portal.clone();
        with_user.username = "user@example.com".to_string();
        assert_eq!(
            gpclient_args(&with_user),
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "--browser=auto",
                "--auto-gateway",
                "--user",
                "user@example.com",
                "vpn.example.com"
            ]
        );

        let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
        assert_eq!(
            gpauth_args(&direct),
            vec![
                "vpn.iscte-iul.pt",
                "--browser",
                "--gateway",
                "--os",
                "Windows"
            ]
        );
        assert_eq!(
            gpclient_args(&direct),
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "--as-gateway",
                "--os",
                "Windows",
                "vpn.iscte-iul.pt",
                "--browser"
            ]
        );
        assert_eq!(
            gpclient_connect_args(&direct),
            vec![
                "connect",
                "--cookie-on-stdin",
                "--as-gateway",
                "--os",
                "Windows",
                "vpn.iscte-iul.pt",
                "--browser"
            ]
        );
    }

    #[test]
    fn maps_profile_options_onto_gpclient_and_gpauth_args() {
        let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
        portal.username = "alice".to_string();
        portal.options = ConnectionOptions {
            hip: true,
            certificate: "/certs/client.pem".to_string(),
            ssl_key: "/certs/client.key".to_string(),
            ignore_tls_errors: true,
            client_version: "6.2.4-49".to_string(),
            mtu: Some(1300),
            dpd_interval: Some(30),
            reconnect_timeout: Some(120),
            no_dtls: true,
            extra_args: vec!["--disable-ipv6".to_string()],
            selected_gateway: "gw2.example.com".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            gpclient_connect_args_for(&portal, Some("alice".to_string())),
            vec![
                "--ignore-tls-errors",
                "connect",
                "--disable-ipv6",
                "--hip",
                "--cookie-on-stdin",
                "--browser=auto",
                "--gateway=gw2.example.com",
                "--client-version=6.2.4-49",
                "--certificate=/certs/client.pem",
                "--sslkey=/certs/client.key",
                "--mtu=1300",
                "--force-dpd=30",
                "--reconnect-timeout=120",
                "--no-dtls",
                "--user",
                "alice",
                "vpn.example.com",
            ]
        );
        assert!(is_gpclient_tunnel_cmdline(
            gpclient_args(&portal).join("\0").as_bytes()
        ));
        assert_eq!(
            gpauth_args(&portal),
            vec![
                "vpn.example.com",
                "--browser",
                "--client-version=6.2.4-49",
                "--certificate=/certs/client.pem",
                "--sslkey=/certs/client.key",
                "--ignore-tls-errors",
            ]
        );
    }

    #[test]
    fn custom_hip_script_runs_as_the_invoking_user() {
        let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
        direct.options.hip = true;
        direct.options.hip_script = "/opt/hip/report.sh".to_string();
        let args = gpclient_connect_args_for(&direct, Some("alice".to_string()));
        assert_eq!(
            args,
            vec![
                "connect",
                "--hip=/opt/hip/report.sh",
                "--hip-user=alice",
                "--cookie-on-stdin",
                "--as-gateway",
                "gw.example.com",
                "--browser",
            ]
        );
        let args = gpclient_connect_args_for(&direct, Some("root".to_string()));
        assert!(!args.iter().any(|arg| arg.starts_with("--hip-user")));
        // A HIP script path without HIP enabled is ignored.
        direct.options.hip = false;
        assert!(!gpclient_connect_args_for(&direct, None)
            .iter()
            .any(|arg| arg.starts_with("--hip")));
    }

    #[test]
    fn pkcs12_certificate_maps_without_a_key_and_defaults_add_nothing() {
        let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
        let plain = gpclient_connect_args_for(&portal, None);
        portal.options.certificate = "/certs/me.p12".to_string();
        let mut expected = plain.clone();
        expected.insert(
            expected.len() - 1,
            "--certificate=/certs/me.p12".to_string(),
        );
        assert_eq!(gpclient_connect_args_for(&portal, None), expected);
        assert!(!gpclient_connect_args_for(&portal, None)
            .iter()
            .any(|arg| arg.contains("key")));
    }

    #[test]
    fn parses_gateways_from_the_gpclient_log() {
        let log = "\
[2026-12-15T15:19:30Z INFO  gpapi::portal::config] Found 3 gateways in portal config
[2026-12-15T15:19:30Z INFO  gpclient::connect] Auto-gateway mode: trying 3 gateway(s) in priority order
[2026-12-15T15:19:30Z INFO  gpclient::connect] Auto-gateway: attempting gateway VPN East (gw1.example.com)
[2026-12-15T15:19:31Z WARN  gpclient::connect] Gateway login failed
[2026-12-15T15:19:31Z INFO  gpclient::connect] Auto-gateway: attempting gateway VPN (West) (gw2.example.com)
[2026-12-15T15:19:32Z INFO  gpclient::connect] Connecting to the selected gateway: VPN East (gw1.example.com)
[2026-12-15T15:19:33Z INFO  gpclient::connect] Connecting to the only available gateway: gw3.example.com
[2026-12-15T15:19:33Z INFO  gpclient::connect] Connecting to the only available gateway: not a host name
";
        let parsed = parse_gateway_log(log);
        assert_eq!(parsed.portal_count, Some(3));
        assert_eq!(
            parsed.gateways,
            vec![
                KnownGateway {
                    name: "VPN East".to_string(),
                    address: "gw1.example.com".to_string(),
                },
                KnownGateway {
                    name: "VPN (West)".to_string(),
                    address: "gw2.example.com".to_string(),
                },
                KnownGateway {
                    name: String::new(),
                    address: "gw3.example.com".to_string(),
                },
            ]
        );
        assert_eq!(
            parsed.current.as_ref().map(KnownGateway::label).as_deref(),
            Some("gw3.example.com")
        );
        assert_eq!(parse_gateway_log("no gateways here"), GatewayLog::default());
    }

    #[test]
    fn recognizes_only_connect_subcommand_in_gpclient_cmdline() {
        assert!(is_gpclient_tunnel_cmdline(b"gpclient\0connect\0"));
        assert!(is_gpclient_tunnel_cmdline(
            b"/usr/bin/gpclient\0connect\0--portal\0vpn.example.com\0"
        ));
        assert!(is_gpclient_tunnel_cmdline(
            b"/usr/bin/gpclient\0--fix-openssl\0--ignore-tls-errors\0-v\0-vv\0-vvv\0-q\0-qq\0--lock-file=/tmp/gp.lock\0--log-format=json\0--lock-file\0/tmp/gp2.lock\0--log-format\0text\0connect\0"
        ));
        assert!(is_gpclient_tunnel_cmdline(
            b"/usr/bin/gpclient\x00--background-worker-fd\x003\x00connect\x00--background\x00vpn.example.com\x00"
        ));
        assert!(is_gpclient_tunnel_cmdline(
            b"/usr/bin/gpclient\0--background-worker-fd=3\0connect\0--background\0vpn.example.com\0"
        ));

        assert!(!is_gpclient_tunnel_cmdline(b""));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--lock-file\0"));
        assert!(!is_gpclient_tunnel_cmdline(
            b"gpclient\0--lock-file\0connect\0"
        ));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0launch-gui\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-vv\0launch-gui\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0disconnect\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0hip\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0diagnostics\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0help\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0help\0connect\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-h\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--help\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-V\0"));
        assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--version\0"));
    }

    #[test]
    fn rejects_gpauth_failure_payloads() {
        assert_eq!(
            gpauth_failure(r#"{"failure":"No such file or directory"}"#).as_deref(),
            Some("gpauth failed: No such file or directory")
        );
        assert!(gpauth_failure(r#"{"success":{"username":"user"}}"#).is_none());
        assert!(gpauth_failure("plain-cookie").is_none());
    }

    #[test]
    fn parses_tun_addresses_fallback_helper() {
        assert_eq!(
            parse_tun_ip("tun0             UP             10.8.0.2/24\n").as_deref(),
            Some("10.8.0.2")
        );
        assert_eq!(
            parse_tun_ip(
                "eth0 UP 192.168.1.20/24\nwg0 UNKNOWN 10.9.0.1/24\ntun12 UP 172.16.0.5/16\n"
            )
            .as_deref(),
            Some("172.16.0.5")
        );
        assert_eq!(
            parse_tun_ip("lo UNKNOWN 127.0.0.1/8\nwg0 UNKNOWN 10.9.0.1/24\n"),
            None
        );
        assert_eq!(parse_tun_ip("tunnel0 UP 10.8.0.2/24\n"), None);
    }

    #[test]
    fn snapshot_requires_verified_process_before_using_tun_ip() {
        let dir = TempDir::new("gpclient-snapshot-verified");
        let lock = lock_file(&dir, "gpclient.lock", 4242);
        let processes = verified_inspector(
            4242,
            98765,
            &["/usr/bin/gpclient", "connect", "--cookie-on-stdin", "vpn"],
        );
        let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(network),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connected");
        assert_eq!(snapshot.details.ip, "10.8.0.2");
        assert_eq!(snapshot.details.protocol, "SSL");
        assert!(snapshot.error.is_none());
        assert_eq!(
            snapshot.tunnel_process,
            Some(ProcessIdentity {
                pid: 4242,
                start_ticks: 98765
            })
        );
    }

    #[test]
    fn snapshot_ignores_unrelated_tun_ip_when_the_lock_pid_is_reused() {
        let dir = TempDir::new("gpclient-snapshot-reused");
        let lock = lock_file(&dir, "gpclient.lock", std::process::id());
        let processes = FakeProcessInspector::new(1000).with_process(
            fake_process(
                std::process::id(),
                "unrelated",
                1000,
                ProcessState::Sleeping,
                &["unrelated"],
            ),
            1,
        );
        let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(network),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
        assert!(snapshot.tunnel_process.is_none());
    }

    #[test]
    fn snapshot_surfaces_tunnel_address_probe_failure_instead_of_guessing() {
        let dir = TempDir::new("gpclient-snapshot-ip-error");
        let lock = lock_file(&dir, "gpclient.lock", 4242);
        let processes = verified_inspector(4242, 7, &["gpclient", "connect"]);
        let network = FakeNetworkProbe::from_result(Err(NetworkError::Io {
            operation: "getifaddrs",
            raw_os_error: Some(libc::EIO),
            detail: "timed out".to_string(),
        }));
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(network),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Unknown");
        assert!(snapshot
            .error
            .as_deref()
            .is_some_and(|error| error.contains("tunnel address probe failed")
                && error.contains("getifaddrs")
                && error.contains("timed out")));
        assert!(snapshot.details.ip.is_empty());
    }

    #[test]
    fn snapshot_surfaces_process_probe_failure_when_lock_is_missing() {
        let dir = TempDir::new("gpclient-snapshot-proc-error");
        let missing_lock = dir.join("missing.lock");
        let processes = FakeProcessInspector::new(1000).with_scan_error(ProcessError::Io {
            pid: None,
            path: PathBuf::from("/proc"),
            detail: "timed out".to_string(),
        });
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![missing_lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Unknown");
        assert!(snapshot.error.as_deref().is_some_and(|error| error
            .contains("process inspection failed")
            && error.contains("timed out")));
    }

    #[test]
    fn snapshot_without_process_or_tun_is_disconnected() {
        let dir = TempDir::new("gpclient-snapshot-none");
        let missing_lock = dir.join("missing.lock");
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![missing_lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
    }

    #[test]
    fn snapshot_ignores_launch_gui_and_accepts_background_worker_connect() {
        let dir = TempDir::new("gpclient-snapshot-subcommands");
        let launch_lock = dir.join("launch.lock");
        let launch_processes = verified_inspector(5001, 1, &["/usr/bin/gpclient", "launch-gui"]);
        let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(launch_processes),
            Arc::new(network),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![launch_lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
        assert!(snapshot.tunnel_process.is_none());

        let bg_lock = dir.join("bg.lock");
        let bg_processes = verified_inspector(
            5002,
            2,
            &[
                "/usr/bin/gpclient",
                "--background-worker-fd",
                "3",
                "connect",
                "--background",
                "vpn.example.com",
            ],
        );
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(bg_processes),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![bg_lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connecting");
        assert_eq!(
            snapshot.tunnel_process.map(|identity| identity.pid),
            Some(5002)
        );
    }

    #[test]
    fn snapshot_filters_other_uid_and_zombie_but_allows_root() {
        let dir = TempDir::new("gpclient-snapshot-uid");
        let other_lock = dir.join("other.lock");
        let other = FakeProcessInspector::new(1000).with_process(
            fake_process(
                6001,
                "gpclient",
                1001,
                ProcessState::Sleeping,
                &["gpclient", "connect"],
            ),
            1,
        );
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(other),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![other_lock.clone()]);
        assert_eq!(backend.snapshot().status, "Disconnected");

        let zombie = FakeProcessInspector::new(1000).with_process(
            fake_process(
                6002,
                "gpclient",
                1000,
                ProcessState::Zombie,
                &["gpclient", "connect"],
            ),
            1,
        );
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(zombie),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![other_lock.clone()]);
        assert_eq!(backend.snapshot().status, "Disconnected");

        let root = FakeProcessInspector::new(1000).with_process(
            fake_process(
                6003,
                "gpclient",
                0,
                ProcessState::Sleeping,
                &["gpclient", "connect"],
            ),
            77,
        );
        let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 3));
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(root),
            Arc::new(network),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![other_lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connected");
        assert_eq!(snapshot.details.ip, "10.8.0.3");
        assert_eq!(
            snapshot.tunnel_process,
            Some(ProcessIdentity {
                pid: 6003,
                start_ticks: 77
            })
        );
    }

    #[test]
    fn snapshot_falls_back_across_lock_candidates_and_unreadable_lock() {
        let dir = TempDir::new("gpclient-lock-candidates");
        let missing = dir.join("missing.lock");
        let stale = lock_file(&dir, "stale.lock", 999);
        let valid = lock_file(&dir, "valid.lock", 4242);
        let processes = verified_inspector(4242, 55, &["gpclient", "connect"]);
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![missing, stale, valid]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connecting");
        assert_eq!(
            snapshot.tunnel_process.map(|identity| identity.pid),
            Some(4242)
        );

        // A lock path that cannot be read as a file (a directory here) falls
        // back to native process inspection instead of failing the probe.
        let unreadable = dir.mkdir("unreadable.lock");
        let processes = verified_inspector(4243, 66, &["gpclient", "connect"]);
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![unreadable.clone()]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connecting");
        assert_eq!(
            snapshot.tunnel_process.map(|identity| identity.pid),
            Some(4243)
        );

        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![unreadable]);
        assert_eq!(backend.snapshot().status, "Disconnected");
    }

    #[test]
    fn snapshot_identity_falls_back_to_zero_ticks_for_scripted_inspectors() {
        let dir = TempDir::new("gpclient-identity-fallback");
        let lock = lock_file(&dir, "gpclient.lock", 2_147_000_001);
        let processes = FakeProcessInspector::new(1000)
            .with_process(
                fake_process(
                    2_147_000_001,
                    "gpclient",
                    1000,
                    ProcessState::Sleeping,
                    &["gpclient", "connect"],
                ),
                123,
            )
            .without_start_ticks();
        let backend = GpclientBackend::new(snapshot_platform(
            &dir,
            Arc::new(processes),
            Arc::new(FakeNetworkProbe::none()),
            EnvSnapshot::new(),
        ))
        .with_lock_candidates(vec![lock]);
        let snapshot = backend.snapshot();
        assert_eq!(snapshot.status, "Connecting");
        assert_eq!(
            snapshot.tunnel_process,
            Some(ProcessIdentity {
                pid: 2_147_000_001,
                start_ticks: 0
            })
        );
    }

    #[test]
    fn gpclient_auth_success_runs_gpauth_and_probes_sudo_ready() {
        let dir = TempDir::new("gpclient-auth-ok");
        dir.write_script(
            "gpauth",
            "printf 'cookie-value\\n'; printf 'log line\\n' >&2",
        );
        let gpclient_path = write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let privileges = Arc::new(
            FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
                .with_probe_ready(false),
        );
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges.clone(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        let control = Arc::new(AuthControl::new());
        let result = backend
            .gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                control.clone(),
            )
            .expect("auth result");
        assert_eq!(result.cookie, "cookie-value");
        assert_eq!(result.logs, vec!["log line"]);
        assert!(!result.sudo_ready);
        assert_eq!(control.pid(), 0);
        assert_eq!(
            privileges.calls(),
            vec![PrivilegeCall::ProbeReady {
                program: gpclient_path,
                args: vec!["connect".to_string(), "--help".to_string()],
            }]
        );
    }

    #[test]
    fn sudo_probe_args_match_connect_shape() {
        assert_eq!(sudo_probe_args(false), ["connect", "--help"]);
        assert_eq!(
            sudo_probe_args(true),
            ["--ignore-tls-errors", "connect", "--help"]
        );
    }

    #[test]
    fn gpclient_auth_rejects_failure_payloads_and_reports_exit_errors() {
        let setup = |name: &str, body: &str| {
            let dir = TempDir::new(name);
            dir.write_script("gpauth", body);
            write_fake_executable(dir.path(), "gpclient");
            let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
            let platform = platform_with(
                EnvSnapshot::new(),
                Arc::new(locator_for(dir.path())),
                commands,
                Arc::new(FakeProcessInspector::new(1000)),
                Arc::new(FakeNetworkProbe::none()),
                Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
                Arc::new(FakeServiceManager::new()),
            );
            (dir, GpclientBackend::new(platform))
        };

        let (_dir, backend) = setup(
            "gpclient-auth-json",
            "printf '{\"failure\":\"No such file or directory\"}'",
        );
        let error = backend
            .gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                Arc::new(AuthControl::new()),
            )
            .unwrap_err();
        assert_eq!(error.message(), "gpauth failed: No such file or directory");

        let (_dir, backend) = setup("gpclient-auth-stderr", "printf 'bad auth' >&2; exit 2");
        let error = backend
            .gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                Arc::new(AuthControl::new()),
            )
            .unwrap_err();
        assert_eq!(error.message(), "bad auth");

        let (_dir, backend) = setup("gpclient-auth-empty", "exit 2");
        let error = backend
            .gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                Arc::new(AuthControl::new()),
            )
            .unwrap_err();
        assert!(error.message().contains("gpauth failed (exit"));
    }

    #[test]
    fn gpclient_auth_cancellation_terminates_and_reaps_child() {
        let dir = TempDir::new("gpclient-auth-cancel");
        let pid_file = dir.join("pid");
        let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
        dir.write_script("gpauth", &script);
        write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = Arc::new(GpclientBackend::new(platform));
        let control = Arc::new(AuthControl::new());
        let worker = {
            let backend = Arc::clone(&backend);
            let control = Arc::clone(&control);
            std::thread::spawn(move || {
                backend.gpclient_auth(
                    &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                    control,
                )
            })
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pid_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(50));
        control.cancel();
        let result = worker.join().expect("auth worker");
        let error = result.expect_err("cancelled auth should fail");
        assert_eq!(error, BackendError::Cancelled);
        assert_eq!(error.to_string(), AUTH_CANCELLED);
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("pid file")
            .trim()
            .parse()
            .expect("pid");
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
        assert_eq!(control.pid(), 0);
    }

    fn start_fixture(
        dir: &TempDir,
        env: EnvSnapshot,
        sudo_body: &str,
    ) -> (GpclientBackend, PathBuf) {
        let gpclient_path = write_fake_executable(dir.path(), "gpclient");
        let sudo_path = dir.write_script("sudo", sudo_body);
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let privileges: Arc<dyn PrivilegeBroker> =
            Arc::new(SudoPrivilegeBroker::new(commands.clone(), sudo_path));
        let platform = platform_with(
            env,
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges,
            Arc::new(FakeServiceManager::new()),
        );
        (GpclientBackend::new(platform), gpclient_path)
    }

    #[test]
    fn gpclient_start_reports_immediate_sudo_exit_as_password_required() {
        let dir = TempDir::new("gpclient-start-sudo-exit");
        let marker = dir.join("sudo-args");
        let script = format!(
            "echo \"$*\" >> '{}'\ncase \"$*\" in\n  *--help*) echo 'sudo: a password is required' >&2; exit 1 ;;\nesac\necho 'sudo: a password is required' >&2\nexit 1",
            marker.display()
        );
        let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
        let (backend, gpclient_path) = start_fixture(&dir, env, &script);
        match backend
            .gpclient_start(
                "cookie-value",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .expect("early exit result")
        {
            GpclientStart::EarlyExit(exit) => {
                assert!(!exit.status.success());
                assert!(exit.needs_sudo);
                assert!(exit
                    .log
                    .iter()
                    .any(|line| line.contains("password is required")));
            }
            GpclientStart::Running(child) => {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
                panic!("sudo exited immediately but was reported as a running tunnel");
            }
        }
        let invoked = std::fs::read_to_string(&marker).unwrap_or_default();
        assert!(invoked.lines().any(|line| line.starts_with("-n ")
            && line.contains(&gpclient_path.display().to_string())
            && line.contains("connect --cookie-on-stdin")));
        let log_path = dir.join("cache/gp-tui/gpclient.log");
        let mode = std::fs::metadata(&log_path)
            .expect("log metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn gpclient_start_distinguishes_real_early_failure_from_sudo_password() {
        let dir = TempDir::new("gpclient-start-real-failure");
        let script = "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\necho 'gpclient: cookie rejected' >&2\nexit 2";
        let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
        let (backend, _) = start_fixture(&dir, env, script);
        match backend
            .gpclient_start(
                "cookie-value",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .expect("early exit result")
        {
            GpclientStart::EarlyExit(exit) => {
                assert_eq!(exit.status.code(), Some(2));
                assert!(!exit.needs_sudo);
                assert!(exit.log.iter().any(|line| line.contains("cookie rejected")));
            }
            GpclientStart::Running(child) => {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
                panic!("failing gpclient was reported as a running tunnel");
            }
        }
    }

    #[test]
    fn gpclient_start_returns_child_that_survives_grace_period() {
        let dir = TempDir::new("gpclient-start-running");
        let script = "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\nexec sleep 30";
        let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
        let (backend, _) = start_fixture(&dir, env, script);
        match backend
            .gpclient_start(
                "cookie-value",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .expect("start result")
        {
            GpclientStart::Running(child) => {
                let pid = child.pid();
                {
                    let mut guard = ChildGuard::new_group(child);
                    let _ = guard.terminate();
                }
                assert!(!Path::new(&format!("/proc/{pid}")).exists());
            }
            GpclientStart::EarlyExit(exit) => {
                panic!("live tunnel reported as early exit: {exit:?}")
            }
        }
    }

    #[test]
    fn gpclient_start_reports_missing_cache_directory() {
        let dir = TempDir::new("gpclient-start-no-cache");
        write_fake_executable(dir.path(), "gpclient");
        dir.write_script("sudo", "exit 0");
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let privileges: Arc<dyn PrivilegeBroker> =
            Arc::new(SudoPrivilegeBroker::new(commands.clone(), dir.join("sudo")));
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges,
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        let error = backend
            .gpclient_start(
                "cookie",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .unwrap_err();
        assert!(matches!(error, BackendError::Unavailable { .. }));
        assert_eq!(error.message(), "cannot determine cache directory");
    }

    #[test]
    fn early_start_exit_kills_surviving_process_group_members() {
        let pid_file =
            std::env::temp_dir().join(format!("gp-tui-early-exit-member-{}", std::process::id()));
        let _ = std::fs::remove_file(&pid_file);
        let script = format!(
            "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 17",
            pid_file.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn early-exit test process");
        let mut guard = ChildGuard::new_group(managed_std_child(child, true));
        let member_pid = loop {
            if let Ok(value) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = value.trim().parse::<u32>() {
                    break pid;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        };

        let status = wait_for_early_exit(&mut guard, Duration::from_secs(2))
            .expect("leader should exit during startup grace");
        assert_eq!(status.code(), Some(17));
        let mut stopped = false;
        for _ in 0..100 {
            let state = std::fs::read_to_string(format!("/proc/{member_pid}/stat"))
                .ok()
                .and_then(|stat| {
                    stat.rsplit_once(')')
                        .and_then(|(_, rest)| rest.trim_start().chars().next())
                });
            if !matches!(state, Some('R' | 'S' | 'D' | 'T')) {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(stopped, "early-exit helper is still running");
        let _ = std::fs::remove_file(pid_file);
    }

    fn disconnect_platform(
        dir: &TempDir,
        processes: FakeProcessInspector,
        privileges: Arc<FakePrivilegeBroker>,
    ) -> (Arc<Platform>, PathBuf) {
        let gpclient = write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(processes),
            Arc::new(FakeNetworkProbe::none()),
            privileges,
            Arc::new(FakeServiceManager::new()),
        );
        (platform, gpclient)
    }

    fn sudo_fake_with_run(
        result: Result<CommandOutput, PrivilegeError>,
    ) -> Arc<FakePrivilegeBroker> {
        Arc::new(
            FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
                .with_run_result(result),
        )
    }

    #[test]
    fn gpclient_disconnect_refuses_connecting_process_without_lock_file() {
        let dir = TempDir::new("gpclient-disconnect-no-lock");
        let privileges = Arc::new(
            FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
                .with_run_result(Ok(ok_output())),
        );
        let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
        let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
        let missing = dir.join("missing.lock");
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing.clone()]);
        let error = backend.gpclient_disconnect().unwrap_err();
        assert!(error.message().contains("without a valid lock file"));
        assert!(error.message().contains(&missing.display().to_string()));
        assert!(privileges.calls().is_empty());
    }

    #[test]
    fn gpclient_disconnect_is_noop_when_no_tunnel_is_running() {
        let dir = TempDir::new("gpclient-disconnect-noop");
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let (platform, _) = disconnect_platform(
            &dir,
            FakeProcessInspector::new(1000),
            Arc::clone(&privileges),
        );
        let backend =
            GpclientBackend::new(platform).with_lock_candidates(vec![dir.join("missing.lock")]);
        backend
            .gpclient_disconnect()
            .expect("nothing to disconnect");
        assert!(privileges.calls().is_empty());
    }

    #[test]
    fn gpclient_disconnect_uses_privilege_broker_when_lock_verifies_tunnel() {
        let dir = TempDir::new("gpclient-disconnect-lock");
        let lock = lock_file(&dir, "gpclient.lock", 4242);
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
        let (platform, gpclient) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
        backend
            .gpclient_disconnect()
            .expect("verified lock disconnects");
        assert_eq!(
            privileges.calls(),
            vec![PrivilegeCall::RunPrivileged {
                timeout: Duration::from_secs(30),
                program: gpclient,
                args: vec!["disconnect".to_string()],
            }]
        );
    }

    #[test]
    fn gpclient_disconnect_falls_back_across_lock_candidates() {
        let dir = TempDir::new("gpclient-disconnect-candidates");
        let missing = dir.join("missing.lock");
        let valid = lock_file(&dir, "valid.lock", 4242);
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
        let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing, valid]);
        backend
            .gpclient_disconnect()
            .expect("second candidate verifies");
        assert_eq!(privileges.calls().len(), 1);
    }

    #[test]
    fn gpclient_disconnect_classifies_credentials_timeout_and_failure() {
        let dir = TempDir::new("gpclient-disconnect-errors");
        let lock = lock_file(&dir, "gpclient.lock", 4242);
        let privileges = Arc::new(
            FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
                .with_run_result(Err(PrivilegeError::CredentialsRequired {
                    message: "sudo: a password is required".to_string(),
                }))
                .with_run_result(Err(PrivilegeError::Timeout {
                    message: "sudo command timed out after 30s".to_string(),
                }))
                .with_run_result(Err(PrivilegeError::Failed {
                    message: "sudo failed (exit status: 1)".to_string(),
                    exit_code: Some(1),
                })),
        );
        let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
        let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock.clone()]);

        let error = backend.gpclient_disconnect().unwrap_err();
        assert!(matches!(error, BackendError::CredentialsRequired { .. }));
        assert_eq!(error.message(), "sudo: a password is required");

        let error = backend.gpclient_disconnect().unwrap_err();
        assert!(matches!(error, BackendError::Timeout { .. }));
        assert_eq!(error.message(), "gpclient disconnect timed out after 30s");

        let error = backend.gpclient_disconnect().unwrap_err();
        assert!(matches!(error, BackendError::Failed { .. }));
        assert_eq!(
            error.message(),
            "sudo gpclient disconnect failed (exit status: 1)"
        );
    }

    #[test]
    fn gpclient_disconnect_refuses_unknown_lock_pid_and_proceeds_on_unreadable_lock() {
        let dir = TempDir::new("gpclient-disconnect-unknown");
        let lock = lock_file(&dir, "gpclient.lock", 4242);
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let processes = FakeProcessInspector::new(1000).with_inspect_error(
            4242,
            ProcessError::PermissionDenied {
                pid: Some(4242),
                path: PathBuf::from("/proc/4242/comm"),
                detail: "denied".to_string(),
            },
        );
        let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
        let error = backend.gpclient_disconnect().unwrap_err();
        assert!(error
            .message()
            .contains("cannot verify gpclient state before disconnect"));
        assert!(privileges.calls().is_empty());

        // A root-only lock file is handed to sudo, which can read it itself.
        let dir = TempDir::new("gpclient-disconnect-unreadable");
        let unreadable = dir.write_file("gpclient.lock", b"4242:1234\n", 0o000);
        if std::fs::read_to_string(&unreadable).is_err() {
            let privileges = sudo_fake_with_run(Ok(ok_output()));
            let (platform, _) = disconnect_platform(
                &dir,
                FakeProcessInspector::new(1000),
                Arc::clone(&privileges),
            );
            let backend = GpclientBackend::new(platform).with_lock_candidates(vec![unreadable]);
            backend
                .gpclient_disconnect()
                .expect("unreadable lock should still invoke sudo");
            assert_eq!(privileges.calls().len(), 1);
        }
    }

    #[test]
    fn sudo_authenticate_and_ready_delegate_to_platform_privilege_broker() {
        let dir = TempDir::new("gpclient-sudo");
        let gpclient_path = write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let privileges = Arc::new(
            FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
                .with_probe_ready(true)
                .with_authenticate_result(Ok(()))
                .with_authenticate_result(Err(PrivilegeError::Failed {
                    message: "Sorry, try again.".to_string(),
                    exit_code: Some(1),
                })),
        );
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges.clone(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        assert!(backend.sudo_connect_ready());
        backend.sudo_authenticate(b"secret").expect("first auth ok");
        let error = backend.sudo_authenticate(b"wrong").unwrap_err();
        assert!(matches!(error, BackendError::Failed { .. }));
        assert_eq!(error.message(), "Sorry, try again.");
        assert_eq!(
            privileges.calls(),
            vec![
                PrivilegeCall::ProbeReady {
                    program: gpclient_path.clone(),
                    args: vec!["connect".to_string(), "--help".to_string()],
                },
                PrivilegeCall::Authenticate { password_len: 6 },
                PrivilegeCall::Authenticate { password_len: 5 },
            ]
        );

        // Missing gpclient never probes.
        let empty = TempDir::new("gpclient-sudo-missing");
        let privileges = Arc::new(FakePrivilegeBroker::new(
            PrivilegeKind::Sudo,
            Some(PathBuf::from("/usr/bin/sudo")),
        ));
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(empty.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges.clone(),
            Arc::new(FakeServiceManager::new()),
        );
        assert!(!GpclientBackend::new(platform).sudo_connect_ready());
        assert!(privileges.calls().is_empty());
    }

    #[test]
    fn describe_uses_resolved_tools_and_privilege_broker() {
        let dir = TempDir::new("gpclient-describe");
        let gpclient_path = write_fake_executable(dir.path(), "gpclient");
        let gpauth_path = write_fake_executable(dir.path(), "gpauth");
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let privileges = Arc::new(FakePrivilegeBroker::new(
            PrivilegeKind::Sudo,
            Some(PathBuf::from("/usr/bin/sudo")),
        ));
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            privileges.clone(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
        let described = backend.describe_gpclient(&direct);
        assert!(described.starts_with(&format!("sudo -n {}", gpclient_path.display())));
        assert!(described.contains("connect --cookie-on-stdin --as-gateway"));
        assert!(described.contains("vpn.iscte-iul.pt"));
        assert_eq!(
            privileges.calls(),
            vec![PrivilegeCall::Describe {
                program: gpclient_path,
                args: gpclient_connect_args(&direct),
            }]
        );

        let described_auth = backend.describe_gpauth(&direct);
        assert_eq!(
            described_auth,
            format!(
                "{} vpn.iscte-iul.pt --browser --gateway --os Windows",
                gpauth_path.display()
            )
        );
        assert!(!described_auth.contains("sudo"));
    }

    #[test]
    fn log_path_and_tail_use_platform_paths() {
        let dir = TempDir::new("gpclient-log");
        let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let platform = platform_with(
            env,
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        let expected = dir.join("cache/gp-tui/gpclient.log");
        assert_eq!(backend.gpclient_log_path(), Some(expected.clone()));
        assert!(backend
            .gpclient_log_tail(2)
            .unwrap_err()
            .message()
            .contains("reading"));
        std::fs::create_dir_all(expected.parent().unwrap()).unwrap();
        std::fs::write(&expected, "a\nb\nc\n").unwrap();
        assert_eq!(backend.gpclient_log_tail(2).unwrap(), vec!["b", "c"]);
        assert_eq!(backend.gpclient_log_tail(10).unwrap(), vec!["a", "b", "c"]);

        let commands: Arc<dyn CommandRunner> = unused_runner();
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform);
        assert_eq!(backend.gpclient_log_path(), None);
        assert_eq!(
            backend.gpclient_log_tail(1).unwrap_err().message(),
            "cannot determine cache directory"
        );
    }

    #[test]
    fn vpn_backend_trait_delegates_to_gpclient_backend() {
        let dir = TempDir::new("gpclient-trait");
        let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
        let commands: Arc<dyn CommandRunner> = unused_runner();
        let platform = platform_with(
            env,
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![]);
        let trait_backend: &dyn VpnBackend = &backend;
        assert_eq!(trait_backend.kind(), Backend::Gpclient);
        assert!(trait_backend.gpclient_disconnect().is_ok());
        assert!(trait_backend.gpclient_log_path().is_some());
    }
}
