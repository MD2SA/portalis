//! Linux command execution with deadlines, process groups, and managed children.
//!
//! No external `timeout` or `kill` commands are used; deadlines and group
//! termination are implemented in Rust and native `libc` signals.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::platform::linux::process::{proc_state_char, raw_signal_group, raw_signal_pid};
use crate::platform::linux::tools::is_executable_file;
use crate::platform::{
    CommandError, CommandOutput, CommandRunner, CommandSpec, EnvSnapshot, ManagedChild, Signal,
    SpawnSpec, StdioConfig,
};

/// Capture-drain grace after a child exits or is killed. A helper that inherited
/// pipes can otherwise hold them open indefinitely; readers are detached after
/// this grace instead of blocking the caller.
const READER_GRACE: Duration = Duration::from_millis(250);
/// Grace for the stdin writer thread once the child has exited.
const WRITER_GRACE: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Linux [`CommandRunner`] based on `std::process::Command` and `libc`.
#[derive(Debug, Clone)]
pub struct LinuxCommandRunner {
    term_grace: Duration,
}

impl LinuxCommandRunner {
    /// Default TERM-to-KILL grace period for timeouts and termination.
    pub const DEFAULT_TERM_GRACE: Duration = Duration::from_millis(500);

    /// Create a runner with the default 500 ms TERM grace period.
    pub fn new() -> Self {
        Self {
            term_grace: Self::DEFAULT_TERM_GRACE,
        }
    }

    /// Construct a runner with a custom TERM grace period (tests/lifecycle).
    pub fn with_term_grace(term_grace: Duration) -> Self {
        Self { term_grace }
    }

    /// Check whether `program` is an executable file (or a bare name on the
    /// current process `PATH`).
    pub fn command_exists(&self, program: &Path) -> bool {
        command_exists(program)
    }
}

impl Default for LinuxCommandRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRunner for LinuxCommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, CommandError> {
        let mut command = build_command(&spec.program, &spec.args, spec.cwd.as_deref(), &spec.env);
        command.stdin(match spec.stdin {
            StdioConfig::Null => Stdio::null(),
            StdioConfig::Piped => Stdio::piped(),
            StdioConfig::Inherit => Stdio::inherit(),
        });
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.process_group(0);

        let raw_child = spawn_retrying_text_busy(&mut command)
            .map_err(|error| map_spawn_error(&spec.program, error))?;
        let mut child = LinuxChild::new(raw_child, true, self.term_grace);

        let (stdout_buffer, stdout_done) = capture_reader(child.take_stdout());
        let (stderr_buffer, stderr_done) = capture_reader(child.take_stderr());
        let writer_rx = if spec.stdin == StdioConfig::Piped {
            child
                .take_stdin()
                .map(|stdin| spawn_stdin_writer(stdin, spec.input.clone()))
        } else {
            None
        };

        let deadline = Instant::now() + spec.timeout;
        let mut timed_out = false;
        let mut wait_error: Option<io::Error> = None;
        let mut exited_status: Option<ExitStatus> = None;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exited_status = Some(status);
                    break;
                }
                Ok(None) => {
                    let now = Instant::now();
                    if now >= deadline {
                        timed_out = true;
                        if let Err(error) = child.terminate() {
                            wait_error = Some(error);
                        }
                        break;
                    }
                    thread::sleep((deadline - now).min(POLL_INTERVAL));
                }
                Err(error) => {
                    let _ = child.terminate();
                    wait_error = Some(error);
                    break;
                }
            }
        }

        let capture_deadline = Instant::now() + READER_GRACE;
        let stdout = collect_capture(&stdout_buffer, &stdout_done, capture_deadline);
        let stderr = collect_capture(&stderr_buffer, &stderr_done, capture_deadline);
        let write_error = collect_writer(writer_rx);

        if let Some(error) = wait_error {
            return Err(map_io_error(&spec.program, "waiting for child", error));
        }
        if timed_out {
            return Err(CommandError::Timeout {
                program: spec.program.clone(),
                timeout: spec.timeout,
                stdout,
                stderr,
            });
        }
        let status = exited_status.expect("non-timeout wait loop exits with a status");
        if let Some(error) = write_error {
            return Err(map_io_error(&spec.program, "writing stdin", error));
        }
        Ok(CommandOutput {
            status,
            stdout,
            stderr,
        })
    }

    fn spawn(&self, spec: &SpawnSpec) -> Result<Box<dyn ManagedChild>, CommandError> {
        let mut command = build_command(
            &spec.program,
            &spec.args,
            spec.options.cwd.as_deref(),
            &spec.options.env,
        );
        let stdin = spec
            .options
            .stdin
            .to_stdio()
            .map_err(|error| map_stdio_error(&spec.program, error))?;
        let stdout = spec
            .options
            .stdout
            .to_stdio()
            .map_err(|error| map_stdio_error(&spec.program, error))?;
        let stderr = spec
            .options
            .stderr
            .to_stdio()
            .map_err(|error| map_stdio_error(&spec.program, error))?;
        command.stdin(stdin).stdout(stdout).stderr(stderr);
        if spec.options.process_group {
            command.process_group(0);
        }

        let child = spawn_retrying_text_busy(&mut command)
            .map_err(|error| map_spawn_error(&spec.program, error))?;
        Ok(Box::new(LinuxChild::new(
            child,
            spec.options.process_group,
            self.term_grace,
        )))
    }
}

