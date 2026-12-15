//! OS-facing ports and adapters for the shared core.
//!

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod linux;

pub use linux::command::{command_exists, LinuxChild, LinuxCommandRunner};
pub use linux::events::LinuxSystemEvents;
pub use linux::net::{parse_tun_ip, LinuxNetworkProbe};
pub use linux::paths::PlatformPaths;
pub use linux::privilege::{
    detect_privilege_broker, DoasPrivilegeBroker, NoPrivilegeBroker, SudoPrivilegeBroker,
};
pub use linux::probe::{CapabilityReport, Platform, PrivilegeReport, ServiceReport, ToolReport};
pub use linux::process::{LinuxProcessControl, LinuxProcessInspector};
pub use linux::service::{
    detect_service_manager, NoServiceManager, OpenRcServiceManager, RunitServiceManager,
    SystemdServiceManager,
};
pub use linux::tools::LinuxToolLocator;

/// Snapshot of environment variables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvSnapshot {
    vars: BTreeMap<OsString, OsString>,
}

impl EnvSnapshot {
    /// Empty environment.
    pub fn new() -> Self {
        Self::default()
    }

    /// Copy of the current process environment.
    pub fn from_process() -> Self {
        Self {
            vars: std::env::vars_os().collect(),
        }
    }

    /// Build a snapshot from key/value pairs.
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        Self {
            vars: pairs
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        }
    }

    /// Insert or replace a variable.
    pub fn set(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) {
        self.vars.insert(key.into(), value.into());
    }

    /// Builder-style [`Self::set`].
    pub fn with(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.set(key, value);
        self
    }

    /// Remove a variable.
    pub fn remove(&mut self, key: &str) {
        self.vars.remove(OsStr::new(key));
    }

    /// Raw value of a variable.
    pub fn get(&self, key: &str) -> Option<&OsStr> {
        self.vars
            .get(OsStr::new(key))
            .map(|value| value.as_os_str())
    }

    /// Lossy UTF-8 value of a variable.
    pub fn get_lossy(&self, key: &str) -> Option<String> {
        self.get(key)
            .map(|value| value.to_string_lossy().into_owned())
    }

    /// Non-empty value of a variable.
    pub fn get_nonempty(&self, key: &str) -> Option<&OsStr> {
        self.get(key).filter(|value| !value.is_empty())
    }

    /// Directories from `PATH`, preserving order. Empty entries are skipped.
    pub fn path_dirs(&self) -> Vec<PathBuf> {
        let Some(path) = self.get("PATH") else {
            return Vec::new();
        };
        std::env::split_paths(path)
            .filter(|dir| !dir.as_os_str().is_empty())
            .collect()
    }
}

/// External programs the platform layer can resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolId {
    Gpclient,
    Gpauth,
    Globalprotect,
    Sudo,
    Doas,
    Systemctl,
    RcService,
    Sv,
    Ip,
    Pgrep,
}

impl ToolId {
    /// Every known tool, in stable order.
    pub const ALL: [ToolId; 10] = [
        ToolId::Gpclient,
        ToolId::Gpauth,
        ToolId::Globalprotect,
        ToolId::Sudo,
        ToolId::Doas,
        ToolId::Systemctl,
        ToolId::RcService,
        ToolId::Sv,
        ToolId::Ip,
        ToolId::Pgrep,
    ];

