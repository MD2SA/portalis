//! Root helper runtime: request validation entry point and gpclient supervision.
//!
//! The helper is launched by `pkexec` and only ever executes a fixed gpclient
//! path with an argv it builds itself from a validated request.

use portalis_core::config::AuthMethod;
use portalis_core::helper::{
    apply_canonical_paths, apply_default_vpnc_script, build_argv, decode_hex, default_vpnc_script,
    validate_request, validate_root_ancestors, ConnectRequest,
};
use portalis_core::options::root_protected;
use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const RUN_DIR: &str = "/run/portalis-helper";
pub(crate) const GPCLIENT_CANDIDATES: &[&str] = &["/usr/bin/gpclient", "/usr/local/bin/gpclient"];
const OWNER_FILE_NAME: &str = "owner";
const CONNECT_LOCK_FILE_NAME: &str = "connect.lock";
const REQUEST_ALARM_SECONDS: u32 = 15;
const MAX_REQUEST_LINE_BYTES: usize = 256 * 1024;
const MAX_CONTROL_LINE_BYTES: usize = 1024;
const CONTROL_KILL_DELAY: Duration = Duration::from_secs(5);
const USAGE: &str = "usage: portalis-helper <check|disconnect|connect>";

/// Resolve the first installed gpclient candidate that is safe to execute as root.
fn resolve_gpclient() -> Result<PathBuf, String> {
    resolve_gpclient_from(GPCLIENT_CANDIDATES)
}

fn resolve_gpclient_from(candidates: &[&str]) -> Result<PathBuf, String> {
    for candidate in candidates {
        let resolved = match fs::canonicalize(candidate) {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "cannot resolve gpclient candidate {candidate}: {error}"
                ))
            }
        };
        let metadata = fs::metadata(&resolved)
            .map_err(|error| format!("cannot read gpclient metadata: {error}"))?;
        if !metadata.is_file() {
            return Err(format!("gpclient path {candidate} is not a regular file"));
        }
        if !root_protected(metadata.uid(), metadata.mode()) {
            return Err(format!(
                "gpclient path {candidate} must be owned by root with no group or other write permission"
            ));
        }
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!("gpclient path {candidate} is not executable"));
        }
        validate_root_ancestors(&resolved, "gpclient")?;
        return Ok(resolved);
    }
    Err(format!("gpclient not found in {}", candidates.join(", ")))
}

fn status_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        // 126/127 are reserved for pkexec itself (authorization dismissed or
        // helper denied); a gpclient exit with those codes must not look like one.
        if code == 126 || code == 127 {
            1
        } else {
            code
        }
    } else {
        128 + status.signal().unwrap_or(0)
    }
}

fn reset_sighup_to_default() {
    // SAFETY: signal(2) with SIG_DFL is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_DFL);
    }
}

fn reset_sighup_before_exec(command: &mut Command) {
    // SAFETY: the pre-exec closure only calls async-signal-safe signal(2).
    unsafe {
        command.pre_exec(|| {
            reset_sighup_to_default();
            Ok(())
        });
    }
}

/// Run one helper action and return the process exit code.
pub fn run(
    args: &[String],
    stdin: impl BufRead + Send + 'static,
    invoking_uid: u32,
    invoking_user: &str,
) -> i32 {
    run_with_base(args, stdin, invoking_uid, invoking_user, Path::new(RUN_DIR))
}