/// A spawned Linux child with optional process-group ownership.
///
/// Dropping it terminates and reaps the child (and its group when grouped).
/// Use [`ManagedChild::terminate`] or [`ManagedChild::wait`] explicitly when
/// the exit status matters.
pub struct LinuxChild {
    child: Option<Child>,
    pid: u32,
    grouped: bool,
    reaped: Option<ExitStatus>,
    term_grace: Duration,
}

impl LinuxChild {
    /// Wrap an already-spawned `std::process::Child` using the default grace.
    /// Set `grouped` when the child was spawned as a process-group leader.
    pub fn from_std_child(child: Child, grouped: bool) -> Self {
        Self::new(child, grouped, LinuxCommandRunner::DEFAULT_TERM_GRACE)
    }

    fn new(child: Child, grouped: bool, term_grace: Duration) -> Self {
        let pid = child.id();
        Self {
            child: Some(child),
            pid,
            grouped,
            reaped: None,
            term_grace,
        }
    }

    fn wait_until_zombie_or_gone(&self, pid: u32) {
        let deadline = Instant::now() + self.term_grace;
        while Instant::now() < deadline && !matches!(proc_state_char(pid), Some('Z') | None) {
            thread::sleep(POLL_INTERVAL);
        }
    }
}

impl ManagedChild for LinuxChild {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.child
            .as_mut()?
            .stdin
            .take()
            .map(|stdin| Box::new(stdin) as Box<dyn Write + Send>)
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .as_mut()?
            .stdout
            .take()
            .map(|stdout| Box::new(stdout) as Box<dyn Read + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .as_mut()?
            .stderr
            .take()
            .map(|stderr| Box::new(stderr) as Box<dyn Read + Send>)
    }

    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.reaped {
            return Ok(Some(status));
        }
        if self.grouped && matches!(proc_state_char(self.pid), Some('Z')) {
            // The group leader exited but is still a zombie. Terminate any
            // surviving background group members before reaping it, otherwise
            // the pid/pgid could be recycled while helpers are still alive.
            return self.terminate();
        }
        self.reap_direct()
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.reaped {
            return Ok(status);
        }
        if !self.grouped {
            let Some(child) = self.child.as_mut() else {
                return Err(io::Error::other("child already reaped"));
            };
            let status = child.wait()?;
            self.reaped = Some(status);
            return Ok(status);
        }
        // Grouped wait polls try_wait so a zombie leader triggers group
        // cleanup before reaping.
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn terminate(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.reaped {
            return Ok(Some(status));
        }
        if self.child.is_none() {
            return Ok(None);
        }
        let pid = self.pid;
        let initial_state = proc_state_char(pid);
        if self.grouped {
            if !matches!(initial_state, Some('Z') | None) {
                let _ = raw_signal_group(pid, Signal::Term);
                self.wait_until_zombie_or_gone(pid);
                let _ = raw_signal_group(pid, Signal::Kill);
            } else if matches!(initial_state, Some('Z')) {
                // Leader exited but is still a zombie: its pgid is still
                // allocated, so kill surviving group members before reaping.
                let _ = raw_signal_group(pid, Signal::Kill);
            }
        } else if !matches!(initial_state, Some('Z') | None) {
            let _ = raw_signal_pid(pid, Signal::Term);
            self.wait_until_zombie_or_gone(pid);
            let _ = raw_signal_pid(pid, Signal::Kill);
        }

        if let Some(status) = self.reap_direct()? {
            return Ok(Some(status));
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        // Fallback if group signalling was unavailable or the leader survived.
        let _ = child.kill();
        let status = child.wait()?;
        self.reaped = Some(status);
        Ok(Some(status))
    }

    fn is_grouped(&self) -> bool {
        self.grouped
    }

    fn into_std_child(mut self: Box<Self>) -> Result<Child, String> {
        if self.reaped.is_some() {
            return Err("child has already been reaped".to_string());
        }
        self.child
            .take()
            .ok_or_else(|| "child handle is no longer available".to_string())
    }
}

impl LinuxChild {
    fn reap_direct(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.reaped {
            return Ok(Some(status));
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        match child.try_wait()? {
            Some(status) => {
                self.reaped = Some(status);
                Ok(Some(status))
            }
            None => Ok(None),
        }
    }
}

impl Drop for LinuxChild {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

fn build_command(
    program: &Path,
    args: &[OsString],
    cwd: Option<&Path>,
    env: &BTreeMap<OsString, OsString>,
) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let has_lc_all = env
        .keys()
        .any(|key| key.as_os_str() == OsStr::new("LC_ALL"));
    if !has_lc_all {
        command.env("LC_ALL", "C");
    }
    for (key, value) in env {
        command.env(key, value);
    }
    command
}

/// Spawn `command`, retrying briefly on `ETXTBSY` ("Text file busy").
///
/// Linux refuses to `exec` a file that any process still has open for writing.
/// When a helper script was just written (package install, wrapper generation,
/// tests) and another thread forks concurrently, the forked child inherits the
/// write descriptor until its own `exec` closes it, so the first attempt can
/// fail spuriously. The condition clears within milliseconds.
fn spawn_retrying_text_busy(command: &mut Command) -> io::Result<Child> {
    const ETXTBSY: i32 = 26;
    const ATTEMPTS: u32 = 20;
    let mut attempt = 0;
    loop {
        match command.spawn() {
            Err(error) if error.raw_os_error() == Some(ETXTBSY) && attempt < ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(5 * u64::from(attempt)));
            }
            result => return result,
        }
    }
}

