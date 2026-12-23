use super::*;
use zeroize::Zeroize;

const MAX_CONTROL_LINE_BYTES: usize = 1024;
const CONTROL_KILL_DELAY: Duration = Duration::from_secs(5);

pub(super) fn status_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        // 126/127 are reserved for pkexec itself; do not let gpclient look like it failed there.
        if code == 126 || code == 127 {
            1
        } else {
            code
        }
    } else {
        128 + status.signal().unwrap_or(0)
    }
}

pub fn reset_signals_to_default() {
    for signal in [
        libc::SIGALRM,
        libc::SIGCHLD,
        libc::SIGTERM,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGPIPE,
        libc::SIGHUP,
    ] {
        // SAFETY: signal(2) with SIG_DFL is async-signal-safe.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
        }
    }
}

pub fn unblock_all_signals() {
    // SAFETY: sigemptyset and sigprocmask only write the valid local set; both are async-signal-safe.
    unsafe {
        let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigprocmask(libc::SIG_SETMASK, set.as_ptr(), std::ptr::null_mut());
    }
}

pub(super) fn reset_signals_before_exec(command: &mut Command) {
    // SAFETY: the pre-exec closure only calls async-signal-safe signal and sigprocmask.
    unsafe {
        command.pre_exec(|| {
            reset_signals_to_default();
            unblock_all_signals();
            Ok(())
        });
    }
}

fn stop_child(child: &mut Child, pgid: libc::pid_t) {
    send_group_signal(pgid, libc::SIGTERM);
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn spawn_connect<R: BufRead + Send + 'static>(
    program: &Path,
    argv: &[String],
    mut payload: Vec<u8>,
    password_auth: bool,
    mut stdin: R,
    invoking_uid: u32,
    dir: &RunDir,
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
    reset_signals_before_exec(&mut command);
    let _owner = match OwnerGuard::write_in(dir, invoking_uid) {
        Ok(owner) => owner,
        Err(error) => {
            payload.zeroize();
            eprintln!("portalis-helper: failed to record tunnel owner: {error}");
            return 1;
        }
    };
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            payload.zeroize();
            eprintln!("portalis-helper: failed to start gpclient: {error}");
            return 1;
        }
    };
    let pgid = child.id() as libc::pid_t;

    let write_result = match child.stdin.take() {
        Some(mut pipe) => pipe.write_all(&payload).and_then(|()| {
            if password_auth {
                // gpclient reads --passwd-on-stdin as a line.
                pipe.write_all(b"\n")
            } else {
                Ok(())
            }
        }),
        None => Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "gpclient stdin was not piped",
        )),
    };
    payload.zeroize();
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

pub(super) fn read_control_line<R: BufRead>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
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