fn run_with_base(
    args: &[String],
    stdin: impl BufRead + Send + 'static,
    invoking_uid: u32,
    invoking_user: &str,
    base: &Path,
) -> i32 {
    let Some(action) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return 2;
    };
    if args.len() != 1 {
        eprintln!("{USAGE}");
        return 2;
    }
    match action {
        "check" => 0,
        "disconnect" => run_disconnect(invoking_uid, base),
        "connect" => run_connect(stdin, invoking_uid, invoking_user, base),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn owner_path(base: &Path) -> PathBuf {
    base.join(OWNER_FILE_NAME)
}

fn connect_lock_path(base: &Path) -> PathBuf {
    base.join(CONNECT_LOCK_FILE_NAME)
}

fn may_disconnect(owner: Option<u32>, caller: u32) -> bool {
    match owner {
        Some(owner) => owner == caller || caller == 0,
        None => true,
    }
}

fn ensure_run_dir(base: &Path) -> io::Result<()> {
    fs::create_dir_all(base)?;
    fs::set_permissions(base, fs::Permissions::from_mode(0o755))
}

fn write_owner_at(base: &Path, uid: u32) -> io::Result<()> {
    ensure_run_dir(base)?;
    let temp = base.join(format!(".{OWNER_FILE_NAME}.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&temp)?;
    let result = (|| -> io::Result<()> {
        file.set_permissions(fs::Permissions::from_mode(0o644))?;
        writeln!(file, "{uid}")?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, owner_path(base)) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn read_owner_at(base: &Path) -> io::Result<Option<u32>> {
    match fs::read_to_string(owner_path(base)) {
        Ok(text) => text.trim().parse::<u32>().map(Some).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "tunnel owner file is invalid")
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn remove_owner_at(base: &Path) -> io::Result<()> {
    match fs::remove_file(owner_path(base)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

struct OwnerGuard {
    base: PathBuf,
}

impl OwnerGuard {
    fn write(base: &Path, uid: u32) -> io::Result<Self> {
        write_owner_at(base, uid)?;
        Ok(Self {
            base: base.to_path_buf(),
        })
    }
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        if let Err(error) = remove_owner_at(&self.base) {
            eprintln!("portalis-helper: failed to remove tunnel owner: {error}");
        }
    }
}

fn acquire_connect_lock_at(base: &Path) -> Result<fs::File, String> {
    ensure_run_dir(base).map_err(|error| format!("cannot prepare run directory: {error}"))?;
    let path = connect_lock_path(base);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(|error| format!("cannot open connection lock: {error}"))?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("cannot secure connection lock: {error}"))?;
    // SAFETY: flock only operates on the valid open file descriptor.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result != 0 {
        let error = io::Error::last_os_error();
        if matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
        ) {
            return Err("another connection is already running".to_string());
        }
        return Err(format!("cannot lock connection file: {error}"));
    }
    Ok(file)
}

fn run_disconnect(invoking_uid: u32, base: &Path) -> i32 {
    let owner = match read_owner_at(base) {
        Ok(owner) => owner,
        Err(error) => {
            eprintln!("portalis-helper: cannot read tunnel owner: {error}");
            return 1;
        }
    };
    if !may_disconnect(owner, invoking_uid) {
        eprintln!("portalis-helper: the VPN was started by another user");
        return 1;
    }
    let program = match resolve_gpclient() {
        Ok(program) => program,
        Err(error) => {
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };
    let mut command = Command::new(program);
    command
        .arg("disconnect")
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    reset_sighup_before_exec(&mut command);
    let status = command.status();
    match status {
        Ok(status) => status_code(status),
        Err(error) => {
            eprintln!("portalis-helper: failed to run gpclient disconnect: {error}");
            1
        }
    }
}

fn read_request_line<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    loop {
        let mut found_newline = false;
        let mut eof = false;
        let mut consume = 0;
        {
            let available = reader
                .fill_buf()
                .map_err(|error| format!("reading request from stdin: {error}"))?;
            if available.is_empty() {
                eof = true;
            } else if let Some(index) = available.iter().position(|&byte| byte == b'\n') {
                if line.len() + index > MAX_REQUEST_LINE_BYTES {
                    return Err("request line is too long".to_string());
                }
                line.extend_from_slice(&available[..index]);
                found_newline = true;
                consume = index + 1;
            } else {
                if line.len() + available.len() > MAX_REQUEST_LINE_BYTES {
                    return Err("request line is too long".to_string());
                }
                line.extend_from_slice(available);
                consume = available.len();
            }
        }
        if consume > 0 {
            reader.consume(consume);
        }
        if eof || found_newline {
            return Ok(line);
        }
    }
}

fn run_connect<R: BufRead + Send + 'static>(
    mut stdin: R,
    invoking_uid: u32,
    invoking_user: &str,
    base: &Path,
) -> i32 {
    let _lock = match acquire_connect_lock_at(base) {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };

    // SAFETY: alarm(2) only arms the process-wide SIGALRM timer, whose default
    // action terminates this helper if the request line never arrives.
    unsafe {
        libc::alarm(REQUEST_ALARM_SECONDS);
    }
    let read_result = read_request_line(&mut stdin);
    // SAFETY: alarm(0) cancels the request timer.
    unsafe {
        libc::alarm(0);
    }
    let mut line = match read_result {
        Ok(line) => line,
        Err(error) => {
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };
    let parsed = serde_json::from_slice::<ConnectRequest>(&line);
    line.fill(0);
    let mut req = match parsed {
        Ok(req) => req,
        Err(_) => {
            eprintln!("portalis-helper: invalid request JSON");
            return 1;
        }
    };
    let canonical = match validate_request(&req, invoking_uid) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("portalis-helper: invalid request: {error}");
            return 1;
        }
    };
    apply_canonical_paths(&mut req, &canonical);
    apply_default_vpnc_script(&mut req, default_vpnc_script);
    let mut payload = match decode_hex(&req.payload_hex) {
        Ok(payload) => payload,
        Err(error) => {
            eprintln!("portalis-helper: invalid payload: {error}");
            return 1;
        }
    };
    let program = match resolve_gpclient() {
        Ok(program) => program,
        Err(error) => {
            payload.fill(0);
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };
    let argv = build_argv(&req, invoking_user);
    let password_auth = req.target.options.auth_method == AuthMethod::Password;
    // Move the reader into the control thread; it continues reading stop
    // commands after the request line has been consumed.
    spawn_connect(
        &program,
        &argv,
        payload,
        password_auth,
        stdin,
        invoking_uid,
        base,
    )
}

fn stop_child(child: &mut Child, pgid: libc::pid_t) {
    send_group_signal(pgid, libc::SIGTERM);
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn_connect<R: BufRead + Send + 'static>(
    program: &Path,
    argv: &[String],
    mut payload: Vec<u8>,
    password_auth: bool,
    mut stdin: R,
    invoking_uid: u32,
    base: &Path,
) -> i32 {
    let mut command = Command::new(program);
    command
        .args(argv)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .process_group(0);
    reset_sighup_before_exec(&mut command);
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            payload.fill(0);
            eprintln!("portalis-helper: failed to start gpclient: {error}");
            return 1;
        }
    };
    let pgid = child.id() as libc::pid_t;
    let _owner = match OwnerGuard::write(base, invoking_uid) {
        Ok(owner) => owner,
        Err(error) => {
            payload.fill(0);
            eprintln!("portalis-helper: failed to record tunnel owner: {error}");
            stop_child(&mut child, pgid);
            return 1;
        }
    };

    if password_auth {
        // gpclient reads --passwd-on-stdin as a line, unlike the cookie payload.
        payload.push(b'\n');
    }
    let write_result = match child.stdin.take() {
        Some(mut pipe) => pipe.write_all(&payload),
        None => Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "gpclient stdin was not piped",
        )),
    };
    payload.fill(0);
    if let Err(error) = write_result {
        eprintln!("portalis-helper: failed to pass credential to gpclient: {error}");
        stop_child(&mut child, pgid);
        return 1;
    }

    let spawned = thread::Builder::new()
        .name("portalis-helper-control".to_string())
        .spawn(move || control_loop(&mut stdin, pgid));
    if let Err(error) = spawned {
        eprintln!("portalis-helper: failed to start control thread: {error}");
        stop_child(&mut child, pgid);
        return 1;
    }

    match child.wait() {
        Ok(status) => status_code(status),
        Err(error) => {
            eprintln!("portalis-helper: failed to wait for gpclient: {error}");
            stop_child(&mut child, pgid);
            1
        }
    }
}