fn map_spawn_error(program: &Path, error: io::Error) -> CommandError {
    match error.kind() {
        io::ErrorKind::NotFound => CommandError::NotFound {
            program: program.to_path_buf(),
        },
        io::ErrorKind::PermissionDenied => CommandError::PermissionDenied {
            program: program.to_path_buf(),
            detail: error.to_string(),
        },
        _ => CommandError::Spawn {
            program: program.to_path_buf(),
            raw_os_error: error.raw_os_error(),
            detail: error.to_string(),
        },
    }
}

fn map_stdio_error(program: &Path, error: io::Error) -> CommandError {
    CommandError::Io {
        program: program.to_path_buf(),
        operation: "configuring stdio",
        raw_os_error: error.raw_os_error(),
        detail: error.to_string(),
    }
}

fn map_io_error(program: &Path, operation: &'static str, error: io::Error) -> CommandError {
    CommandError::Io {
        program: program.to_path_buf(),
        operation,
        raw_os_error: error.raw_os_error(),
        detail: error.to_string(),
    }
}

fn capture_reader(reader: Option<Box<dyn Read + Send>>) -> (Arc<Mutex<Vec<u8>>>, Receiver<()>) {
    let buffer = Arc::new(Mutex::new(Vec::new()));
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
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                let _ = done_tx.send(());
            });
        }
        None => {
            let _ = done_tx.send(());
        }
    }
    (buffer, done_rx)
}

