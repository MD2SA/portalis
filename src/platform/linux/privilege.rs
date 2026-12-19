//! Privilege elevation adapters (`sudo`, `doas`, and an explicit no-op).
//!

// Non-interactive calls pass the resolved absolute target path so narrow sudoers rules match even
// when the helper's secure PATH differs.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::platform::{
    format_duration_short, CommandError, CommandOutput, CommandRunner, CommandSpec, EnvSnapshot,
    ManagedChild, PrivilegeBroker, PrivilegeError, PrivilegeKind, SpawnOptions, SpawnSpec,
    StdioConfig, ToolId, ToolLocator,
};

const AUTH_TIMEOUT: Duration = Duration::from_secs(60);
const RUN_DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// `sudo` adapter preserving `-S -p "" -v` authentication and `-n`.
pub struct SudoPrivilegeBroker {
    runner: Arc<dyn CommandRunner>,
    sudo: PathBuf,
}

impl SudoPrivilegeBroker {
    /// Create a sudo adapter using a resolved `sudo` path.
    pub fn new(runner: Arc<dyn CommandRunner>, sudo: PathBuf) -> Self {
        Self { runner, sudo }
    }

    /// Classify a nonzero sudo output (password-required vs failed).
    pub fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        let message =
            combined_message(output).unwrap_or_else(|| format!("sudo failed ({})", output.status));
        if sudo_needs_password_message(&message) {
            PrivilegeError::CredentialsRequired { message }
        } else {
            PrivilegeError::Failed {
                message,
                exit_code: output.status.code(),
            }
        }
    }

    fn elevated_args(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<Vec<OsString>, PrivilegeError> {
        elevated_args(program, args)
    }
}

impl PrivilegeBroker for SudoPrivilegeBroker {
    fn kind(&self) -> PrivilegeKind {
        PrivilegeKind::Sudo
    }

    fn executable(&self) -> Option<&Path> {
        Some(&self.sudo)
    }

    fn supports_password_auth(&self) -> bool {
        true
    }

    fn authenticate(&self, password: &[u8]) -> Result<(), PrivilegeError> {
        let mut input = Vec::with_capacity(password.len() + 1);
        input.extend_from_slice(password);
        input.push(b'\n');
        let mut spec = CommandSpec::new(&self.sudo)
            .args(["-S", "-p", "", "-v"])
            .timeout(AUTH_TIMEOUT)
            .input(input)
            .env("LC_ALL", "C");
        let result = self.runner.run(&spec);
        // Wipe our copy of the password even when the helper failed to spawn.
        spec.input.fill(0);
        let output = result.map_err(|error| map_command_error(error, "sudo authentication"))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = clean_output(&output.stderr_lossy()).trim().to_string();
        let message = if stderr.is_empty() {
            "sudo authentication failed".to_string()
        } else {
            stderr
        };
        Err(PrivilegeError::Failed {
            message,
            exit_code: output.status.code(),
        })
    }

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError> {
        let mut spec = self.prepare_command(program, args)?;
        spec.timeout = timeout;
        let output = self
            .runner
            .run(&spec)
            .map_err(|error| map_command_error(error, "sudo command"))?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(self.classify_failure(&output))
        }
    }

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
        let argv = self.elevated_args(program, args)?;
        spawn_helper(&*self.runner, &self.sudo, argv, options)
    }

    fn prepare_command(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<CommandSpec, PrivilegeError> {
        let argv = self.elevated_args(program, args)?;
        Ok(CommandSpec::new(&self.sudo)
            .arg("-n")
            .args(argv)
            .timeout(RUN_DEFAULT_TIMEOUT)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C"))
    }

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        SudoPrivilegeBroker::classify_failure(self, output)
    }

    fn describe(&self, program: &Path, args: &[String]) -> String {
        describe_command(&self.sudo, "-n", program, args)
    }
}

// doas has no in-app password cache validation.
pub struct DoasPrivilegeBroker {
    runner: Arc<dyn CommandRunner>,
    doas: PathBuf,
}

impl DoasPrivilegeBroker {
    /// Create a `doas -n` adapter using a resolved `doas` path.
    pub fn new(runner: Arc<dyn CommandRunner>, doas: PathBuf) -> Self {
        Self { runner, doas }
    }