    /// Executable file name searched in `PATH` and common directories.
    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Gpclient => "gpclient",
            Self::Gpauth => "gpauth",
            Self::Globalprotect => "globalprotect",
            Self::Sudo => "sudo",
            Self::Doas => "doas",
            Self::Systemctl => "systemctl",
            Self::RcService => "rc-service",
            Self::Sv => "sv",
            Self::Ip => "ip",
            Self::Pgrep => "pgrep",
        }
    }

    /// Environment variable that overrides resolution for this tool.
    pub fn env_var(self) -> &'static str {
        match self {
            Self::Gpclient => "PORTALIS_TOOL_GPCLIENT",
            Self::Gpauth => "PORTALIS_TOOL_GPAUTH",
            Self::Globalprotect => "PORTALIS_TOOL_GLOBALPROTECT",
            Self::Sudo => "PORTALIS_TOOL_SUDO",
            Self::Doas => "PORTALIS_TOOL_DOAS",
            Self::Systemctl => "PORTALIS_TOOL_SYSTEMCTL",
            Self::RcService => "PORTALIS_TOOL_RC_SERVICE",
            Self::Sv => "PORTALIS_TOOL_SV",
            Self::Ip => "PORTALIS_TOOL_IP",
            Self::Pgrep => "PORTALIS_TOOL_PGREP",
        }
    }

    /// Extra tool-specific directories searched after the common directories.
    pub fn extra_dirs(self) -> &'static [&'static str] {
        match self {
            Self::Globalprotect => &["/opt/paloaltonetworks/globalprotect"],
            _ => &[],
        }
    }
}

/// Where a resolved executable was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSource {
    Override,
    Path,
    CommonDir,
}

impl ToolSource {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Path => "path",
            Self::CommonDir => "common-dir",
        }
    }
}

impl fmt::Display for ToolSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An executable resolved to an absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTool {
    pub path: PathBuf,
    pub source: ToolSource,
}

/// Why a tool could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnavailableReason {
    NotFound { searched: Vec<PathBuf> },
    NotExecutable { path: PathBuf, detail: String },
    InvalidOverride { value: String, detail: String },
    Unsupported { detail: String },
    PermissionDenied { path: PathBuf, detail: String },
    Io { path: PathBuf, detail: String },
}

/// A typed tool lookup failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    pub tool: ToolId,
    pub reason: UnavailableReason,
}

impl Unavailable {
    /// Construct a typed unavailable error for `tool`.
    pub fn new(tool: ToolId, reason: UnavailableReason) -> Self {
        Self { tool, reason }
    }
}

impl fmt::Display for Unavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.tool.binary_name())?;
        match &self.reason {
            UnavailableReason::NotFound { searched } => {
                write!(formatter, " not found in ")?;
                let mut first = true;
                for dir in searched {
                    if !first {
                        write!(formatter, ", ")?;
                    }
                    first = false;
                    write!(formatter, "{}", dir.display())?;
                }
                if first {
                    write!(formatter, "any directory")?;
                }
            }
            UnavailableReason::NotExecutable { path, detail } => {
                write!(
                    formatter,
                    " at {} is not executable ({detail})",
                    path.display()
                )?;
            }
            UnavailableReason::InvalidOverride { value, detail } => {
                write!(
                    formatter,
                    " override {}={value:?} is invalid: {detail}",
                    self.tool.env_var()
                )?;
            }
            UnavailableReason::Unsupported { detail } => {
                write!(formatter, " is unsupported: {detail}")?;
            }
            UnavailableReason::PermissionDenied { path, detail } => {
                write!(
                    formatter,
                    " cannot be inspected at {}: permission denied: {detail}",
                    path.display()
                )?;
            }
            UnavailableReason::Io { path, detail } => {
                write!(
                    formatter,
                    " cannot be inspected at {}: {detail}",
                    path.display()
                )?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for Unavailable {}

// Overrides must be absolute executable files; PATH wins over fallback dirs, and the environment
// is treated as immutable after construction.
/// Locates external tools on the host.
pub trait ToolLocator: Send + Sync {
    fn resolve(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable>;

    fn locate(&self, tool: ToolId) -> Option<ResolvedTool> {
        self.resolve(tool).ok()
    }

    fn is_available(&self, tool: ToolId) -> bool {
        self.resolve(tool).is_ok()
    }
}

/// Standard stream configuration for [`CommandSpec::stdin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StdioConfig {
    #[default]
    Null,
    // `run` sets LC_ALL=C unless overridden and uses its own process group so a timeout also stops
    // descendants.
    Piped,
    Inherit,
}

/// Specification for a bounded, captured command run.
#[derive(Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// Environment additions/overrides on top of the inherited environment.
    pub env: BTreeMap<OsString, OsString>,
    pub timeout: Duration,
    pub stdin: StdioConfig,
    /// Bytes written to stdin when `stdin == StdioConfig::Piped`.
    pub input: Vec<u8>,
}

impl fmt::Debug for CommandSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let input = if self.input.is_empty() {
            "<empty>".to_string()
        } else {
            format!("<{} bytes redacted>", self.input.len())
        };
        formatter
            .debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env", &self.env)
            .field("timeout", &self.timeout)
            .field("stdin", &self.stdin)
            .field("input", &input)
            .finish()
    }
}

