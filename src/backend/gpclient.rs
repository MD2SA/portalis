//! gpclient/gpauth backend backed by the platform adapters.

use crate::backend::{
    clean_output, lines, plain_command, run_controlled_child, AuthResult, Backend, BackendError,
    ControlledError, GpclientEarlyExit, GpclientStart, Snapshot, VpnBackend,
};
use crate::config::{
    AuthBrowser, AuthMethod, ClientOs, ConnectMode, ConnectTarget, ConnectionOptions, CscMode,
    KnownGateway,
};
use crate::connection::{process_identity, AuthControl, ChildGuard, ProcessIdentity};
use crate::helper::{
    encode_hex, find_pkexec, helper_available_for, ConnectRequest, HelperChild, HELPER_PATH,
    MAX_PAYLOAD_BYTES,
};
use crate::options::expand_home;
use crate::platform::{
    CommandError, CommandSpec, ManagedChild, Platform, PrivilegeError, ProcessError, ProcessInfo,
    SpawnOptions, SpawnSpec, SpawnStdio, StdioConfig, ToolId,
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
const GATEWAY_LOG_LINES: usize = 400;
const GPCLIENT_START_GRACE: Duration = Duration::from_millis(500);
const SESSION_LOG_SCAN_LINES: usize = 2000;

/// Linux gpclient/gpauth backend.
pub struct GpclientBackend {
    platform: Arc<Platform>,
    lock_candidates: Option<Vec<PathBuf>>,
    helper_path: Option<PathBuf>,
}

impl GpclientBackend {
    pub fn new(platform: Arc<Platform>) -> Self {
        let helper_path = helper_available_for(&platform.env, &*platform.tools)
            .then(|| PathBuf::from(HELPER_PATH));
        Self {
            platform,
            lock_candidates: None,
            helper_path,
        }
    }

    pub fn platform(&self) -> &Platform {
        &self.platform
    }

    /// Override the lock candidate list for tests/embedding.
    pub fn with_lock_candidates(mut self, candidates: Vec<PathBuf>) -> Self {
        self.lock_candidates = Some(candidates);
        self
    }

    /// Force the installed helper path (tests/embedding) instead of auto-detection.
    pub fn with_helper_path(mut self, helper: impl Into<PathBuf>) -> Self {
        self.helper_path = Some(helper.into());
        self
    }

    /// Path of the root helper when helper mode is active.
    pub fn helper_path(&self) -> Option<&Path> {
        self.helper_path.as_deref()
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

    /// Human-readable elevated gpclient command using the resolved helper and absolute gpclient path.
    pub fn describe_gpclient(&self, target: &ConnectTarget) -> String {
        if let Some(helper) = &self.helper_path {
            let mut text = format!("pkexec {} connect (gpclient", helper.display());
            for arg in gpclient_connect_args(target) {
                text.push(' ');
                text.push_str(&arg);
            }
            text.push(')');
            return text;
        }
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
        let sudo_ready = self.sudo_connect_ready_for(&target.options);
        if !sudo_ready && (!top_level_flags(&target.options).is_empty()) {
            let flags = top_level_flags(&target.options).join(" ");
            logs.push(format!(
                "passwordless sudo not available for `gpclient {flags} connect`; \
                 a sudoers rule must allow `gpclient {flags} connect *`"
            ));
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
        self.sudo_connect_ready_for(&ConnectionOptions::default())
    }

    /// Probe sudo with the same argv shape the real connect will use.
    pub fn sudo_connect_ready_for(&self, options: &ConnectionOptions) -> bool {
        if self.helper_path.is_some() {
            // The polkit helper prompts through pkexec itself; no password is cached.
            return true;
        }
        let Ok(binary) = self.resolve_gpclient() else {
            return false;
        };
        let args = sudo_probe_args(options);
        self.platform.privileges.probe_ready(&binary, &args)
    }

    fn resolve_pkexec(&self) -> Result<PathBuf, BackendError> {
        find_pkexec(&self.platform.env, &*self.platform.tools)
            .ok_or_else(|| BackendError::unavailable("cannot find pkexec for portalis-helper"))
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

        let options = SpawnOptions::new()
            .process_group(true)
            .stdin(SpawnStdio::Piped)
            .stdout(SpawnStdio::File(log))
            .stderr(SpawnStdio::File(log_err))
            .env("LC_ALL", "C");
        let helper_mode = self.helper_path.is_some();
        let (managed, write_error): (Box<dyn ManagedChild>, Option<std::io::Error>) = if let Some(
            helper,
        ) =
            self.helper_path.clone()
        {
            if cookie.bytes().any(|byte| matches!(byte, b'\n' | b'\r' | 0)) {
                return Err(BackendError::failed(
                    "The credential contains a newline or NUL byte, which portalis-helper does not allow.",
                ));
            }
            if cookie.len() > MAX_PAYLOAD_BYTES {
                return Err(BackendError::failed(format!(
                        "credential is too large for portalis-helper ({} bytes, maximum {MAX_PAYLOAD_BYTES})",
                        cookie.len()
                    )));
            }
            let mut request_target = target.clone();
            expand_target_paths(&mut request_target.options);
            let pkexec = self.resolve_pkexec()?;
            let spec = SpawnSpec::from_parts(
                &pkexec,
                [helper.into_os_string(), "connect".into()],
                options,
            );
            let spawned = self.platform.commands.spawn(&spec).map_err(|error| {
                BackendError::failed(format!("failed to run portalis-helper: {error}"))
            })?;
            let mut child = HelperChild::new(spawned);
            let mut request = ConnectRequest {
                target: request_target,
                payload_hex: encode_hex(cookie.as_bytes()),
            };
            let result = serde_json::to_vec(&request);
            let mut hex_bytes = std::mem::take(&mut request.payload_hex).into_bytes();
            hex_bytes.fill(0);
            let mut line = match result {
                Ok(mut line) => {
                    line.push(b'\n');
                    line
                }
                Err(error) => {
                    return Err(BackendError::failed(format!(
                        "failed to encode portalis-helper request: {error}"
                    )))
                }
            };
            let error = child.write_initial(&line).err();
            line.fill(0);
            (Box::new(child) as Box<dyn ManagedChild>, error)
        } else {
            let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient")?;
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
            let write_error = if target.options.auth_method == AuthMethod::Password {
                // gpclient reads --passwd-on-stdin as a line, unlike the cookie payload.
                let mut payload = cookie.as_bytes().to_vec();
                payload.push(b'\n');
                let error = managed.write_stdin(&payload).err();
                payload.fill(0);
                error
            } else {
                managed.write_stdin(cookie.as_bytes()).err()
            };
            (managed, write_error)
        };

        let mut guard = ChildGuard::new_group(managed);
        if let Some(status) = wait_for_early_exit(&mut guard, GPCLIENT_START_GRACE) {
            let log = log_tail_from(&log_path, 20);
            if helper_mode {
                match status.code() {
                    Some(126) => {
                        return Err(BackendError::failed("Polkit authorization was dismissed"))
                    }
                    Some(127) => {
                        return Err(BackendError::failed(
                            "Polkit did not authorize the Portalis helper",
                        ))
                    }
                    _ => {}
                }
            }
            // Ask sudo again instead of parsing its (possibly localized)
            // message.
            let needs_sudo = if helper_mode {
                false
            } else {
                !status.success() && !self.sudo_connect_ready_for(&target.options)
            };
            return Ok(GpclientStart::EarlyExit(GpclientEarlyExit {
                status,
                log,
                needs_sudo,
            }));
        }

        if let Some(error) = write_error {
            let _ = guard.terminate();
            let message = if helper_mode {
                format!("failed to pass the cookie to portalis-helper: {error}")
            } else {
                format!("failed to pass the cookie to gpclient: {error}")
            };
            return Err(BackendError::failed(message));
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
                    "gpclient process {} is running without a valid lock file at {}. It may still be connecting",
                    identity.pid, lock_display
                ))),
                RunningProbe::Unknown(error) => Err(BackendError::failed(format!(
                    "cannot verify gpclient state before disconnect: {error}"
                ))),
            };
        }

        if let Some(helper) = self.helper_path.clone() {
            return self.gpclient_disconnect_helper(&helper);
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

    fn gpclient_disconnect_helper(&self, helper: &Path) -> Result<(), BackendError> {
        let pkexec = self.resolve_pkexec()?;
        let spec = CommandSpec::new(&pkexec)
            .arg(helper)
            .arg("disconnect")
            .timeout(DISCONNECT_TIMEOUT)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        let output = self
            .platform
            .commands
            .run(&spec)
            .map_err(|error| match error {
                CommandError::Timeout { .. } => BackendError::timeout(format!(
                    "gpclient disconnect timed out after {}s",
                    DISCONNECT_TIMEOUT.as_secs()
                )),
                other => {
                    BackendError::failed(format!("portalis-helper disconnect failed: {other}"))
                }
            })?;
        if output.status.success() {
            return Ok(());
        }
        match output.status.code() {
            Some(126) => return Err(BackendError::failed("Polkit authorization was dismissed")),
            Some(127) => {
                return Err(BackendError::failed(
                    "Polkit did not authorize the Portalis helper",
                ))
            }
            _ => {}
        }
        let stderr = clean_output(&output.stderr_lossy());
        let message = stderr.trim();
        Err(BackendError::failed(if message.is_empty() {
            format!("portalis-helper disconnect failed ({})", output.status)
        } else {
            message.to_string()
        }))
    }

    pub fn gpclient_log_path(&self) -> Option<PathBuf> {
        self.platform.paths.gpclient_log_file()
    }

    // gpclient 3.x logs the lifetime once the tunnel is up; older versions do not.
    /// Session lifetime from the `VPN session info:` line gpclient 3.x logs once the tunnel is up.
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

    // portalis never persists cookies or passwords (the cookie lives only in memory and on
    // gpclient's stdin), and neither tool uses the desktop keyring.
    /// User-owned sign-in caches of gpauth/gpclient.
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
            "Your browser keeps its own SSO session. Sign out there to force a fresh login."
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

    fn sudo_connect_ready_for(&self, options: &ConnectionOptions) -> bool {
        GpclientBackend::sudo_connect_ready_for(self, options)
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

// gpclient may place global flags before the `connect` subcommand.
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

// Test/diagnostic fallback; runtime probing uses `getifaddrs` through the platform network port.
#[cfg(test)]
pub fn parse_tun_ip(text: &str) -> Option<String> {
    crate::platform::parse_tun_ip(text)
}

// gpauth 2.6 reports auth failures as JSON on stdout and can still exit 0; that payload must not
// reach gpclient as a cookie.
fn gpauth_failure(stdout: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    value
        .get("failure")
        .and_then(|message| message.as_str())
        .map(|message| format!("gpauth failed: {message}"))
}

pub(crate) fn gpauth_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec![target.host.trim().to_string()];
    if target.options.browser == AuthBrowser::Auto {
        args.push("--browser".to_string());
    } else {
        args.push(format!("--browser={}", target.options.browser.as_arg()));
    }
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
    if target.options.fix_openssl {
        args.push("--fix-openssl".to_string());
    }
    args
}

// Values use `--flag=value` so a path can never be parsed as a separate argument or the positional
// server.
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

// Expand `~/` as the invoking user before sending paths to the root helper.
fn expand_target_paths(options: &mut ConnectionOptions) {
    for value in [
        &mut options.certificate,
        &mut options.ssl_key,
        &mut options.hip_script,
        &mut options.vpnc_script,
    ] {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            *value = expand_home(trimmed);
        }
    }
}

// Name of the invoking user, so a custom HIP script is not run as root.
pub fn current_username() -> Option<String> {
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

// Top-level flags must precede `connect`; narrow sudoers rules like `gpclient connect *` do not
// match that command line.
fn top_level_flags(options: &ConnectionOptions) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if options.ignore_tls_errors {
        flags.push("--ignore-tls-errors");
    }
    if options.fix_openssl {
        flags.push("--fix-openssl");
    }
    flags
}

fn sudo_probe_args(options: &ConnectionOptions) -> Vec<String> {
    let mut args: Vec<String> = top_level_flags(options)
        .into_iter()
        .map(str::to_string)
        .collect();
    args.push("connect".to_string());
    args.push("--help".to_string());
    args
}

pub(crate) fn gpclient_connect_args(target: &ConnectTarget) -> Vec<String> {
    gpclient_connect_args_for(target, current_username())
}

pub(crate) fn gpclient_connect_args_for(
    target: &ConnectTarget,
    hip_user: Option<String>,
) -> Vec<String> {
    let options = &target.options;
    let mut args: Vec<String> = top_level_flags(options)
        .into_iter()
        .map(str::to_string)
        .collect();
    args.push("connect".to_string());
    // Validated by `ConnectionOptions::validate`: every entry is a single
    // option token, never a positional or a flag the flow manages.
    args.extend(options.extra_args.iter().cloned());
    if options.hip {
        let script = options.hip_script.trim();
        if script.is_empty() {
            // `--hip` takes an optional value; the bare form must never be
            // followed by the positional server, so it is always
            // followed by the stdin flag.
            args.push("--hip".to_string());
        } else {
            args.push(format!("--hip={}", expand_home(script)));
            if let Some(user) = hip_user.filter(|user| user != "root") {
                args.push(format!("--hip-user={user}"));
            }
        }
    }
    let password_auth = options.auth_method == AuthMethod::Password;
    if password_auth {
        args.push("--passwd-on-stdin".to_string());
    } else {
        args.push("--cookie-on-stdin".to_string());
    }
    match target.mode {
        ConnectMode::Portal => {
            // Gateways that reject the portal auth cookie trigger a second SAML
            // login. Select the same external browser that gpauth used for the
            // portal so that login reuses the browser's SSO session; otherwise
            // gpclient opens its own embedded WebKit window with an empty cookie
            // jar and Okta asks for credentials again.
            if !password_auth {
                args.push(format!("--browser={}", options.browser.as_arg()));
            }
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
    if options.disable_ipv6 {
        args.push("--disable-ipv6".to_string());
    }
    if options.no_xmlpost {
        args.push("--no-xmlpost".to_string());
    }
    let local_hostname = options.local_hostname.trim();
    if !local_hostname.is_empty() {
        args.push(format!("--local-hostname={local_hostname}"));
    }
    let interface = options.interface.trim();
    if !interface.is_empty() {
        args.push(format!("--interface={interface}"));
    }
    let vpnc_script = options.vpnc_script.trim();
    if !vpnc_script.is_empty() {
        args.push(format!("--script={}", expand_home(vpnc_script)));
    }
    if options.csc != CscMode::Auto {
        args.push(format!("--csc={}", options.csc.as_arg()));
    }
    if options.verbose {
        args.push("-v".to_string());
    }
    if !target.username.trim().is_empty() {
        args.push("--user".to_string());
        args.push(target.username.trim().to_string());
    }
    args.push(target.host.trim().to_string());
    if target.mode == ConnectMode::Gateway && !password_auth {
        // `--browser` takes an optional value. Put it after the positional
        // server so clap cannot mistake the gateway host for a browser name.
        if options.browser == AuthBrowser::Auto {
            args.push("--browser".to_string());
        } else {
            args.push(format!("--browser={}", options.browser.as_arg()));
        }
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

// gpclient logs only the count and each gateway it tries, never the full portal list, so the
// result can be partial.
/// Extract the gateway list gpclient (2.x/3.x) logs while it reads the portal config and selects a gateway.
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
mod tests;
