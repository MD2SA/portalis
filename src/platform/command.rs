use super::*;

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

    /// Ask the child to stop gracefully through its control channel.
    /// Returns true when the request was delivered; default: unsupported.
    fn request_stop(&mut self) -> bool {
        false
    }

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
