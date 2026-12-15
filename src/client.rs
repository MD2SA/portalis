//! Backend detection, command execution and status parsing.

use crate::config::{ClientOs, ConnectMode, ConnectTarget};
use crate::connection::{process_identity, AuthControl, ChildGuard, ProcessIdentity};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Error used by workers to tell the UI that a cancellation stopped the
/// authentication process, rather than the operation failing on its own.
pub const AUTH_CANCELLED: &str = "authentication cancelled";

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
}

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
    fn not_installed(preference: BackendPreference) -> Self {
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
}

pub fn detect_backend(preference: BackendPreference) -> Backend {
    let official = in_path("globalprotect");
    let gpclient = in_path("gpclient") && in_path("gpauth");

    match preference {
        BackendPreference::Auto if official => Backend::Official,
        BackendPreference::Auto if gpclient => Backend::Gpclient,
        BackendPreference::Official if official => Backend::Official,
        BackendPreference::Gpclient if gpclient => Backend::Gpclient,
        _ => Backend::None,
    }
}

fn in_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                std::fs::metadata(dir.join(name)).is_ok_and(|metadata| {
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                })
            })
        })
        .unwrap_or(false)
}

pub fn snapshot(preference: BackendPreference) -> Snapshot {
    match detect_backend(preference) {
        Backend::Official => official_snapshot(),
        Backend::Gpclient => gpclient_snapshot(),
        Backend::None => Snapshot::not_installed(preference),
    }
}

fn official_snapshot() -> Snapshot {
    let status_text = match run(&["show", "--status"]) {
        Ok(text) => text,
        Err(error) => {
            return Snapshot {
                backend: Backend::Official,
                installed: true,
                status: "Error".to_string(),
                details: Details::default(),
                gpa_active: gpa_active(),
                error: Some(error),
                tunnel_process: None,
            };
        }
    };

    let details = run(&["show", "--details"])
        .map(|text| parse_details(&text))
        .unwrap_or_default();

    Snapshot {
        backend: Backend::Official,
        installed: true,
        status: parse_status(&status_text),
        details,
        gpa_active: gpa_active(),
        error: None,
        tunnel_process: None,
    }
}

/// gpclient's default lock path. We keep the default (rather than a private
/// `--lock-file`) so snapshot inspection, `gpclient disconnect`, and any
/// external CLI share the same view. gpclient creates this file only after the
/// tunnel is established, so cancellation of a still-connecting process uses
/// the owned process tree and disconnect probes the lock before trusting its
/// exit status.
const GPCLIENT_LOCK_PATH: &str = "/var/run/gpclient.lock";
const PROBE_TIMEOUT_SECS: u64 = 5;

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

fn gpclient_snapshot() -> Snapshot {
    gpclient_snapshot_at(Path::new(GPCLIENT_LOCK_PATH))
}