impl CommandSpec {
    /// Default deadline used by [`Self::new`].
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

    /// Start building a command with inherited environment, null stdin and a 30-second deadline.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            timeout: Self::DEFAULT_TIMEOUT,
            stdin: StdioConfig::Null,
            input: Vec::new(),
        }
    }

    /// Override the deadline enforced by [`CommandRunner::run`].
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Append one argument.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Append multiple arguments.
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Add or override one environment variable.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Set the working directory.
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Configure stdin (stdout/stderr are always captured by `run`).
    pub fn stdio(mut self, stdin: StdioConfig) -> Self {
        self.stdin = stdin;
        self
    }

    /// Set stdin to [`StdioConfig::Piped`] and provide the bytes to write.
    pub fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = StdioConfig::Piped;
        self.input = input.into();
        self
    }
}

/// Destination for one standard stream of a spawned child.
#[derive(Debug, Default)]
pub enum SpawnStdio {
    #[default]
    Null,
    Piped,
    Inherit,
    // The handle is duplicated, so the caller keeps ownership.
    File(File),
}

impl SpawnStdio {
    /// Convert to a `std::process::Stdio`, duplicating a file descriptor when a file target is configured.
    pub fn to_stdio(&self) -> io::Result<Stdio> {
        match self {
            Self::Null => Ok(Stdio::null()),
            Self::Piped => Ok(Stdio::piped()),
            Self::Inherit => Ok(Stdio::inherit()),
            Self::File(file) => file.try_clone().map(Stdio::from),
        }
    }
}

impl From<File> for SpawnStdio {
    fn from(file: File) -> Self {
        Self::File(file)
    }
}

/// Options for spawning a child process.
#[derive(Debug)]
pub struct SpawnOptions {
    /// Start the child as the leader of a new process group.
    pub process_group: bool,
    pub stdin: SpawnStdio,
    pub stdout: SpawnStdio,
    pub stderr: SpawnStdio,
    pub cwd: Option<PathBuf>,
    /// Environment additions/overrides on top of the inherited environment.
    pub env: BTreeMap<OsString, OsString>,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            process_group: false,
            stdin: SpawnStdio::Null,
            stdout: SpawnStdio::Null,
            stderr: SpawnStdio::Null,
            cwd: None,
            env: BTreeMap::new(),
        }
    }
}

impl SpawnOptions {
    /// Default options: null stdio, no new process group.
    pub fn new() -> Self {
        Self::default()
    }

    /// Spawn as a new process-group leader (used for group termination).
    pub fn process_group(mut self, process_group: bool) -> Self {
        self.process_group = process_group;
        self
    }

    /// Configure child stdin.
    pub fn stdin(mut self, stdio: SpawnStdio) -> Self {
        self.stdin = stdio;
        self
    }

    /// Configure child stdout.
    pub fn stdout(mut self, stdio: SpawnStdio) -> Self {
        self.stdout = stdio;
        self
    }

    /// Configure child stderr.
    pub fn stderr(mut self, stdio: SpawnStdio) -> Self {
        self.stderr = stdio;
        self
    }

