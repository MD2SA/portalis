//! Privilege elevation adapters (`sudo`, `doas`, and an explicit no-op).
//!
//! Selection order: `GP_TUI_PRIVILEGE=sudo|doas|none` override, then resolved
//! `sudo`, then resolved `doas`, then [`NoPrivilegeBroker`]. Invalid override
//! values fall back to automatic selection.
//!
//! Non-interactive invocations pass the resolved absolute target path to the
//! helper (`sudo -n /usr/bin/gpclient ...`) so narrow sudoers rules work even
//! when the helper's secure `PATH` differs from the user's `PATH`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::platform::{
    CommandError, CommandOutput, CommandRunner, CommandSpec, EnvSnapshot, ManagedChild,
    PrivilegeBroker, PrivilegeError, PrivilegeKind, SpawnOptions, SpawnSpec, StdioConfig, ToolId,
    ToolLocator,
};

const AUTH_TIMEOUT: Duration = Duration::from_secs(60);
const RUN_DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// `sudo` adapter preserving `-S -p "" -v` authentication and `-n`
/// non-interactive execution.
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

/// `doas -n` adapter. doas has no in-app password cache validation, so
/// `supports_password_auth` is false and `authenticate` returns Unsupported.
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
            message: "doas does not support in-app password validation; configure passwordless \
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
/// All elevation operations return [`PrivilegeError::Unsupported`] with
/// guidance.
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