fn gpclient_snapshot_at(lock_path: &Path) -> Snapshot {
    let running = gpclient_running(lock_path);
    let ip = tun_ip();

    let (status, error, ip) = match (&running, &ip) {
        (RunningProbe::Running(_), IpProbe::Found(address)) => {
            (gpclient_status(true, true), None, Some(address.clone()))
        }
        (RunningProbe::Running(_), IpProbe::Absent) => (gpclient_status(true, false), None, None),
        (RunningProbe::Running(_), IpProbe::Unknown(message)) => {
            ("Unknown", Some(message.clone()), None)
        }
        (RunningProbe::NotRunning, _) => {
            // A tun* address by itself proves nothing: another VPN client may
            // own it. Only a verified gpclient process makes it our tunnel.
            ("Disconnected", None, None)
        }
        (RunningProbe::Unknown(message), _) => ("Unknown", Some(message.clone()), None),
    };
    let tunnel_process = match &running {
        RunningProbe::Running(identity) => Some(*identity),
        _ => None,
    };

    Snapshot {
        backend: Backend::Gpclient,
        installed: true,
        status: status.to_string(),
        details: Details {
            ip: ip.unwrap_or_default(),
            protocol: "SSL".to_string(),
            ..Details::default()
        },
        gpa_active: false,
        error,
        tunnel_process,
    }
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

/// Returns the verified state of the gpclient tunnel process.
///
/// The lock file is checked first because it is what gpclient itself uses. Its
/// PID must still belong to a gpclient process; a dead PID or a PID reused by
/// an unrelated process means the lock is stale. In that case fall back to a
/// filtered process scan, which can still find a live tunnel whose lock was not
/// rewritten yet.
fn gpclient_running(lock_path: &Path) -> RunningProbe {
    match std::fs::read_to_string(lock_path) {
        Ok(text) => match lock_pid(&text) {
            Some(pid) => match inspect_process(pid) {
                ProcessProbe::Gpclient(identity) => RunningProbe::Running(identity),
                ProcessProbe::NotGpclient | ProcessProbe::Missing => scan_gpclient_processes(),
                ProcessProbe::Unknown(error) => RunningProbe::Unknown(error),
            },
            None => scan_gpclient_processes(),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => scan_gpclient_processes(),
        Err(error) => RunningProbe::Unknown(format!("reading {}: {error}", lock_path.display())),
    }
}

fn lock_verifies_tunnel(lock_path: &Path) -> std::io::Result<bool> {
    match std::fs::read_to_string(lock_path) {
        Ok(text) => Ok(lock_pid(&text)
            .is_some_and(|pid| matches!(inspect_process(pid), ProcessProbe::Gpclient(_)))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn scan_gpclient_processes() -> RunningProbe {
    let output = match limited("pgrep", PROBE_TIMEOUT_SECS)
        .args(["-x", "gpclient"])
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return RunningProbe::Unknown(
                "pgrep not found; cannot verify the gpclient process".to_string(),
            )
        }
        Err(error) => return RunningProbe::Unknown(format!("running pgrep: {error}")),
    };
    if let Some(error) = timed_out(&output, "pgrep -x gpclient", PROBE_TIMEOUT_SECS) {
        return RunningProbe::Unknown(error);
    }
    match output.status.code() {
        Some(0) => {}
        // pgrep exits 1 when nothing matched; this is a definitive answer.
        Some(1) => return RunningProbe::NotRunning,
        _ => {
            return RunningProbe::Unknown(error_message(
                &combine_output(&output),
                "pgrep -x gpclient",
            ))
        }
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut probe_error = None;
    for pid in parse_pids(&text) {
        match inspect_process(pid) {
            ProcessProbe::Gpclient(identity) => return RunningProbe::Running(identity),
            ProcessProbe::NotGpclient | ProcessProbe::Missing => {}
            ProcessProbe::Unknown(error) => probe_error = Some(error),
        }
    }
    if let Some(error) = probe_error {
        RunningProbe::Unknown(error)
    } else {
        RunningProbe::NotRunning
    }
}

fn inspect_process(pid: u32) -> ProcessProbe {
    let comm = match std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ProcessProbe::Missing,
        Err(error) => return ProcessProbe::Unknown(format!("reading /proc/{pid}/comm: {error}")),
    };
    if comm.trim() != "gpclient" {
        return ProcessProbe::NotGpclient;
    }
    let status = match std::fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ProcessProbe::Missing,
        Err(error) => return ProcessProbe::Unknown(format!("reading /proc/{pid}/status: {error}")),
    };
    let Some(uid) = proc_status_uid(&status) else {
        return ProcessProbe::NotGpclient;
    };
    // gpclient normally runs as root through sudo; allow our own user too for
    // manually started processes, but never an unrelated user's gpclient.
    if !process_uid_allowed(uid, current_uid()) {
        return ProcessProbe::NotGpclient;
    }
    if matches!(process_state(pid), Some('Z') | None) {
        return ProcessProbe::Missing;
    }
    let cmdline = match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return ProcessProbe::Missing,
        Err(error) => {
            return ProcessProbe::Unknown(format!("reading /proc/{pid}/cmdline: {error}"))
        }
    };
    if cmdline.is_empty() || !is_gpclient_tunnel_cmdline(&cmdline) {
        return ProcessProbe::NotGpclient;
    }
    let Some(identity) = process_identity(pid) else {
        return ProcessProbe::Missing;
    };
    ProcessProbe::Gpclient(identity)
}

/// Returns `true` when a `/proc/<pid>/cmdline` buffer invokes `gpclient`'s
/// `connect` subcommand.
///
/// Non-tunnel subcommands such as `launch-gui` or `disconnect` share the
/// `gpclient` binary name and user UID, so process inspection must verify the
/// subcommand before treating the process as an active or connecting tunnel.
fn is_gpclient_tunnel_cmdline(bytes: &[u8]) -> bool {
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
    arg.len() >= 2 && arg[0] == b'-' && arg[1..].iter().all(|&b| b == flag)
}

fn proc_status_uid(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        line.strip_prefix("Uid:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

fn process_uid_allowed(uid: u32, self_uid: Option<u32>) -> bool {
    uid == 0 || self_uid == Some(uid)
}

fn current_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    proc_status_uid(&status)
}

fn process_state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

fn parse_pids(text: &str) -> Vec<u32> {
    text.lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect()
}

fn lock_pid(text: &str) -> Option<u32> {
    text.trim().split(':').next()?.trim().parse().ok()
}

fn tun_ip() -> IpProbe {
    let output = match limited("ip", PROBE_TIMEOUT_SECS)
        .args(["-brief", "addr"])
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return IpProbe::Unknown(
                "ip command not found; cannot verify the tunnel address".to_string(),
            )
        }
        Err(error) => return IpProbe::Unknown(format!("running ip: {error}")),
    };
    if let Some(error) = timed_out(&output, "ip -brief addr", PROBE_TIMEOUT_SECS) {
        return IpProbe::Unknown(error);
    }
    if !output.status.success() {
        return IpProbe::Unknown(error_message(&combine_output(&output), "ip -brief addr"));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    match parse_tun_ip(&text) {
        Some(address) => IpProbe::Found(address),
        None => IpProbe::Absent,
    }
}

fn parse_tun_ip(text: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(interface) = parts.next() else {
            continue;
        };
        let Some(suffix) = interface.strip_prefix("tun") else {
            continue;
        };
        if suffix.is_empty() || !suffix.chars().all(|character| character.is_ascii_digit()) {
            continue;
        }
        for part in parts {
            let Some(address) = part.split('/').next() else {
                continue;
            };
            if part.contains('/')
                && !address.contains(':')
                && address.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                return Some(address.to_string());
            }
        }
    }
    None
}

pub fn gpa_active() -> bool {
    const TIMEOUT_SECS: u64 = 5;
    limited("systemctl", TIMEOUT_SECS)
        .args(["--user", "is-active", "gpa.service"])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "active")
        .unwrap_or(false)
}