    /// Set the working directory.
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Add or override one environment variable.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
}

/// Specification for a long-lived child process.
#[derive(Debug)]
pub struct SpawnSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub options: SpawnOptions,
}

impl SpawnSpec {
    /// Start building a spawned child with default [`SpawnOptions`].
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            options: SpawnOptions::new(),
        }
    }

    /// Build a full spec from program, arguments and options.
    pub fn from_parts(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
        options: SpawnOptions,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            options,
        }
    }

    /// Append one argument.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Append multiple arguments.
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Spawn as a new process-group leader.
    pub fn process_group(mut self, process_group: bool) -> Self {
        self.options.process_group = process_group;
        self
    }

    /// Configure child stdin.
    pub fn stdin(mut self, stdio: SpawnStdio) -> Self {
        self.options.stdin = stdio;
        self
    }

    /// Configure child stdout.
    pub fn stdout(mut self, stdio: SpawnStdio) -> Self {
        self.options.stdout = stdio;
        self
    }

    /// Configure child stderr.
    pub fn stderr(mut self, stdio: SpawnStdio) -> Self {
        self.options.stderr = stdio;
        self
    }

    /// Set the working directory.
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.options.cwd = Some(cwd.into());
        self
    }

    /// Add or override one environment variable.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.options.env.insert(key.into(), value.into());
        self
    }
}

/// Captured result of a command that exited before its deadline.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl CommandOutput {
    /// True when the process exited with status 0.
    pub fn success(&self) -> bool {
        self.status.success()
    }

    /// Exit code, or `None` when terminated by a signal.
    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }

    /// Lossy UTF-8 stdout.
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// Lossy UTF-8 stderr.
    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    /// Stdout followed by stderr, lossily decoded.
    pub fn combined_lossy(&self) -> String {
        let mut text = self.stdout_lossy();
        text.push_str(&self.stderr_lossy());
        text
    }
}

/// Typed failure from [`CommandRunner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    Timeout {
        program: PathBuf,
        timeout: Duration,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    NotFound {
        program: PathBuf,
    },
    PermissionDenied {
        program: PathBuf,
        detail: String,
    },
    Spawn {
        program: PathBuf,
        raw_os_error: Option<i32>,
        detail: String,
    },
    Io {
        program: PathBuf,
        operation: &'static str,
        raw_os_error: Option<i32>,
        detail: String,
    },
}

impl CommandError {
    /// True for a deadline expiry.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }

    /// True when the executable could not be found.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. })
    }

    /// Program path associated with the failure.
    pub fn program(&self) -> &Path {
        match self {
            Self::Timeout { program, .. }
            | Self::NotFound { program }
            | Self::PermissionDenied { program, .. }
            | Self::Spawn { program, .. }
            | Self::Io { program, .. } => program,
        }
    }

    /// Partial stderr captured before a timeout; empty for other variants.
    pub fn stderr_lossy(&self) -> String {
        match self {
            Self::Timeout { stderr, .. } => String::from_utf8_lossy(stderr).into_owned(),
            _ => String::new(),
        }
    }
}

fn format_duration_short(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{:.3}s", duration.as_secs_f64())
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout {
                program, timeout, ..
            } => write!(
                formatter,
                "{} timed out after {}",
                program.display(),
                format_duration_short(*timeout)
            ),
            Self::NotFound { program } => {
                write!(formatter, "{} not found", program.display())
            }
            Self::PermissionDenied { program, detail } => {
                write!(
                    formatter,
                    "{}: permission denied: {detail}",
                    program.display()
                )
            }
            Self::Spawn {
                program, detail, ..
            } => write!(formatter, "failed to run {}: {detail}", program.display()),
            Self::Io {
                program,
                operation,
                detail,
                ..
            } => write!(formatter, "{operation} {}: {detail}", program.display()),
        }
    }
}

impl std::error::Error for CommandError {}

