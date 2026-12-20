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

// Detach pipe readers after a grace; a helper may hold inherited pipes open forever.
const READER_GRACE: Duration = Duration::from_millis(250);
const WRITER_GRACE: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub struct LinuxCommandRunner {
    term_grace: Duration,
}

impl LinuxCommandRunner {
    pub const DEFAULT_TERM_GRACE: Duration = Duration::from_millis(500);

    pub fn new() -> Self {
        Self {
            term_grace: Self::DEFAULT_TERM_GRACE,
        }
    }

    pub fn with_term_grace(term_grace: Duration) -> Self {
        Self { term_grace }
    }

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
        // Own process group so a timeout also stops descendants.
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
        if spec.options.terminate_on_parent_death {
            // SAFETY: the pre-exec closure only calls the async-signal-safe prctl syscall.
            unsafe {
                command.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }

        let child = spawn_retrying_text_busy(&mut command)
            .map_err(|error| map_spawn_error(&spec.program, error))?;
        Ok(Box::new(LinuxChild::new(
            child,
            spec.options.process_group,
            self.term_grace,
        )))
    }

    fn spawn_detached(&self, spec: &CommandSpec) -> Result<(), CommandError> {
        let mut command = build_command(&spec.program, &spec.args, spec.cwd.as_deref(), &spec.env);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: the pre-exec closure only calls the async-signal-safe setsid syscall.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        spawn_retrying_text_busy(&mut command)
            .map_err(|error| map_spawn_error(&spec.program, error))?;
        Ok(())
    }
}

pub struct LinuxChild {
    child: Option<Child>,
    pid: u32,
    grouped: bool,
    reaped: Option<ExitStatus>,
    term_grace: Duration,
}

impl LinuxChild {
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
            // Still a zombie: kill surviving group members before the pid/pgid can be recycled.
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
        // Poll try_wait so a zombie leader triggers group cleanup before reaping.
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
                // Zombie leader still allocates the pgid, so kill surviving group members.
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
        let _ = child.kill();
        let deadline = Instant::now() + self.term_grace.max(Duration::from_millis(500));
        loop {
            if let Some(status) = child.try_wait()? {
                self.reaped = Some(status);
                return Ok(Some(status));
            }
            if Instant::now() >= deadline {
                // Never block on a process this uid cannot signal or reap.
                return Ok(None);
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn is_grouped(&self) -> bool {
        self.grouped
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

// ETXTBSY: a forked child briefly inherits a just-written script's fd, so exec fails spuriously.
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
        // Best-effort wipe of sudo password bytes.
        input.fill(0);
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
        // BrokenPipe: the child exited before reading stdin; its status matters more.
        Ok(Err(error)) if error.kind() == io::ErrorKind::BrokenPipe => None,
        Ok(Err(error)) => Some(error),
        Err(_) => None,
    }
}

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
mod tests;