pub fn connect(
    portal: &str,
    username: &str,
    control: Arc<AuthControl>,
) -> Result<Vec<String>, String> {
    const TIMEOUT_SECS: u64 = 300;
    let mut command = Command::new("globalprotect");
    command.args(["connect", "--portal", portal.trim()]);
    if !username.trim().is_empty() {
        command.args(["--username", username.trim()]);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.process_group(0);

    let child = command
        .spawn()
        .map_err(|error| format!("failed to run globalprotect: {error}"))?;
    let _ = control.register_child(child.id());
    let outcome = run_controlled(child, &control, Duration::from_secs(TIMEOUT_SECS), true);
    control.complete();

    let output = match outcome {
        Ok(output) => output,
        Err(ControlledError::Cancelled) => return Err(AUTH_CANCELLED.to_string()),
        Err(ControlledError::TimedOut) => {
            return Err(format!(
                "globalprotect connect timed out after {TIMEOUT_SECS}s"
            ))
        }
        Err(ControlledError::Wait(error)) => {
            return Err(format!("waiting for globalprotect: {error}"))
        }
    };
    let text = combine_bytes(&output.stdout, &output.stderr);

    if output.status.success() {
        Ok(lines(&text))
    } else {
        Err(error_message(&text, "connect"))
    }
}

struct CapturedOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

enum ControlledError {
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

/// Waits for a child while observing an [`AuthControl`]. Cancellation and the
/// deadline both kill and reap the child before this function returns, so the
/// caller can safely report that the process is gone.
fn run_controlled(
    mut child: Child,
    control: &AuthControl,
    limit: Duration,
    grouped: bool,
) -> Result<CapturedOutput, ControlledError> {
    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);
    let mut guard = if grouped {
        ChildGuard::new_group(child)
    } else {
        ChildGuard::new(child)
    };
    let deadline = Instant::now() + limit;
    let mut cancelled = false;
    let mut timed_out = false;
    let mut status = None;

    loop {
        if !cancelled && control.is_cancelled() {
            cancelled = true;
            status = guard.terminate();
        }
        if !timed_out && status.is_none() && Instant::now() >= deadline {
            timed_out = true;
            status = guard.terminate();
        }
        if status.is_none() {
            match guard.try_wait() {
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
            // The process exited normally around the cancellation/deadline,
            // but a helper or browser may still hold the inherited pipes open.
            // Do not join the pipe readers; the caller observes cancellation
            // through AuthControl and only needs the exit status.
            return Ok(CapturedOutput {
                status,
                stdout: Vec::new(),
                stderr: Vec::new(),
            });
        }
        // Do not join the pipe readers here: a helper or browser may have
        // inherited the pipes and can keep them open indefinitely. The
        // worker is already dead; dropping the read handles detaches safely.
        return Err(if timed_out {
            ControlledError::TimedOut
        } else {
            ControlledError::Cancelled
        });
    }

    let stdout = stdout.map(|handle| handle.join().unwrap_or_default());
    let stderr = stderr.map(|handle| handle.join().unwrap_or_default());
    let stdout = stdout.unwrap_or_default();
    let stderr = stderr.unwrap_or_default();

    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
    })
}

pub fn disconnect() -> Result<Vec<String>, String> {
    const TIMEOUT_SECS: u64 = 60;
    let output = limited("globalprotect", TIMEOUT_SECS)
        .arg("disconnect")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("failed to run globalprotect: {error}"))?;
    if let Some(error) = timed_out(&output, "globalprotect disconnect", TIMEOUT_SECS) {
        return Err(error);
    }
    let text = combine_output(&output);

    if output.status.success() {
        Ok(lines(&text))
    } else {
        Err(error_message(&text, "disconnect"))
    }
}

pub fn start_gpa() -> Result<(), String> {
    const TIMEOUT_SECS: u64 = 30;
    let output = limited("systemctl", TIMEOUT_SECS)
        .args(["--user", "start", "gpa.service"])
        .output()
        .map_err(|error| format!("failed to run systemctl: {error}"))?;

    if output.status.success() {
        Ok(())
    } else {
        Err(error_message(
            &combine_output(&output),
            "systemctl --user start gpa",
        ))
    }
}

pub fn collect_log() -> Result<String, String> {
    run(&["collect-log"]).map(|text| {
        let text = text.trim().to_string();
        if text.is_empty() {
            "log bundle written to ~/.GlobalProtect".to_string()
        } else {
            text
        }
    })
}