// Dropping terminates and reaps so a tunnel cannot be orphaned.
/// A spawned child with explicit lifecycle control.
pub trait ManagedChild: Send {
    fn pid(&self) -> u32;

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>>;

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;

    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    fn wait(&mut self) -> io::Result<ExitStatus>;

    fn terminate(&mut self) -> io::Result<Option<ExitStatus>>;

    fn is_grouped(&self) -> bool;

    fn write_stdin(&mut self, data: &[u8]) -> io::Result<()> {
        let Some(mut stdin) = self.take_stdin() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "child stdin is not piped",
            ));
        };
        stdin.write_all(data)?;
        Ok(())
    }

    fn wait_grace(&mut self, grace: Duration) -> io::Result<Option<ExitStatus>> {
        let deadline = Instant::now() + grace;
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(Some(status));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Runs and spawns external commands without a shell.
pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, CommandError>;

    fn spawn(&self, spec: &SpawnSpec) -> Result<Box<dyn ManagedChild>, CommandError>;
}

/// Parsed state from `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Sleeping,
    Zombie,
    Dead,
    Stopped,
    Other(char),
}

impl ProcessState {
    /// Map a procfs `stat` state character to [`ProcessState`].
    pub fn from_stat_char(value: char) -> Self {
        match value {
            'R' => Self::Running,
            'S' | 'D' | 'I' => Self::Sleeping,
            'Z' => Self::Zombie,
            'X' | 'x' => Self::Dead,
            'T' | 't' => Self::Stopped,
            other => Self::Other(other),
        }
    }

    /// False for zombie/dead processes; those no longer run user code.
    pub fn is_alive(self) -> bool {
        !matches!(self, Self::Zombie | Self::Dead)
    }
}

/// Snapshot of one process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub uid: u32,
    pub state: ProcessState,
    pub argv: Vec<String>,
}

// `start_ticks` with `pid` identifies one instance, so a recycled PID never matches an older
// process.
/// Process-tree relationships plus a stable start-time identity for one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessLineage {
    pub pid: u32,
    pub ppid: u32,
    pub pgrp: u32,
    pub session: u32,
    pub start_ticks: u64,
}

/// Typed failure from process inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessError {
    NotFound {
        pid: u32,
    },
    PermissionDenied {
        pid: Option<u32>,
        path: PathBuf,
        detail: String,
    },
    Io {
        pid: Option<u32>,
        path: PathBuf,
        detail: String,
    },
    Unsupported {
        detail: String,
    },
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { pid } => write!(formatter, "process {pid} not found"),
            Self::PermissionDenied { pid, path, detail } => {
                if let Some(pid) = pid {
                    write!(formatter, "process {pid}: ")?;
                }
                write!(
                    formatter,
                    "permission denied reading {}: {detail}",
                    path.display()
                )
            }
            Self::Io { pid, path, detail } => {
                if let Some(pid) = pid {
                    write!(formatter, "process {pid}: ")?;
                }
                write!(formatter, "reading {}: {detail}", path.display())
            }
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
        }
    }
}

impl std::error::Error for ProcessError {}

/// Platform process inspection (Linux: procfs).
pub trait ProcessInspector: Send + Sync {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError>;

    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError>;

    fn current_uid(&self) -> u32;

    fn start_ticks(&self, _pid: u32) -> Result<Option<u64>, ProcessError> {
        Ok(None)
    }

    fn lineage(&self, _pid: u32) -> Result<ProcessLineage, ProcessError> {
        Err(ProcessError::Unsupported {
            detail: "process lineage is not exposed by this inspector".to_string(),
        })
    }

    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        Err(ProcessError::Unsupported {
            detail: "process table enumeration is not exposed by this inspector".to_string(),
        })
    }
}

/// Portable signal set used by process control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Signal {
    Term,
    Kill,
}

