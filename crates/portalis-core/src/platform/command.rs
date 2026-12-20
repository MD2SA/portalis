use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StdioConfig {
    #[default]
    Null,
    Piped,
    Inherit,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<OsString, OsString>,
    pub timeout: Duration,
    pub stdin: StdioConfig,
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
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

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

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn stdio(mut self, stdin: StdioConfig) -> Self {
        self.stdin = stdin;
        self
    }

    pub fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = StdioConfig::Piped;
        self.input = input.into();
        self
    }
}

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

#[derive(Debug)]
pub struct SpawnOptions {
    pub process_group: bool,
    pub terminate_on_parent_death: bool,
    pub stdin: SpawnStdio,
    pub stdout: SpawnStdio,
    pub stderr: SpawnStdio,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<OsString, OsString>,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            process_group: false,
            terminate_on_parent_death: false,
            stdin: SpawnStdio::Null,
            stdout: SpawnStdio::Null,
            stderr: SpawnStdio::Null,
            cwd: None,
            env: BTreeMap::new(),
        }
    }
}

impl SpawnOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process_group(mut self, process_group: bool) -> Self {
        self.process_group = process_group;
        self
    }

    pub fn terminate_on_parent_death(mut self, terminate: bool) -> Self {
        self.terminate_on_parent_death = terminate;
        self
    }

    pub fn stdin(mut self, stdio: SpawnStdio) -> Self {
        self.stdin = stdio;
        self
    }

    pub fn stdout(mut self, stdio: SpawnStdio) -> Self {
        self.stdout = stdio;
        self
    }

    pub fn stderr(mut self, stdio: SpawnStdio) -> Self {
        self.stderr = stdio;
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
}

#[derive(Debug)]
pub struct SpawnSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub options: SpawnOptions,
}

impl SpawnSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            options: SpawnOptions::new(),
        }
    }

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

    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn process_group(mut self, process_group: bool) -> Self {
        self.options.process_group = process_group;
        self
    }

    pub fn terminate_on_parent_death(mut self, terminate: bool) -> Self {
        self.options.terminate_on_parent_death = terminate;
        self
    }

    pub fn stdin(mut self, stdio: SpawnStdio) -> Self {
        self.options.stdin = stdio;
        self
    }

    pub fn stdout(mut self, stdio: SpawnStdio) -> Self {
        self.options.stdout = stdio;
        self
    }

    pub fn stderr(mut self, stdio: SpawnStdio) -> Self {
        self.options.stderr = stdio;
        self
    }

    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.options.cwd = Some(cwd.into());
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.options.env.insert(key.into(), value.into());
        self
    }
}

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.status.success()
    }

    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }

    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    pub fn combined_lossy(&self) -> String {
        let mut text = self.stdout_lossy();
        text.push_str(&self.stderr_lossy());
        text
    }
}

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
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. })
    }

    pub fn program(&self) -> &Path {
        match self {
            Self::Timeout { program, .. }
            | Self::NotFound { program }
            | Self::PermissionDenied { program, .. }
            | Self::Spawn { program, .. }
            | Self::Io { program, .. } => program,
        }
    }

    pub fn stderr_lossy(&self) -> String {
        match self {
            Self::Timeout { stderr, .. } => String::from_utf8_lossy(stderr).into_owned(),
            _ => String::new(),
        }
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

pub trait ChildStopper: Send + Sync {
    fn request_stop(&self) -> bool;
}

pub trait ManagedChild: Send {
    fn pid(&self) -> u32;

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>>;

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;

    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    fn wait(&mut self) -> io::Result<ExitStatus>;

    fn terminate(&mut self) -> io::Result<Option<ExitStatus>>;

    fn is_grouped(&self) -> bool;

    fn stop_control(&self) -> Option<Arc<dyn ChildStopper>> {
        None
    }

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

pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, CommandError>;

    fn spawn(&self, spec: &SpawnSpec) -> Result<Box<dyn ManagedChild>, CommandError>;

    fn spawn_detached(&self, spec: &CommandSpec) -> Result<(), CommandError>;
}