pub fn ssl_only_status() -> Result<bool, String> {
    let text = run(&["show", "--ssl-only"])?;
    parse_ssl_only(&text)
        .ok_or_else(|| format!("unexpected 'show --ssl-only' output: {}", text.trim()))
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

pub fn set_ssl_only(enabled: bool) -> Result<(), String> {
    if enabled {
        run(&["set-config", "--ssl-only"]).map(|_| ())
    } else {
        run(&["set-config"]).map(|_| ())
    }
}

pub fn toggle_ssl_only(current: bool) -> Result<bool, String> {
    set_ssl_only(!current)?;
    ssl_only_status()
}

#[derive(Debug, Clone)]
pub struct AuthResult {
    pub cookie: String,
    pub logs: Vec<String>,
    /// Whether `sudo -n gpclient connect` can run without a password prompt.
    /// Probed in the worker so message handling never waits on sudo.
    pub sudo_ready: bool,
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

fn gpauth_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec![target.host.trim().to_string(), "--browser".to_string()];
    if target.mode == ConnectMode::Gateway {
        args.push("--gateway".to_string());
    }
    if target.client_os != ClientOs::Linux {
        args.push("--os".to_string());
        args.push(target.client_os.as_arg().to_string());
    }
    args
}

/// Human-readable command shown in the log before authentication starts.
pub fn describe_gpauth(target: &ConnectTarget) -> String {
    format!("gpauth {}", gpauth_args(target).join(" "))
}

/// Runs `gpauth` as the user. It opens the system browser and returns the
/// authentication cookie. The child process can be cancelled without a broad
/// process-name match.
pub fn gpclient_auth(
    target: &ConnectTarget,
    control: Arc<AuthControl>,
) -> Result<AuthResult, String> {
    const TIMEOUT_SECS: u64 = 300;
    let mut command = Command::new("gpauth");
    command
        .args(gpauth_args(target))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = command
        .spawn()
        .map_err(|error| format!("failed to run gpauth: {error}"))?;
    let _ = control.register_child(child.id());
    let outcome = run_controlled(child, &control, Duration::from_secs(TIMEOUT_SECS), false);
    control.complete();

    let output = match outcome {
        Ok(output) => output,
        Err(ControlledError::Cancelled) => return Err(AUTH_CANCELLED.to_string()),
        Err(ControlledError::TimedOut) => {
            return Err(format!("gpauth timed out after {TIMEOUT_SECS}s"))
        }
        Err(ControlledError::Wait(error)) => return Err(format!("waiting for gpauth: {error}")),
    };
    if control.is_cancelled() {
        return Err(AUTH_CANCELLED.to_string());
    }

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = clean_output(&String::from_utf8_lossy(&output.stderr));
    let logs = lines(&stderr);

    if !output.status.success() {
        let message = stderr.trim();
        return Err(if message.is_empty() {
            format!("gpauth failed (exit {})", output.status)
        } else {
            message.to_string()
        });
    }

    let cookie = stdout.trim().to_string();
    if cookie.is_empty() {
        return Err("gpauth returned an empty cookie".to_string());
    }
    if let Some(error) = gpauth_failure(&cookie) {
        return Err(error);
    }

    if control.is_cancelled() {
        return Err(AUTH_CANCELLED.to_string());
    }
    let sudo_ready = sudo_connect_ready();
    if control.is_cancelled() {
        return Err(AUTH_CANCELLED.to_string());
    }
    Ok(AuthResult {
        cookie,
        logs,
        sudo_ready,
    })
}

/// True when `sudo -n gpclient connect` can run without a prompt, either
/// because sudo has a cached timestamp or because the user has a NOPASSWD rule
/// for it.
///
/// Probing with `--help` avoids touching the tunnel and works with narrow
/// sudoers rules such as `NOPASSWD: /usr/bin/gpclient connect *`.
pub fn sudo_connect_ready() -> bool {
    const TIMEOUT_SECS: u64 = 10;
    limited("sudo", TIMEOUT_SECS)
        .args(["-n", "gpclient", "connect", "--help"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Validates a sudo password without giving sudo a terminal.
///
/// `sudo -S` reads the password from stdin and `-p ""` suppresses the prompt,
/// so nothing is written to the TUI's terminal. On success sudo's timestamp is
/// refreshed, which lets the later `sudo -n` calls run without a prompt.
pub fn sudo_authenticate(password: &[u8]) -> Result<(), String> {
    const TIMEOUT_SECS: u64 = 60;
    let mut child = limited("sudo", TIMEOUT_SECS)
        .args(["-S", "-p", "", "-v"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("failed to run sudo: {error}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(error) = stdin
            .write_all(password)
            .and_then(|_| stdin.write_all(b"\n"))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("failed to pass the password to sudo: {error}"));
        }
    }

    let output = child
        .wait_with_output()
        .map_err(|error| format!("waiting for sudo: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    if let Some(error) = timed_out(&output, "sudo authentication", TIMEOUT_SECS) {
        return Err(error);
    }

    let stderr = clean_output(&String::from_utf8_lossy(&output.stderr));
    let message = stderr.trim();
    Err(if message.is_empty() {
        "sudo authentication failed".to_string()
    } else {
        message.to_string()
    })
}

/// True when sudo refused a command because its cached timestamp is gone.
pub fn sudo_needs_password(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("password is required")
}

/// Result of launching the background tunnel.
#[derive(Debug)]
pub enum GpclientStart {
    /// The child survived the startup grace period and is considered running.
    Running(Child),
    /// The child exited immediately. The cookie has already been consumed from
    /// stdin, so the caller still owns the original cookie and can retry it
    /// after refreshing sudo credentials.
    EarlyExit(GpclientEarlyExit),
}

#[derive(Debug)]
pub struct GpclientEarlyExit {
    pub status: ExitStatus,
    pub log: Vec<String>,
    /// True when a fresh `sudo -n` probe also fails. That is decided from the
    /// probe's exit status rather than from localized sudo output, so a
    /// password-required race is recognized in any locale.
    pub needs_sudo: bool,
}

/// How long to watch a freshly spawned tunnel before calling it running. Only
/// an immediate exit (expired sudo timestamp, rejected cookie, policy error)
/// matters here; later failures are reaped by the normal tick loop.
const GPCLIENT_START_GRACE: Duration = Duration::from_millis(500);

/// Starts `sudo -n gpclient connect` in the background with its output in a log
/// file. Sudo credentials must already be cached (see [`sudo_authenticate`]).
/// `-n` is important: it turns an expired timestamp into an error instead of a
/// terminal password prompt that would corrupt the TUI.
pub fn gpclient_start(cookie: &str, target: &ConnectTarget) -> Result<GpclientStart, String> {
    let log_path = gpclient_log_path().ok_or("cannot determine cache directory")?;
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("creating {}: {error}", parent.display()))?;
    }
    let log = std::fs::File::create(&log_path)
        .map_err(|error| format!("creating {}: {error}", log_path.display()))?;
    let mut permissions = log
        .metadata()
        .map_err(|error| format!("reading {} metadata: {error}", log_path.display()))?
        .permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(&log_path, permissions)
        .map_err(|error| format!("securing {}: {error}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|error| format!("cloning log handle: {error}"))?;

    let mut command = Command::new("sudo");
    command.arg("-n");
    command.args(gpclient_args(target));
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|error| format!("failed to run sudo gpclient: {error}"))?;

    // If sudo exits before gpclient reads the cookie the write can fail with
    // EPIPE. Keep the error: an early exit is classified below, and a child
    // that is still running without its cookie must not be treated as healthy.
    let mut write_error = None;
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(error) = stdin.write_all(cookie.as_bytes()) {
            write_error = Some(error);
        }
    }

    let mut guard = ChildGuard::new_group(child);
    if let Some(status) = wait_for_early_exit(&mut guard, GPCLIENT_START_GRACE) {
        let log = log_tail_from(&log_path, 20);
        // Ask sudo again instead of parsing its (possibly localized) message.
        let needs_sudo = !status.success() && !sudo_connect_ready();
        return Ok(GpclientStart::EarlyExit(GpclientEarlyExit {
            status,
            log,
            needs_sudo,
        }));
    }

    if let Some(error) = write_error {
        let _ = guard.terminate();
        return Err(format!("failed to pass the cookie to gpclient: {error}"));
    }

    let child = guard
        .into_child()
        .ok_or_else(|| "gpclient exited before it was ready".to_string())?;
    Ok(GpclientStart::Running(child))
}

fn wait_for_early_exit(child: &mut ChildGuard, grace: Duration) -> Option<ExitStatus> {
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

pub fn gpclient_log_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| dir.join("gp-tui").join("gpclient.log"))
}

pub fn gpclient_log_tail(max: usize) -> Result<Vec<String>, String> {
    let path = gpclient_log_path().ok_or("cannot determine cache directory")?;
    read_log_tail(&path, max)
}

fn log_tail_from(path: &Path, max: usize) -> Vec<String> {
    read_log_tail(path, max).unwrap_or_default()
}

fn read_log_tail(path: &Path, max: usize) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("reading {}: {error}", path.display()))?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let start = lines.len().saturating_sub(max);
    Ok(lines.split_off(start))
}