/// Typed failure from sending a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalError {
    InvalidTarget {
        target: u32,
    },
    PermissionDenied {
        target: u32,
        detail: String,
    },
    Io {
        target: u32,
        raw_os_error: Option<i32>,
        detail: String,
    },
    Unsupported {
        detail: String,
    },
}

impl fmt::Display for SignalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget { target } => {
                write!(formatter, "refusing to signal pid/pgid {target}")
            }
            Self::PermissionDenied { target, detail } => {
                write!(formatter, "permission denied signalling {target}: {detail}")
            }
            Self::Io {
                target,
                detail,
                raw_os_error,
            } => {
                write!(formatter, "failed to signal {target}: {detail}")?;
                if let Some(code) = raw_os_error {
                    write!(formatter, " (errno {code})")?;
                }
                Ok(())
            }
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
        }
    }
}

impl std::error::Error for SignalError {}

/// Native process signalling (no external `kill` command).
pub trait ProcessControl: Send + Sync {
    // `pid <= 1` is refused; ESRCH is benign.
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError>;

    // `pgid <= 1` is refused; ESRCH is benign.
    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError>;
}

/// IPv4 address on a `tun<digits>` interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelAddress {
    pub interface: String,
    pub address: std::net::Ipv4Addr,
}

/// Typed failure from network probing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    Unsupported {
        detail: String,
    },
    Io {
        operation: &'static str,
        raw_os_error: Option<i32>,
        detail: String,
    },
}

impl fmt::Display for NetworkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
            Self::Io {
                operation,
                raw_os_error,
                detail,
            } => {
                write!(formatter, "{operation}: {detail}")?;
                if let Some(code) = raw_os_error {
                    write!(formatter, " (errno {code})")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for NetworkError {}

/// Network interface probe (Linux: `getifaddrs`; no `ip` binary required).
pub trait NetworkProbe: Send + Sync {
    fn list_tunnel_addresses(&self) -> Result<Vec<TunnelAddress>, NetworkError>;

    fn tunnel_address(&self) -> Result<Option<TunnelAddress>, NetworkError> {
        Ok(self.list_tunnel_addresses()?.into_iter().next())
    }

    fn tunnel_ipv4(&self) -> Result<Option<std::net::Ipv4Addr>, NetworkError> {
        Ok(self.tunnel_address()?.map(|address| address.address))
    }
}

/// Privilege broker implementation family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivilegeKind {
    Sudo,
    Doas,
    None,
}

impl PrivilegeKind {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sudo => "sudo",
            Self::Doas => "doas",
            Self::None => "none",
        }
    }
}

impl fmt::Display for PrivilegeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Typed failure from privilege elevation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivilegeError {
    CredentialsRequired {
        message: String,
    },
    Unsupported {
        message: String,
    },
    Timeout {
        message: String,
    },
    Failed {
        message: String,
        exit_code: Option<i32>,
    },
    Unavailable {
        message: String,
    },
    InvalidCommand {
        message: String,
    },
    Io {
        message: String,
    },
}

impl PrivilegeError {
    /// Human-readable error message without secrets.
    pub fn message(&self) -> &str {
        match self {
            Self::CredentialsRequired { message }
            | Self::Unsupported { message }
            | Self::Timeout { message }
            | Self::Failed { message, .. }
            | Self::Unavailable { message }
            | Self::InvalidCommand { message }
            | Self::Io { message } => message,
        }
    }

    /// True when the helper specifically requires credentials.
    pub fn requires_credentials(&self) -> bool {
        matches!(self, Self::CredentialsRequired { .. })
    }
}

impl fmt::Display for PrivilegeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for PrivilegeError {}

// Programs must be resolved absolute paths so narrow sudoers rules match; only `authenticate`
// sends a password (on stdin, never logged).
/// Elevation adapter used by the free backend.
pub trait PrivilegeBroker: Send + Sync {
    fn kind(&self) -> PrivilegeKind;

    fn executable(&self) -> Option<&Path>;

    fn supports_password_auth(&self) -> bool;