fn control_loop<R: BufRead>(reader: &mut R, pgid: libc::pid_t) {
    loop {
        match read_control_line(reader) {
            Ok(Some(line)) => {
                if line.trim_ascii() == b"stop" {
                    send_group_signal(pgid, libc::SIGTERM);
                }
            }
            Ok(None) | Err(_) => {
                send_group_signal(pgid, libc::SIGTERM);
                kill_after_delay(pgid, CONTROL_KILL_DELAY);
                return;
            }
        }
    }
}

fn read_control_line<R: BufRead>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut overlong = false;
    loop {
        let mut found_newline = false;
        let mut eof = false;
        let mut consume = 0;
        {
            let available = reader.fill_buf()?;
            if available.is_empty() {
                eof = true;
            } else if let Some(index) = available.iter().position(|&byte| byte == b'\n') {
                if !overlong {
                    if line.len() + index > MAX_CONTROL_LINE_BYTES {
                        overlong = true;
                        line.clear();
                    } else {
                        line.extend_from_slice(&available[..index]);
                    }
                }
                found_newline = true;
                consume = index + 1;
            } else {
                if !overlong {
                    if line.len() + available.len() > MAX_CONTROL_LINE_BYTES {
                        overlong = true;
                        line.clear();
                    } else {
                        line.extend_from_slice(available);
                    }
                }
                consume = available.len();
            }
        }
        if consume > 0 {
            reader.consume(consume);
        }
        if eof {
            if overlong || line.is_empty() {
                return Ok(None);
            }
            return Ok(Some(line));
        }
        if found_newline {
            return Ok(Some(if overlong { Vec::new() } else { line }));
        }
    }
}

fn send_group_signal(pgid: libc::pid_t, signal: libc::c_int) {
    if pgid <= 0 {
        return;
    }
    // SAFETY: kill(2) with a negative pid targets the child's process group.
    unsafe {
        libc::kill(-pgid, signal);
    }
}

fn process_group_exists(pgid: libc::pid_t) -> bool {
    if pgid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks for existence/permission.
    let result = unsafe { libc::kill(-pgid, 0) };
    if result == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn kill_after_delay(pgid: libc::pid_t, delay: Duration) {
    let deadline = Instant::now() + delay;
    while Instant::now() < deadline {
        if !process_group_exists(pgid) {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    if process_group_exists(pgid) {
        send_group_signal(pgid, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests;