fn gpclient_args(target: &ConnectTarget) -> Vec<String> {
    let mut args = vec![
        "gpclient".to_string(),
        "connect".to_string(),
        "--cookie-on-stdin".to_string(),
    ];
    match target.mode {
        ConnectMode::Portal => {
            // Gateways that reject the portal auth cookie trigger a second SAML
            // login. Select the same external browser that gpauth used for the
            // portal so that login reuses the browser's SSO session; otherwise
            // gpclient opens its own embedded WebKit window with an empty cookie
            // jar and Okta asks for credentials again.
            args.push("--browser=auto".to_string());
            // Without a gateway selection prompt (stdin carries the cookie),
            // try gateways in the server-provided priority order.
            args.push("--auto-gateway".to_string());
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

/// Human-readable command shown in the log before starting the tunnel.
pub fn describe_gpclient(target: &ConnectTarget) -> String {
    format!("sudo -n {}", gpclient_args(target).join(" "))
}

/// Runs `sudo -n gpclient disconnect` and waits for it. `-n` prevents a
/// terminal password prompt; callers must authenticate sudo first.
///
/// gpclient 3.0.5's `disconnect` only signals the PID recorded in its lock
/// file to a `gpclient connect` tunnel, and exits successfully even when the
/// lock file is missing (it then falls back to signalling gpservice). During
/// tunnel startup the lock file does not exist yet, so treating that exit status
/// as a successful stop causes poll loops. Verify the lock target first and
/// report an explicit error when a verified tunnel process has no lock file.
pub fn gpclient_disconnect() -> Result<(), String> {
    gpclient_disconnect_at(Path::new(GPCLIENT_LOCK_PATH))
}

fn gpclient_disconnect_at(lock_path: &Path) -> Result<(), String> {
    const TIMEOUT_SECS: u64 = 30;
    match lock_verifies_tunnel(lock_path) {
        Ok(true) => {}
        Ok(false) => {
            return match gpclient_running(lock_path) {
                RunningProbe::NotRunning => Ok(()),
                RunningProbe::Running(identity) => Err(format!(
                    "gpclient process {} is running without a valid lock file at {}; it may still be connecting",
                    identity.pid,
                    lock_path.display()
                )),
                RunningProbe::Unknown(error) => Err(format!(
                    "cannot verify gpclient state before disconnect: {error}"
                )),
            };
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // The lock exists but is only readable by root; sudo gpclient
            // disconnect can read it itself.
        }
        Err(error) => return Err(format!("reading {}: {error}", lock_path.display())),
    }
    let output = limited("sudo", TIMEOUT_SECS)
        .args(["-n", "gpclient", "disconnect"])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("failed to run sudo gpclient: {error}"))?;

    if output.status.success() {
        Ok(())
    } else if let Some(error) = timed_out(&output, "gpclient disconnect", TIMEOUT_SECS) {
        Err(error)
    } else {
        let text = clean_output(&String::from_utf8_lossy(&output.stderr));
        let message = text.trim();
        Err(if message.is_empty() {
            format!("sudo gpclient disconnect failed ({})", output.status)
        } else {
            message.to_string()
        })
    }
}

fn run(args: &[&str]) -> Result<String, String> {
    const TIMEOUT_SECS: u64 = 60;
    let output = limited("globalprotect", TIMEOUT_SECS)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("failed to run globalprotect: {error}"))?;
    if let Some(error) = timed_out(
        &output,
        &format!("globalprotect {}", args.join(" ")),
        TIMEOUT_SECS,
    ) {
        return Err(error);
    }
    let text = combine_output(&output);

    if output.status.success() {
        Ok(text)
    } else {
        Err(error_message(
            &text,
            &format!("globalprotect {}", args.join(" ")),
        ))
    }
}

fn limited(program: &str, timeout_secs: u64) -> Command {
    let mut command = Command::new("timeout");
    // Keep CLI diagnostics in English so sudo/status parsing is locale-safe.
    command.env("LC_ALL", "C");
    command
        .arg("-k")
        .arg("5s")
        .arg(format!("{timeout_secs}s"))
        .arg(program);
    command
}

fn timed_out(output: &std::process::Output, action: &str, timeout_secs: u64) -> Option<String> {
    matches!(output.status.code(), Some(124 | 137))
        .then(|| format!("{action} timed out after {timeout_secs}s"))
}

fn combine_output(output: &std::process::Output) -> String {
    combine_bytes(&output.stdout, &output.stderr)
}

fn combine_bytes(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stdout).to_string();
    text.push_str(&String::from_utf8_lossy(stderr));
    clean_output(&text)
}