    // Callers zero the slice afterwards; implementations must not log it or put it in errors.
    fn authenticate(&self, password: &[u8]) -> Result<(), PrivilegeError>;

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError>;

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError>;

    fn prepare_command(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<CommandSpec, PrivilegeError>;

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError;

    fn describe(&self, program: &Path, args: &[String]) -> String;

    fn probe_ready(&self, program: &Path, args: &[String]) -> bool {
        self.run_privileged(Duration::from_secs(10), program, args)
            .is_ok()
    }
}

/// Service managed by a platform service manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    Gpa,
    Gpd,
}

impl Service {
    /// systemd unit name (`gpa.service` or `gpd.service`).
    pub fn unit(self) -> &'static str {
        match self {
            Self::Gpa => "gpa.service",
            Self::Gpd => "gpd.service",
        }
    }

    /// Service name used by OpenRC and runit.
    pub fn base_name(self) -> &'static str {
        match self {
            Self::Gpa => "gpa",
            Self::Gpd => "gpd",
        }
    }

    /// Gpa is a user systemd service; Gpd is a system service.
    pub fn is_user(self) -> bool {
        matches!(self, Self::Gpa)
    }
}

/// Observed service state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Active,
    Inactive,
    Unknown,
    Unavailable,
}

/// Service manager implementation family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceBackendKind {
    Systemd,
    OpenRc,
    Runit,
    None,
}

impl ServiceBackendKind {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::OpenRc => "openrc",
            Self::Runit => "runit",
            Self::None => "none",
        }
    }
}

impl fmt::Display for ServiceBackendKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Typed failure from a service manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    Unsupported {
        service: Option<Service>,
        backend: ServiceBackendKind,
        message: String,
    },
    Unavailable {
        message: String,
    },
    Timeout {
        message: String,
    },
    Failed {
        message: String,
        exit_code: Option<i32>,
    },
    Io {
        message: String,
    },
}

impl ServiceError {
    /// Human-readable error message.
    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { message, .. }
            | Self::Unavailable { message }
            | Self::Timeout { message }
            | Self::Failed { message, .. }
            | Self::Io { message } => message,
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for ServiceError {}

/// Platform service manager adapter.
pub trait ServiceManager: Send + Sync {
    fn backend(&self) -> ServiceBackendKind;

    fn supports(&self, service: Service) -> bool;

    fn is_usable(&self) -> bool;

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError>;

    fn start(&self, service: Service) -> Result<(), ServiceError>;

    fn stop(&self, service: Service) -> Result<(), ServiceError>;
}

/// Host event relevant to keeping a VPN session alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEvent {
    Suspending,
    Resumed,
    NetworkUp,
}

/// Callback receiving [`SystemEvent`]s on a watcher thread.
pub type SystemEventSink = Arc<dyn Fn(SystemEvent) + Send + Sync>;

/// Why a [`SystemEventSource`] cannot watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemEventsUnavailable {
    pub message: String,
}

impl fmt::Display for SystemEventsUnavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SystemEventsUnavailable {}

/// Live subscription; dropping it stops every watcher it started.
pub struct SystemEventWatch {
    /// Human-readable list of what is being watched (e.g. `logind sleep`).
    pub sources: Vec<&'static str>,
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl SystemEventWatch {
    pub fn new(sources: Vec<&'static str>, stop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            sources,
            stop: Some(Box::new(stop)),
        }
    }
}

impl fmt::Debug for SystemEventWatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SystemEventWatch")
            .field("sources", &self.sources)
            .finish_non_exhaustive()
    }
}

impl Drop for SystemEventWatch {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

// With no reachable event bus callers simply run without network/resume reconnects.
/// Suspend/resume and network-availability notifications.
pub trait SystemEventSource: Send + Sync {
    fn watch(&self, sink: SystemEventSink) -> Result<SystemEventWatch, SystemEventsUnavailable>;
}