    /// Classify a nonzero doas output (authentication vs other failure).
    pub fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        let message =
            combined_message(output).unwrap_or_else(|| format!("doas failed ({})", output.status));
        let lower = message.to_ascii_lowercase();
        if lower.contains("password") || lower.contains("authentication failed") {
            PrivilegeError::CredentialsRequired { message }
        } else {
            PrivilegeError::Failed {
                message,
                exit_code: output.status.code(),
            }
        }
    }

    fn elevated_args(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<Vec<OsString>, PrivilegeError> {
        elevated_args(program, args)
    }
}

impl PrivilegeBroker for DoasPrivilegeBroker {
    fn kind(&self) -> PrivilegeKind {
        PrivilegeKind::Doas
    }

    fn executable(&self) -> Option<&Path> {
        Some(&self.doas)
    }

    fn supports_password_auth(&self) -> bool {
        false
    }

    fn authenticate(&self, _password: &[u8]) -> Result<(), PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: "doas does not support in-app password validation. Configure passwordless \
                      doas rules or use sudo"
                .to_string(),
        })
    }

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError> {
        let mut spec = self.prepare_command(program, args)?;
        spec.timeout = timeout;
        let output = self
            .runner
            .run(&spec)
            .map_err(|error| map_command_error(error, "doas command"))?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(self.classify_failure(&output))
        }
    }

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
        let argv = self.elevated_args(program, args)?;
        spawn_helper(&*self.runner, &self.doas, argv, options)
    }

    fn prepare_command(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<CommandSpec, PrivilegeError> {
        let argv = self.elevated_args(program, args)?;
        Ok(CommandSpec::new(&self.doas)
            .arg("-n")
            .args(argv)
            .timeout(RUN_DEFAULT_TIMEOUT)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C"))
    }

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        DoasPrivilegeBroker::classify_failure(self, output)
    }

    fn describe(&self, program: &Path, args: &[String]) -> String {
        describe_command(&self.doas, "-n", program, args)
    }
}

/// Fallback when no privilege helper is available (or explicitly disabled).
pub struct NoPrivilegeBroker {
    guidance: String,
}

impl NoPrivilegeBroker {
    /// Create a no-op broker whose errors carry `guidance`.
    pub fn new(guidance: impl Into<String>) -> Self {
        Self {
            guidance: guidance.into(),
        }
    }

    /// Guidance explaining why privilege elevation is unavailable.
    pub fn guidance(&self) -> &str {
        &self.guidance
    }

    /// Always returns an Unsupported error carrying the guidance.
    pub fn classify_failure(&self, _output: &CommandOutput) -> PrivilegeError {
        PrivilegeError::Unsupported {
            message: self.guidance.clone(),
        }
    }
}

impl PrivilegeBroker for NoPrivilegeBroker {
    fn kind(&self) -> PrivilegeKind {
        PrivilegeKind::None
    }

    fn executable(&self) -> Option<&Path> {
        None
    }

    fn supports_password_auth(&self) -> bool {
        false
    }

    fn authenticate(&self, _password: &[u8]) -> Result<(), PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: self.guidance.clone(),
        })
    }

    fn run_privileged(
        &self,
        _timeout: Duration,
        _program: &Path,
        _args: &[String],
    ) -> Result<CommandOutput, PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: self.guidance.clone(),
        })
    }

    fn spawn_privileged(
        &self,
        _program: &Path,
        _args: &[String],
        _options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: self.guidance.clone(),
        })
    }

    fn prepare_command(
        &self,
        _program: &Path,
        _args: &[String],
    ) -> Result<CommandSpec, PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: self.guidance.clone(),
        })
    }

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        NoPrivilegeBroker::classify_failure(self, output)
    }

    fn describe(&self, program: &Path, args: &[String]) -> String {
        plain_command(program, args)
    }
}