fn spawn_stdin_writer(
    mut stdin: Box<dyn Write + Send>,
    mut input: Vec<u8>,
) -> Receiver<io::Result<()>> {
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let result = stdin.write_all(&input);
        // Best-effort wipe of the internal copy (e.g. sudo password bytes).
        input.fill(0);
        // Dropping stdin closes the pipe so the child sees EOF.
        drop(stdin);
        let _ = done_tx.send(result);
    });
    done_rx
}

fn collect_capture(
    buffer: &Arc<Mutex<Vec<u8>>>,
    done: &Receiver<()>,
    deadline: Instant,
) -> Vec<u8> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let _ = done.recv_timeout(remaining);
    buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn collect_writer(writer_rx: Option<Receiver<io::Result<()>>>) -> Option<io::Error> {
    let rx = writer_rx?;
    match rx.recv_timeout(WRITER_GRACE) {
        Ok(Ok(())) => None,
        // BrokenPipe means the child exited before consuming stdin; its exit
        // status and stderr are more useful than the write error.
        Ok(Err(error)) if error.kind() == io::ErrorKind::BrokenPipe => None,
        Ok(Err(error)) => Some(error),
        Err(_) => None,
    }
}

/// True when `program` is an executable file. Bare names are searched on the
/// current process `PATH`; paths containing a separator are checked directly.
pub fn command_exists(program: &Path) -> bool {
    if program.is_absolute() || program.components().count() > 1 {
        return is_executable_file(program);
    }
    EnvSnapshot::from_process()
        .path_dirs()
        .iter()
        .any(|dir| is_executable_file(&dir.join(program)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::linux::test_support::TempDir;
    use crate::platform::SpawnStdio;
    use std::fs;
    use std::io::Read;

    fn path_exists(pid: u32) -> bool {
        Path::new(&format!("/proc/{pid}")).exists()
    }

    fn wait_gone(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if !path_exists(pid) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn run_captures_output_status_and_default_locale() {
        let runner = LinuxCommandRunner::new();
        let output = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "printf out; printf err >&2; exit 7"])
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(output.code(), Some(7));
        assert!(!output.success());
        assert_eq!(output.stdout_lossy(), "out");
        assert_eq!(output.stderr_lossy(), "err");

        let locale = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "printf '%s|%s' \"$LC_ALL\" \"$GP_TEST_VAR\""])
                    .env("GP_TEST_VAR", "value")
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(locale.stdout_lossy(), "C|value");

        let overridden = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "printf '%s' \"$LC_ALL\""])
                    .env("LC_ALL", "C.UTF-8")
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(overridden.stdout_lossy(), "C.UTF-8");
    }

    /// Freshly written scripts must be runnable while other threads fork:
    /// the forked children briefly inherit the write descriptor, which makes
    /// `exec` fail with ETXTBSY unless the spawn path retries.
    #[test]
    fn run_survives_concurrent_fresh_script_writes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("command-etxtbsy");
        let handles: Vec<_> = (0..8)
            .map(|worker| {
                let base = dir.path().to_path_buf();
                thread::spawn(move || {
                    let runner = LinuxCommandRunner::new();
                    for round in 0..25 {
                        let script = base.join(format!("script-{worker}-{round}"));
                        fs::write(&script, b"#!/bin/sh\nexit 0\n").unwrap();
                        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
                        let output = runner
                            .run(&CommandSpec::new(&script).timeout(Duration::from_secs(5)))
                            .unwrap_or_else(|error| panic!("{}: {error:?}", script.display()));
                        assert!(output.success());
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    }

    #[test]
    fn run_supports_cwd_and_piped_stdin() {
        let dir = TempDir::new("command-run-cwd");
        let runner = LinuxCommandRunner::new();
        let cwd = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "pwd"])
                    .cwd(dir.path())
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(
            Path::new(cwd.stdout_lossy().trim()),
            fs::canonicalize(dir.path()).unwrap().as_path()
        );

        let piped = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "cat"])
                    .input(b"secret cookie\n".to_vec())
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(piped.stdout_lossy(), "secret cookie\n");

        // A child exiting before reading stdin produces EPIPE, which is
        // ignored in favour of its real exit status.
        let early_exit = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", "exit 3"])
                    .input(vec![b'x'; 128 * 1024])
                    .timeout(Duration::from_secs(5)),
            )
            .unwrap();
        assert_eq!(early_exit.code(), Some(3));
    }

    #[test]
    fn run_reports_missing_program() {
        let runner = LinuxCommandRunner::new();
        let error = runner
            .run(&CommandSpec::new("/definitely/missing/gp-tui-binary"))
            .unwrap_err();
        assert!(error.is_not_found());
        assert!(error.to_string().contains("not found"));
    }

    #[test]
    fn run_times_out_kills_reaps_and_reports_typed_error() {
        let dir = TempDir::new("command-run-timeout");
        let pid_file = dir.join("pid");
        let runner = LinuxCommandRunner::new();
        let started = Instant::now();
        let error = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args([
                        "-c",
                        &format!("echo $$ > {}; exec sleep 30", pid_file.display()),
                    ])
                    .timeout(Duration::from_millis(150)),
            )
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(2));
        let CommandError::Timeout { timeout, .. } = &error else {
            panic!("unexpected error: {error:?}");
        };
        assert_eq!(*timeout, Duration::from_millis(150));
        let pid: u32 = fs::read_to_string(&pid_file)
            .expect("pid file")
            .trim()
            .parse()
            .expect("pid");
        assert!(wait_gone(pid), "timed-out child {pid} was not reaped");
    }

    #[test]
    fn run_timeout_kills_whole_process_group_after_term_grace() {
        let dir = TempDir::new("command-run-group-timeout");
        let member_file = dir.join("member");
        let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
        let script = format!(
            "trap '' TERM; sh -c 'sleep 30' & echo $! > {}; wait",
            member_file.display()
        );
        let started = Instant::now();
        let error = runner
            .run(
                &CommandSpec::new("/bin/sh")
                    .args(["-c", &script])
                    .timeout(Duration::from_millis(200)),
            )
            .unwrap_err();
        assert!(error.is_timeout(), "unexpected error: {error:?}");
        assert!(started.elapsed() < Duration::from_secs(3));
        let member: u32 = fs::read_to_string(&member_file)
            .expect("member pid file")
            .trim()
            .parse()
            .expect("member pid");
        assert!(
            wait_gone(member),
            "TERM-ignoring group member {member} survived timeout"
        );
    }

    #[test]
    fn spawn_pipes_stdin_and_stdout() {
        let runner = LinuxCommandRunner::new();
        let mut child = runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args(["-c", "IFS= read -r line; printf 'got:%s' \"$line\""])
                    .stdin(SpawnStdio::Piped)
                    .stdout(SpawnStdio::Piped)
                    .stderr(SpawnStdio::Piped),
            )
            .unwrap();
        child.write_stdin(b"hello\n").expect("write stdin");
        let mut stdout = String::new();
        child
            .take_stdout()
            .expect("piped stdout")
            .read_to_string(&mut stdout)
            .expect("read stdout");
        assert_eq!(stdout, "got:hello");
        let status = child.wait().expect("wait child");
        assert!(status.success());
        assert!(!child.is_grouped());
    }

    #[test]
    fn spawn_redirects_stdout_and_stderr_to_log_files() {
        let dir = TempDir::new("command-spawn-log");
        let log_path = dir.join("gpclient.log");
        let log = fs::File::create(&log_path).unwrap();
        let log_err = log.try_clone().unwrap();
        let runner = LinuxCommandRunner::new();
        let mut child = runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args(["-c", "printf out; printf err >&2"])
                    .stdout(SpawnStdio::File(log))
                    .stderr(SpawnStdio::File(log_err)),
            )
            .unwrap();
        assert!(child.wait().unwrap().success());
        let text = fs::read_to_string(&log_path).unwrap();
        assert!(text.contains("out"));
        assert!(text.contains("err"));
    }

    #[test]
    fn spawn_group_termination_kills_descendants() {
        let dir = TempDir::new("command-spawn-group");
        let member_file = dir.join("member");
        let script = format!(
            "trap '' TERM; sh -c 'sleep 30' & echo $! > {}; wait",
            member_file.display()
        );
        let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
        let mut child = runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args(["-c", &script])
                    .process_group(true),
            )
            .unwrap();
        let pid = child.pid();
        assert!(child.is_grouped());
        // SAFETY: getpgid takes a pid and has no side effects.
        let pgid = unsafe { libc::getpgid(pid as libc::pid_t) };
        assert_eq!(pgid, pid as libc::pid_t);

        let mut member = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&member_file) {
                member = text.trim().parse::<u32>().ok();
                if member.is_some() {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        let member = member.expect("background group member pid");

        let status = child.terminate().unwrap();
        assert!(status.is_some());
        assert!(wait_gone(pid));
        assert!(
            wait_gone(member),
            "background group member {member} survived terminate"
        );
    }

    #[test]
    fn into_std_child_transfers_without_terminating() {
        let runner = LinuxCommandRunner::new();
        let managed = runner
            .spawn(&SpawnSpec::new("sleep").arg("30").process_group(true))
            .unwrap();
        let pid = managed.pid();
        let mut child = managed.into_std_child().expect("extract std child");
        assert!(Path::new(&format!("/proc/{pid}")).exists());
        let _ = child.kill();
        let _ = child.wait();
        assert!(wait_gone(pid));
    }

    #[test]
    fn dropping_managed_child_terminates_and_reaps_it() {
        let runner = LinuxCommandRunner::new();
        let child = runner.spawn(&SpawnSpec::new("sleep").arg("30")).unwrap();
        let pid = child.pid();
        drop(child);
        assert!(wait_gone(pid));
    }

    #[test]
    fn grouped_try_wait_cleans_up_members_after_leader_exits() {
        let dir = TempDir::new("command-group-reap");
        let member_file = dir.join("member");
        let script = format!(
            "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 0",
            member_file.display()
        );
        let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
        let mut child = runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args(["-c", &script])
                    .process_group(true),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut member = None;
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&member_file) {
                member = text.trim().parse::<u32>().ok();
                if member.is_some() {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        let member = member.expect("background group member pid");

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut status = None;
        while Instant::now() < deadline {
            if let Some(found) = child.try_wait().expect("try_wait") {
                status = Some(found);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(status.expect("leader should exit").success());
        assert!(
            wait_gone(member),
            "background group member {member} survived leader reap"
        );
    }

    #[test]
    fn spawn_reports_missing_program() {
        let runner = LinuxCommandRunner::new();
        let error = runner
            .spawn(&SpawnSpec::new("/definitely/missing/gp-tui-binary"))
            .err()
            .expect("missing program should fail");
        assert!(error.is_not_found());
    }

    #[test]
    fn wait_grace_returns_early_exit_status() {
        let runner = LinuxCommandRunner::new();
        let mut child = runner
            .spawn(&SpawnSpec::new("/bin/sh").args(["-c", "exit 9"]))
            .unwrap();
        let status = child
            .wait_grace(Duration::from_secs(2))
            .unwrap()
            .expect("early exit status");
        assert_eq!(status.code(), Some(9));
    }

    #[test]
    fn command_exists_checks_paths_and_path_dirs() {
        let dir = TempDir::new("command-exists");
        let script = dir.write_script("fake-tool", "exit 0");
        assert!(command_exists(&script));
        assert!(!command_exists(&dir.join("missing-tool")));
        assert!(command_exists(Path::new("sh")));
    }

    #[test]
    fn spawn_spec_options_use_cwd_env_and_default_locale() {
        let dir = TempDir::new("command-spawn-options");
        let runner = LinuxCommandRunner::new();
        let mut child = runner
            .spawn(
                &SpawnSpec::new("/bin/sh")
                    .args([
                        "-c",
                        "printf '%s|%s|%s' \"$PWD\" \"$GP_SPAWN_VAR\" \"$LC_ALL\"",
                    ])
                    .cwd(dir.path())
                    .env("GP_SPAWN_VAR", "v")
                    .stdout(SpawnStdio::Piped),
            )
            .unwrap();
        let mut stdout = String::new();
        child
            .take_stdout()
            .expect("piped stdout")
            .read_to_string(&mut stdout)
            .expect("read stdout");
        assert!(child.wait().unwrap().success());
        let parts: Vec<&str> = stdout.split('|').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(
            fs::canonicalize(parts[0]).unwrap(),
            fs::canonicalize(dir.path()).unwrap()
        );
        assert_eq!(parts[1], "v");
        assert_eq!(parts[2], "C");
    }
}