/// Select the privilege broker based on `GP_TUI_PRIVILEGE`, resolved `sudo`,
/// resolved `doas`, then [`NoPrivilegeBroker`].
pub fn detect_privilege_broker(
    env: &EnvSnapshot,
    locator: &dyn ToolLocator,
    runner: Arc<dyn CommandRunner>,
) -> Arc<dyn PrivilegeBroker> {
    let requested = env
        .get_lossy("GP_TUI_PRIVILEGE")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());

    match requested.as_deref() {
        Some("none") => Arc::new(NoPrivilegeBroker::new(
            "privilege elevation is disabled (GP_TUI_PRIVILEGE=none); set GP_TUI_PRIVILEGE=sudo \
             or doas, or install sudo/doas",
        )),
        Some("sudo") => match resolve_tool(locator, ToolId::Sudo) {
            Ok(path) => Arc::new(SudoPrivilegeBroker::new(runner, path)),
            Err(error) => Arc::new(NoPrivilegeBroker::new(format!(
                "sudo was requested via GP_TUI_PRIVILEGE=sudo but is unavailable: {error}"
            ))),
        },
        Some("doas") => match resolve_tool(locator, ToolId::Doas) {
            Ok(path) => Arc::new(DoasPrivilegeBroker::new(runner, path)),
            Err(error) => Arc::new(NoPrivilegeBroker::new(format!(
                "doas was requested via GP_TUI_PRIVILEGE=doas but is unavailable: {error}"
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
                "no privilege elevation helper is available (sudo: {}; doas: {}); install sudo \
                 or doas, or set GP_TUI_TOOL_SUDO / GP_TUI_TOOL_DOAS / GP_TUI_PRIVILEGE",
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

fn format_duration_short(duration: Duration) -> String {
    if duration.subsec_nanos() == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{:.3}s", duration.as_secs_f64())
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
mod tests {
    use super::*;
    use crate::platform::linux::command::LinuxCommandRunner;
    use crate::platform::linux::test_support::{
        fake_output, write_fake_executable, FakeRunner, TempDir,
    };
    use crate::platform::linux::tools::LinuxToolLocator;
    use crate::platform::{SpawnStdio, ToolSource};
    use std::ffi::OsStr;
    use std::fs;

    fn locator(path_dir: &Path) -> LinuxToolLocator {
        LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.to_path_buf()])
            .with_common_dirs(Vec::<PathBuf>::new())
            .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
    }

    fn unused_runner() -> Arc<FakeRunner> {
        FakeRunner::new(|_| {
            Err(CommandError::Spawn {
                program: PathBuf::from("unused"),
                raw_os_error: None,
                detail: "unused".to_string(),
            })
        })
    }

    #[test]
    fn selects_sudo_then_doas_then_none_with_override() {
        let bin = TempDir::new("privilege-select");
        let runner: Arc<dyn CommandRunner> = unused_runner();

        // Only doas.
        let doas_path = write_fake_executable(bin.path(), "doas");
        let broker =
            detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::Doas);
        assert_eq!(broker.executable(), Some(doas_path.as_path()));
        assert!(!broker.supports_password_auth());
        assert!(!broker.probe_ready(Path::new("/bin/true"), &[]));

        // Both: sudo wins.
        let sudo_path = write_fake_executable(bin.path(), "sudo");
        let broker =
            detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::Sudo);
        assert_eq!(broker.executable(), Some(sudo_path.as_path()));
        assert!(broker.supports_password_auth());

        // Overrides.
        let env = EnvSnapshot::new().with("GP_TUI_PRIVILEGE", "doas");
        let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::Doas);

        let env = EnvSnapshot::new().with("GP_TUI_PRIVILEGE", "none");
        let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::None);
        assert_eq!(broker.executable(), None);
        assert!(!broker.supports_password_auth());

        // Unknown override falls back to automatic selection.
        let env = EnvSnapshot::new().with("GP_TUI_PRIVILEGE", "bogus");
        let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::Sudo);

        // An explicit override does not fall back to the other helper.
        let empty = TempDir::new("privilege-select-empty");
        write_fake_executable(empty.path(), "doas");
        let env = EnvSnapshot::new().with("GP_TUI_PRIVILEGE", "sudo");
        let broker = detect_privilege_broker(&env, &locator(empty.path()), runner.clone());
        assert_eq!(broker.kind(), PrivilegeKind::None);
        let error = broker
            .run_privileged(Duration::from_secs(1), Path::new("/bin/true"), &[])
            .unwrap_err();
        assert!(matches!(error, PrivilegeError::Unsupported { .. }));
        assert!(error.message().contains("sudo"));
    }

    #[test]
    fn no_helper_returns_unavailable_guidance() {
        let bin = TempDir::new("privilege-none");
        let runner: Arc<dyn CommandRunner> = unused_runner();
        let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner);
        assert_eq!(broker.kind(), PrivilegeKind::None);
        assert!(broker.executable().is_none());
        assert!(!broker.supports_password_auth());
        let error = broker
            .authenticate(b"secret")
            .expect_err("no broker should reject authentication");
        assert!(matches!(error, PrivilegeError::Unsupported { .. }));
        assert!(error.message().contains("sudo"));
        assert!(error.message().contains("doas"));
        assert!(!error.message().contains("secret"));
        let prepared = broker
            .prepare_command(Path::new("/bin/true"), &[])
            .unwrap_err();
        assert!(matches!(prepared, PrivilegeError::Unsupported { .. }));
        assert_eq!(
            broker
                .classify_failure(&fake_output(1, "", "boom"))
                .message(),
            error.message()
        );
        assert_eq!(
            broker.describe(Path::new("/usr/bin/gpclient"), &["disconnect".to_string()]),
            "/usr/bin/gpclient disconnect"
        );
    }

    #[test]
    fn sudo_authenticate_passes_password_on_stdin_and_checks_flags() {
        let runner = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
        let broker = SudoPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/sudo"));
        broker.authenticate(b"secret").expect("auth ok");

        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        let spec = &calls[0];
        assert_eq!(spec.program, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            spec.args,
            vec![
                OsString::from("-S"),
                OsString::from("-p"),
                OsString::from(""),
                OsString::from("-v"),
            ]
        );
        assert_eq!(spec.stdin, StdioConfig::Piped);
        assert_eq!(spec.input, b"secret\n");
        assert_eq!(spec.timeout, Duration::from_secs(60));
        assert_eq!(
            spec.env.get(OsStr::new("LC_ALL")),
            Some(&OsString::from("C"))
        );
        // Debug output must not leak the password bytes.
        assert!(!format!("{spec:?}").contains("secret"));
    }

    #[test]
    fn sudo_authenticate_reports_failed_and_timeout() {
        let runner = FakeRunner::new(|_| Ok(fake_output(1, "", "Sorry, try again.")));
        let broker = SudoPrivilegeBroker::new(runner, PathBuf::from("/usr/bin/sudo"));
        let error = broker.authenticate(b"wrong").unwrap_err();
        match error {
            PrivilegeError::Failed { message, exit_code } => {
                assert!(message.contains("Sorry, try again."));
                assert_eq!(exit_code, Some(1));
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let empty_stderr = FakeRunner::new(|_| Ok(fake_output(1, "", "")));
        let broker = SudoPrivilegeBroker::new(empty_stderr, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            broker.authenticate(b"wrong").unwrap_err().message(),
            "sudo authentication failed"
        );

        let timeout = FakeRunner::new(|spec| {
            Err(CommandError::Timeout {
                program: spec.program.clone(),
                timeout: spec.timeout,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        let broker = SudoPrivilegeBroker::new(timeout, PathBuf::from("/usr/bin/sudo"));
        let error = broker.authenticate(b"pw").unwrap_err();
        assert!(matches!(error, PrivilegeError::Timeout { .. }));
        assert_eq!(error.message(), "sudo authentication timed out after 60s");
    }

    #[test]
    fn sudo_run_privileged_requires_absolute_program_and_uses_n() {
        let runner = FakeRunner::new(|_| Ok(fake_output(0, "ok", "")));
        let broker = SudoPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/sudo"));

        let relative = broker
            .run_privileged(
                Duration::from_secs(5),
                Path::new("gpclient"),
                &["disconnect".to_string()],
            )
            .unwrap_err();
        assert!(matches!(relative, PrivilegeError::InvalidCommand { .. }));
        assert!(runner.calls().is_empty());

        let output = broker
            .run_privileged(
                Duration::from_secs(5),
                Path::new("/opt/vendor/gpclient"),
                &["disconnect".to_string()],
            )
            .expect("successful elevated run");
        assert_eq!(output.stdout_lossy(), "ok");
        let calls = runner.calls();
        assert_eq!(calls.len(), 1);
        let spec = &calls[0];
        assert_eq!(spec.program, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            spec.args,
            vec![
                OsString::from("-n"),
                OsString::from("/opt/vendor/gpclient"),
                OsString::from("disconnect"),
            ]
        );
        assert_eq!(spec.timeout, Duration::from_secs(5));
        assert_eq!(
            spec.env.get(OsStr::new("LC_ALL")),
            Some(&OsString::from("C"))
        );
        assert_eq!(
            broker.describe(
                Path::new("/opt/vendor/gpclient"),
                &["disconnect".to_string()]
            ),
            "/usr/bin/sudo -n /opt/vendor/gpclient disconnect"
        );
    }

    #[test]
    fn sudo_classifies_password_required_and_other_failures() {
        let runner = FakeRunner::new(|_| Ok(fake_output(1, "", "sudo: a password is required\n")));
        let broker = SudoPrivilegeBroker::new(runner, PathBuf::from("/usr/bin/sudo"));
        let error = broker
            .run_privileged(Duration::from_secs(5), Path::new("/bin/true"), &[])
            .unwrap_err();
        match error {
            PrivilegeError::CredentialsRequired { message } => {
                assert!(message.contains("password is required"))
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let failed = broker.classify_failure(&fake_output(1, "", "policy denied"));
        match failed {
            PrivilegeError::Failed { message, exit_code } => {
                assert_eq!(message, "policy denied");
                assert_eq!(exit_code, Some(1));
            }
            other => panic!("unexpected error: {other:?}"),
        }
        let empty = broker.classify_failure(&fake_output(2, "", ""));
        assert!(matches!(empty, PrivilegeError::Failed { .. }));
        assert!(empty.message().contains("2"));

        let combined = broker.classify_failure(&fake_output(
            1,
            "cmd stdout\n",
            "\x1b[31msudo: a password is required\x1b[0m\n",
        ));
        assert!(matches!(
            combined,
            PrivilegeError::CredentialsRequired { .. }
        ));
    }

    #[test]
    fn doas_is_noninteractive_only_and_does_not_pretend_password_support() {
        let runner = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
        let broker = DoasPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/doas"));
        assert_eq!(broker.kind(), PrivilegeKind::Doas);
        assert!(!broker.supports_password_auth());
        let error = broker.authenticate(b"secret").unwrap_err();
        assert!(matches!(error, PrivilegeError::Unsupported { .. }));
        assert!(!error.message().contains("secret"));

        broker
            .run_privileged(
                Duration::from_secs(7),
                Path::new("/usr/bin/gpclient"),
                &["connect".to_string()],
            )
            .expect("doas run succeeds");
        let calls = runner.calls();
        assert_eq!(
            calls[0].args,
            vec![
                OsString::from("-n"),
                OsString::from("/usr/bin/gpclient"),
                OsString::from("connect"),
            ]
        );
        assert_eq!(calls[0].timeout, Duration::from_secs(7));
        assert_eq!(
            broker.describe(Path::new("/usr/bin/gpclient"), &["connect".to_string()]),
            "/usr/bin/doas -n /usr/bin/gpclient connect"
        );

        let failure = broker.classify_failure(&fake_output(1, "", "doas: Authentication failed"));
        assert!(matches!(
            failure,
            PrivilegeError::CredentialsRequired { .. }
        ));
        let failed = broker.classify_failure(&fake_output(1, "", "doas: not allowed"));
        assert!(matches!(failed, PrivilegeError::Failed { .. }));
    }

    #[test]
    fn spawn_privileged_builds_elevated_spec_and_uses_real_runner() {
        // Fake runner records the spawned argv (its spawn itself fails).
        let fake = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
        let broker = SudoPrivilegeBroker::new(fake.clone(), PathBuf::from("/usr/bin/sudo"));
        let result = broker.spawn_privileged(
            Path::new("/usr/bin/gpclient"),
            &["connect".to_string()],
            SpawnOptions::new().process_group(true),
        );
        assert!(matches!(result, Err(PrivilegeError::Io { .. })));
        let spawn_calls = fake.spawn_calls();
        assert_eq!(spawn_calls.len(), 1);
        assert_eq!(spawn_calls[0].0, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            spawn_calls[0].1,
            vec![
                OsString::from("-n"),
                OsString::from("/usr/bin/gpclient"),
                OsString::from("connect"),
            ]
        );

        // Real runner + fake sudo script to verify stdin, log redirection and
        // process group setup end-to-end.
        let dir = TempDir::new("privilege-spawn");
        let fake_sudo = dir.write_script(
            "sudo",
            "if [ \"$1\" = \"-n\" ]; then shift; fi\nexec \"$@\"",
        );
        let log_path = dir.join("gpclient.log");
        let log = fs::File::create(&log_path).unwrap();
        let runner: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let broker = SudoPrivilegeBroker::new(runner, fake_sudo);
        let mut options = SpawnOptions::new()
            .process_group(true)
            .stdin(SpawnStdio::Piped)
            .stdout(SpawnStdio::File(log));
        options.stderr = SpawnStdio::Null;
        let mut child = broker
            .spawn_privileged(
                Path::new("/bin/sh"),
                &[
                    "-c".to_string(),
                    "IFS= read -r line; printf 'got:%s' \"$line\"".to_string(),
                ],
                options,
            )
            .expect("spawn privileged child");
        let pid = child.pid();
        assert!(child.is_grouped());
        // SAFETY: getpgid takes a pid and has no side effects.
        assert_eq!(
            unsafe { libc::getpgid(pid as libc::pid_t) },
            pid as libc::pid_t
        );
        child.write_stdin(b"cookie\n").expect("write cookie");
        assert!(child.wait().expect("wait child").success());
        let text = fs::read_to_string(&log_path).unwrap();
        assert_eq!(text, "got:cookie");
    }

    #[test]
    fn selection_uses_resolved_source_paths() {
        let bin = TempDir::new("privilege-source");
        let sudo_path = write_fake_executable(bin.path(), "sudo");
        let locator = locator(bin.path());
        let resolved = locator.resolve(ToolId::Sudo).unwrap();
        assert_eq!(resolved.source, ToolSource::Path);
        let runner: Arc<dyn CommandRunner> = unused_runner();
        let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator, runner);
        assert_eq!(broker.executable(), Some(sudo_path.as_path()));
    }
}