/// Select the privilege broker based on `PORTALIS_PRIVILEGE`, resolved `sudo`, resolved `doas`, then [`NoPrivilegeBroker`].
pub fn detect_privilege_broker(
    env: &EnvSnapshot,
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Arc<dyn PrivilegeBroker> {
    let requested = env
        .get_lossy("PORTALIS_PRIVILEGE")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());

    match requested.as_deref() {
        Some("none") => Arc::new(NoPrivilegeBroker::new(
            "privilege elevation is disabled (PORTALIS_PRIVILEGE=none). Set PORTALIS_PRIVILEGE=sudo \
             or doas, or install sudo/doas",
        )),
        Some("sudo") => match resolve_tool(locator, ToolId::Sudo) {
            Ok(path) => Arc::new(SudoPrivilegeBroker::new(runner, path)),
            Err(error) => Arc::new(NoPrivilegeBroker::new(format!(
                "sudo was requested via PORTALIS_PRIVILEGE=sudo but is unavailable: {error}"
            ))),
        },
        Some("doas") => match resolve_tool(locator, ToolId::Doas) {
            Ok(path) => Arc::new(DoasPrivilegeBroker::new(runner, path)),
            Err(error) => Arc::new(NoPrivilegeBroker::new(format!(
                "doas was requested via PORTALIS_PRIVILEGE=doas but is unavailable: {error}"
            ))),
        },
        _ => {
            let sudo = resolve_tool(locator, ToolId::Sudo);
            if let Ok(path) = sudo {
                return Arc::new(SudoPrivilegeBroker::new(runner, path));
            }
            let doas = resolve_tool(locator, ToolId::Doas);
            if let Ok(path) = doas {
                return Arc::new(DoasPrivilegeBroker::new(runner, path));
            }
            let sudo_error = sudo.err().map(|error| error.to_string());
            let doas_error = doas.err().map(|error| error.to_string());
            Arc::new(NoPrivilegeBroker::new(format!(
                "no privilege elevation helper is available (sudo: {}, doas: {}). Install sudo \
                 or doas, or set PORTALIS_TOOL_SUDO / PORTALIS_TOOL_DOAS / PORTALIS_PRIVILEGE",
                sudo_error.unwrap_or_else(|| "unavailable".to_string()),
                doas_error.unwrap_or_else(|| "unavailable".to_string())
            )))
        }
    }
}

fn resolve_tool(locator: &dyn ToolLocator, tool: ToolId) -> Result<PathBuf, String> {
    let resolved = locator.resolve(tool).map_err(|error| error.to_string())?;
    if !resolved.path.is_absolute() {
        return Err(format!(
            "resolved path {} is not absolute",
            resolved.path.display()
        ));
    }
    Ok(resolved.path)
}

fn elevated_args(program: &Path, args: &[String]) -> Result<Vec<OsString>, PrivilegeError> {
    if !program.is_absolute() {
        return Err(PrivilegeError::InvalidCommand {
            message: format!(
                "privileged command must be an absolute path: {}",
                program.display()
            ),
        });
    }
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(program.as_os_str().to_os_string());
    argv.extend(args.iter().map(OsString::from));
    Ok(argv)
}

fn spawn_helper(
    runner: &dyn CommandRunner,
    helper: &Path,
    argv: Vec<OsString>,
    options: SpawnOptions,
) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
    let mut spawn = SpawnSpec::new(helper).arg("-n").args(argv);
    spawn.options = options;
    if !spawn
        .options
        .env
        .keys()
        .any(|key| key.as_os_str() == std::ffi::OsStr::new("LC_ALL"))
    {
        spawn
            .options
            .env
            .insert(OsString::from("LC_ALL"), OsString::from("C"));
    }
    runner
        .spawn(&spawn)
        .map_err(|error| map_command_error(error, "privileged spawn"))
}

fn map_command_error(error: CommandError, action: &str) -> PrivilegeError {
    match error {
        CommandError::Timeout { timeout, .. } => PrivilegeError::Timeout {
            message: format!(
                "{action} timed out after {}",
                format_duration_short(timeout)
            ),
        },
        CommandError::NotFound { program } => PrivilegeError::Unavailable {
            message: format!("{action} helper not found: {}", program.display()),
        },
        CommandError::PermissionDenied { program, detail } => PrivilegeError::Unavailable {
            message: format!(
                "{action} helper {} cannot be executed: {detail}",
                program.display()
            ),
        },
        CommandError::Spawn {
            program, detail, ..
        } => PrivilegeError::Io {
            message: format!("failed to run {action} ({}): {detail}", program.display()),
        },
        CommandError::Io {
            program,
            operation,
            detail,
            ..
        } => PrivilegeError::Io {
            message: format!("{operation} {action} ({}): {detail}", program.display()),
        },
    }
}

fn combined_message(output: &CommandOutput) -> Option<String> {
    let mut text = clean_output(&output.stdout_lossy());
    text.push_str(&clean_output(&output.stderr_lossy()));
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn clean_output(input: &str) -> String {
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

fn sudo_needs_password_message(message: &str) -> bool {
    message
        .to_ascii_lowercase()
        .contains("password is required")
}

fn describe_command(helper: &Path, flag: &str, program: &Path, args: &[String]) -> String {
    let mut text = format!("{} {flag} {}", helper.display(), program.display());
    for arg in args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

fn plain_command(program: &Path, args: &[String]) -> String {
    let mut text = program.display().to_string();
    for arg in args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

#[cfg(test)]
mod tests;