fn error_message(text: &str, action: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        format!("{action} failed")
    } else {
        text.to_string()
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_with_spinner() {
        assert_eq!(
            parse_status("\r                                                                        \rGlobalProtect status: Connected"),
            "Connected"
        );
        assert_eq!(
            parse_status("GlobalProtect status: Disconnected"),
            "Disconnected"
        );
        assert_eq!(
            parse_status("GlobalProtect status: Connecting"),
            "Connecting"
        );
    }

    #[test]
    fn parses_details() {
        let text = "Gateway Name: vpn.example.com\n\
                    Gateway Description: Example VPN\n\
                    Assigned IP Address: 10.22.32.92\n\
                    Gateway IP Address: 192.0.2.1\n\
                    Protocol: IPSec\n\
                    Uptime(sec): 77\n";
        let details = parse_details(text);
        assert_eq!(details.ip, "10.22.32.92");
        assert_eq!(details.gateway, "vpn.example.com");
        assert_eq!(details.gateway_ip, "192.0.2.1");
        assert_eq!(details.protocol, "IPSec");
        assert_eq!(details.uptime, "1m 17s");
    }

    #[test]
    fn cleans_control_sequences() {
        let text = "\r\x1b[1;34m==>\x1b[0m Connected\r\n";
        assert_eq!(clean_output(text), "==> Connected\n");
    }

    #[test]
    fn parses_gpclient_lock() {
        assert_eq!(lock_pid("1234\n"), Some(1234));
        assert_eq!(lock_pid("1234:8080"), Some(1234));
        assert_eq!(lock_pid("not-a-pid"), None);
    }

    #[test]
    fn gpclient_status_uses_both_process_and_tunnel_ip() {
        assert_eq!(gpclient_status(true, true), "Connected");
        assert_eq!(gpclient_status(true, false), "Connecting");
        // A tun address alone is not evidence that this gpclient owns it.
        assert_eq!(gpclient_status(false, true), "Disconnected");
        assert_eq!(gpclient_status(false, false), "Disconnected");
    }

    #[test]
    fn parses_tun_addresses_and_ignores_unrelated_interfaces() {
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
        // Not a tun interface even though the name starts with "tun".
        assert_eq!(parse_tun_ip("tunnel0 UP 10.8.0.2/24\n"), None);
    }

    #[test]
    fn parses_process_uid_and_pid_lists() {
        assert_eq!(
            proc_status_uid("Name:\tgpclient\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\n"),
            Some(0)
        );
        assert_eq!(
            proc_status_uid("Uid:\t1000\t1000\t1000\t1000\n"),
            Some(1000)
        );
        assert_eq!(proc_status_uid("Name:\tgpclient\n"), None);
        assert!(process_uid_allowed(0, Some(1000)));
        assert!(process_uid_allowed(1000, Some(1000)));
        assert!(!process_uid_allowed(1001, Some(1000)));
        assert_eq!(parse_pids("12\n34\n\nnot-a-pid\n"), vec![12, 34]);
    }

    fn target(host: &str, mode: ConnectMode, client_os: ClientOs) -> ConnectTarget {
        ConnectTarget {
            mode,
            host: host.to_string(),
            username: String::new(),
            client_os,
        }
    }

    #[test]
    fn builds_gpclient_args() {
        assert_eq!(
            gpclient_args(&target(
                "vpn.example.com",
                ConnectMode::Portal,
                ClientOs::Linux
            )),
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "--browser=auto",
                "--auto-gateway",
                "vpn.example.com"
            ]
        );
        let mut with_user = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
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
    }

    #[test]
    fn builds_direct_gateway_args() {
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
            describe_gpclient(&direct),
            "sudo -n gpclient connect --cookie-on-stdin --as-gateway --os Windows vpn.iscte-iul.pt --browser"
        );
    }

    #[test]
    fn backend_preference_cycles() {
        assert_eq!(
            BackendPreference::parse("OFFICIAL"),
            BackendPreference::Official
        );
        assert_eq!(
            BackendPreference::parse("nonsense"),
            BackendPreference::Auto
        );
        assert_eq!(
            BackendPreference::Official.next(),
            BackendPreference::Gpclient
        );
        assert_eq!(BackendPreference::Gpclient.next(), BackendPreference::Auto);
    }

    #[test]
    fn reports_command_timeouts() {
        let output = limited("sleep", 1).arg("5").output().expect("run timeout");
        assert_eq!(output.status.code(), Some(124));
        assert_eq!(
            timed_out(&output, "sleep", 1).as_deref(),
            Some("sleep timed out after 1s")
        );

        let killed = Command::new("sh")
            .args(["-c", "exit 137"])
            .output()
            .expect("run exit 137");
        assert_eq!(
            timed_out(&killed, "sleep", 1).as_deref(),
            Some("sleep timed out after 1s")
        );
    }

    #[test]
    fn controlled_wait_cancels_and_reaps_the_child() {
        let control = Arc::new(AuthControl::new());
        let child = Command::new("sh")
            .args(["-c", "sleep 30"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        assert!(!control.register_child(pid));

        let canceller = {
            let control = Arc::clone(&control);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                control.cancel();
            })
        };
        let result = run_controlled(child, &control, Duration::from_secs(30), false);
        canceller.join().expect("cancel thread");
        control.complete();

        assert!(matches!(result, Err(ControlledError::Cancelled)));
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
        assert_eq!(control.pid(), 0);
    }

    #[test]
    fn controlled_wait_honours_its_deadline_and_reaps_the_child() {
        let control = Arc::new(AuthControl::new());
        let child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        assert!(!control.register_child(pid));

        let result = run_controlled(child, &control, Duration::from_millis(100), false);
        control.complete();

        assert!(matches!(result, Err(ControlledError::TimedOut)));
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn cancellation_does_not_join_inherited_pipe_holders() {
        let control = Arc::new(AuthControl::new());
        // The background shell inherits stdout/stderr and outlives the direct
        // child for a few seconds. Cancellation must not wait for it.
        let child = Command::new("sh")
            .args(["-c", "(sleep 5) & exec sleep 30"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        assert!(!control.register_child(pid));

        let canceller = {
            let control = Arc::clone(&control);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                control.cancel();
            })
        };
        let started = Instant::now();
        let result = run_controlled(child, &control, Duration::from_secs(30), false);
        canceller.join().expect("cancel thread");
        control.complete();

        assert!(matches!(result, Err(ControlledError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn cancellation_with_successful_exit_does_not_join_pipe_holders() {
        let control = Arc::new(AuthControl::new());
        // The direct shell can exit successfully while a background helper
        // keeps stdout/stderr open for several seconds.
        let child = Command::new("sh")
            .args(["-c", "(sleep 5) & exit 0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        assert!(!control.register_child(pid));
        // Let the direct child exit successfully into a zombie; the background
        // helper still owns the pipes.
        thread::sleep(Duration::from_millis(100));
        control.cancel();

        let started = Instant::now();
        let result = run_controlled(child, &control, Duration::from_secs(30), false);
        control.complete();

        assert!(result.is_ok());
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn detects_expired_sudo_credentials() {
        assert!(sudo_needs_password("sudo: a password is required"));
        assert!(sudo_needs_password(
            "sudo: a password is required\nsudo: no tty present"
        ));
        assert!(!sudo_needs_password("sudo: a terminal is required"));
        assert!(!sudo_needs_password("connection refused"));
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
    fn parses_ssl_only_status() {
        assert_eq!(parse_ssl_only("SSL only: yes"), Some(true));
        assert_eq!(parse_ssl_only("SSL-only: enabled"), Some(true));
        assert_eq!(parse_ssl_only("SSL only: no"), Some(false));
        assert_eq!(parse_ssl_only("something else"), None);
    }

    static FAKE_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static FAKE_ENV_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn fake_env_lock() -> std::sync::MutexGuard<'static, ()> {
        FAKE_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Prepends a temporary directory to PATH and points the cache at it. The
    /// real PATH is kept behind the fake directory so unrelated commands in
    /// parallel tests still resolve.
    struct FakeEnv {
        dir: PathBuf,
        old_path: Option<std::ffi::OsString>,
        old_cache: Option<std::ffi::OsString>,
    }

    impl FakeEnv {
        fn new(tag: &str) -> Self {
            let sequence = FAKE_ENV_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "gp-tui-client-{}-{sequence}-{tag}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create fake bin directory");

            let old_path = std::env::var_os("PATH");
            let old_cache = std::env::var_os("XDG_CACHE_HOME");
            let mut paths = vec![dir.clone()];
            if let Some(path) = &old_path {
                paths.extend(std::env::split_paths(path));
            }
            std::env::set_var("PATH", std::env::join_paths(paths).expect("join fake PATH"));
            std::env::set_var("XDG_CACHE_HOME", dir.join("cache"));

            Self {
                dir,
                old_path,
                old_cache,
            }
        }

        fn script(&self, name: &str, body: &str) {
            let path = self.dir.join(name);
            let temp = self.dir.join(format!(".{name}.tmp"));
            std::fs::write(&temp, format!("#!/bin/sh\n{body}\n")).expect("write fake script");
            let mut permissions = std::fs::metadata(&temp)
                .expect("fake script metadata")
                .permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&temp, permissions).expect("make fake script executable");
            std::fs::rename(&temp, &path).expect("publish fake script");
        }

        fn fake_gpclient(&self) -> Child {
            self.fake_gpclient_subcommand("connect")
        }

        fn fake_gpclient_subcommand(&self, subcommand: &str) -> Child {
            let path = self.dir.join("gpclient");
            if !path.exists() {
                let temp = self.dir.join(".gpclient.tmp");
                std::fs::copy("/bin/sh", &temp).expect("copy fake gpclient binary");
                let mut permissions = std::fs::metadata(&temp)
                    .expect("fake gpclient metadata")
                    .permissions();
                permissions.set_mode(0o755);
                std::fs::set_permissions(&temp, permissions)
                    .expect("make fake gpclient executable");
                std::fs::rename(&temp, &path).expect("publish fake gpclient");
            }
            self.script(subcommand, "IFS= read -r _");
            // Copying a freshly written binary can briefly race with exec on
            // Linux (ETXTBSY). Retry the spawn instead of failing the suite.
            let mut attempts = 0;
            loop {
                match Command::new(&path)
                    .arg(subcommand)
                    .current_dir(&self.dir)
                    .stdin(Stdio::piped())
                    .spawn()
                {
                    Ok(child) => return child,
                    Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) && attempts < 20 => {
                        attempts += 1;
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => panic!("spawn fake gpclient: {error}"),
                }
            }
        }
    }

    fn wait_for_gpclient_process(pid: u32) {
        for _ in 0..200 {
            if matches!(inspect_process(pid), ProcessProbe::Gpclient(_)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("fake gpclient process {pid} was not inspectable in time");
    }

    impl Drop for FakeEnv {
        fn drop(&mut self) {
            match &self.old_path {
                Some(path) => std::env::set_var("PATH", path),
                None => std::env::remove_var("PATH"),
            }
            match &self.old_cache {
                Some(path) => std::env::set_var("XDG_CACHE_HOME", path),
                None => std::env::remove_var("XDG_CACHE_HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn gpclient_start_reports_an_immediate_sudo_exit_as_password_required() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("sudo-exit");
        env.script("sudo", "echo 'sudo: a password is required' >&2\nexit 1");

        match gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        ) {
            Ok(GpclientStart::EarlyExit(exit)) => {
                assert!(!exit.status.success());
                assert!(exit.needs_sudo);
                assert!(
                    exit.log
                        .iter()
                        .any(|line| line.contains("password is required")),
                    "log should explain the early exit: {:?}",
                    exit.log
                );
            }
            Ok(GpclientStart::Running(child)) => {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
                panic!("sudo exited immediately but was reported as a running tunnel");
            }
            Err(error) => panic!("unexpected start error: {error}"),
        }
    }

    #[test]
    fn gpclient_start_distinguishes_a_real_early_failure_from_sudo_password() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("gpclient-exit");
        env.script(
            "sudo",
            "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\necho 'gpclient: cookie rejected' >&2\nexit 2",
        );

        match gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        ) {
            Ok(GpclientStart::EarlyExit(exit)) => {
                assert_eq!(exit.status.code(), Some(2));
                assert!(!exit.needs_sudo);
                assert!(exit.log.iter().any(|line| line.contains("cookie rejected")));
            }
            Ok(GpclientStart::Running(child)) => {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
                panic!("failing gpclient was reported as a running tunnel");
            }
            Err(error) => panic!("unexpected start error: {error}"),
        }
    }

    #[test]
    fn gpclient_start_returns_a_child_that_survives_the_grace_period() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("gpclient-running");
        env.script("sudo", "exec sleep 30");

        match gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        ) {
            Ok(GpclientStart::Running(child)) => {
                let pid = child.id();
                {
                    let mut guard = ChildGuard::new_group(child);
                    let _ = guard.terminate();
                }
                assert!(!Path::new(&format!("/proc/{pid}")).exists());
            }
            Ok(GpclientStart::EarlyExit(exit)) => {
                panic!("live tunnel reported as early exit: {exit:?}")
            }
            Err(error) => panic!("unexpected start error: {error}"),
        }
    }

    #[test]
    fn early_start_exit_kills_surviving_process_group_members() {
        use std::os::unix::process::CommandExt;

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
        let mut guard = ChildGuard::new_group(child);
        let member_pid = loop {
            if let Ok(value) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = value.trim().parse::<u32>() {
                    break pid;
                }
            }
            thread::sleep(Duration::from_millis(10));
        };

        let status = wait_for_early_exit(&mut guard, Duration::from_secs(2))
            .expect("leader should exit during startup grace");
        assert_eq!(status.code(), Some(17));
        let mut stopped = false;
        for _ in 0..100 {
            if matches!(process_state(member_pid), None | Some('Z')) {
                stopped = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            stopped,
            "early-exit helper is still running: state={:?}",
            process_state(member_pid)
        );
        let _ = std::fs::remove_file(pid_file);
    }

    #[test]
    fn gpclient_snapshot_ignores_unrelated_tun_ip_when_the_lock_pid_is_reused() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("lock-reused");
        env.script("ip", "printf 'tun0 UP 10.8.0.2/24\\n'");
        env.script("pgrep", "exit 1");
        let lock = env.dir.join("gpclient.lock");
        std::fs::write(&lock, format!("{}:1234\n", std::process::id())).unwrap();

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
    }

    #[test]
    fn gpclient_snapshot_requires_a_verified_process_before_using_a_tun_ip() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("verified-process");
        env.script("ip", "printf 'tun0 UP 10.8.0.2/24\\n'");
        let mut child = env.fake_gpclient();
        wait_for_gpclient_process(child.id());
        let lock = env.dir.join("gpclient.lock");
        std::fs::write(&lock, format!("{}:1234\n", child.id())).unwrap();

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Connected");
        assert_eq!(snapshot.details.ip, "10.8.0.2");
        assert!(snapshot.error.is_none());
        assert_eq!(
            snapshot.tunnel_process.map(|identity| identity.pid),
            Some(child.id())
        );

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn gpclient_snapshot_surfaces_an_ip_probe_failure_instead_of_guessing() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("ip-timeout");
        env.script("ip", "exit 124");
        let mut child = env.fake_gpclient();
        let lock = env.dir.join("gpclient.lock");
        std::fs::write(&lock, format!("{}:1234\n", child.id())).unwrap();

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Unknown");
        assert!(snapshot
            .error
            .as_deref()
            .is_some_and(|error| error.contains("ip -brief addr timed out")));

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn gpclient_snapshot_surfaces_a_pgrep_probe_failure_when_the_lock_is_missing() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("pgrep-timeout");
        env.script("pgrep", "exit 124");
        env.script("ip", "printf 'eth0 UP 192.168.1.20/24\\n'");
        let lock = env.dir.join("missing.lock");

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Unknown");
        assert!(snapshot
            .error
            .as_deref()
            .is_some_and(|error| error.contains("pgrep -x gpclient timed out")));
    }

    #[test]
    fn gpclient_snapshot_without_a_process_or_tun_is_disconnected() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("no-tunnel");
        env.script("pgrep", "exit 1");
        env.script(
            "ip",
            "printf 'eth0 UP 192.168.1.20/24\\nwg0 UNKNOWN 10.9.0.1/24\\n'",
        );
        let lock = env.dir.join("missing.lock");

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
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
            b"/usr/bin/gpclient\0--background-worker-fd\x003\0connect\0--background\0vpn.example.com\0"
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
    fn gpclient_snapshot_ignores_running_launch_gui_process() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("launch-gui");
        let mut child = env.fake_gpclient_subcommand("launch-gui");
        env.script("pgrep", &format!("printf '{}\\n'", child.id()));
        env.script("ip", "printf 'eth0 UP 192.168.1.20/24\\n'");
        let lock = env.dir.join("missing.lock");

        let snapshot = gpclient_snapshot_at(&lock);

        assert_eq!(snapshot.status, "Disconnected");
        assert!(snapshot.details.ip.is_empty());
        assert!(snapshot.error.is_none());
        assert!(snapshot.tunnel_process.is_none());

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn gpclient_disconnect_refuses_a_connecting_process_without_a_lock_file() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("disconnect-no-lock");
        let mut child = env.fake_gpclient();
        wait_for_gpclient_process(child.id());
        env.script("pgrep", &format!("printf '{}\n'", child.id()));
        let marker = env.dir.join("sudo-ran");
        env.script(
            "sudo",
            &format!("echo \"$*\" > '{}'\nexit 0", marker.display()),
        );
        let lock = env.dir.join("missing.lock");

        let error = gpclient_disconnect_at(&lock).expect_err("should refuse missing lock");

        assert!(
            error.contains("without a valid lock file"),
            "unexpected error: {error}"
        );
        assert!(!marker.exists(), "sudo gpclient disconnect should not run");

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn gpclient_disconnect_is_a_noop_when_no_tunnel_is_running() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("disconnect-noop");
        env.script("pgrep", "exit 1");
        let marker = env.dir.join("sudo-ran");
        env.script(
            "sudo",
            &format!("echo \"$*\" > '{}'\nexit 0", marker.display()),
        );
        let lock = env.dir.join("missing.lock");

        gpclient_disconnect_at(&lock).expect("nothing to disconnect");

        assert!(
            !marker.exists(),
            "unrelated gpservice fallback was triggered"
        );
    }

    #[test]
    fn gpclient_disconnect_uses_sudo_when_the_lock_verifies_a_tunnel() {
        let _lock = fake_env_lock();
        let env = FakeEnv::new("disconnect-lock");
        let mut child = env.fake_gpclient();
        wait_for_gpclient_process(child.id());
        let marker = env.dir.join("sudo-ran");
        env.script(
            "sudo",
            &format!("echo \"$*\" > '{}'\nexit 0", marker.display()),
        );
        let lock = env.dir.join("gpclient.lock");
        std::fs::write(&lock, format!("{}:1234\n", child.id())).unwrap();

        gpclient_disconnect_at(&lock).expect("verified lock should disconnect");

        let invocation = std::fs::read_to_string(&marker).expect("sudo should have run");
        assert!(invocation.contains("gpclient disconnect"), "{invocation}");

        let _ = child.kill();
        let _ = child.wait();
    }
}
