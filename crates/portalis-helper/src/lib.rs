//! Launched by `pkexec`; only executes a fixed gpclient path with argv built from a validated request.

use portalis_core::config::AuthMethod;
use portalis_core::helper::{
    apply_canonical_paths, build_argv, decode_hex, default_vpnc_script, ensure_vpnc_script,
    file_error, owner_allowed, validate_request_with_payload, validate_root_ancestors,
    ConnectRequest,
};
use portalis_core::options::root_protected;
use std::ffi::{CStr, CString};
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::Zeroize;

pub(crate) const RUN_DIR: &str = "/run/portalis-helper";
pub(crate) const GPCLIENT_CANDIDATES: &[&str] = &["/usr/bin/gpclient", "/usr/local/bin/gpclient"];
const REQUEST_ALARM_SECONDS: u32 = 15;
const MAX_REQUEST_LINE_BYTES: usize = 256 * 1024;
const USAGE: &str = "usage: portalis-helper <check|disconnect|connect>";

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

pub fn run(
    args: &[String],
    stdin: impl BufRead + Send + 'static,
    invoking_uid: u32,
    invoking_user: &str,
) -> i32 {
    run_with_base_for(
        args,
        stdin,
        invoking_uid,
        invoking_user,
        Path::new(RUN_DIR),
        0,
    )
}

#[cfg(test)]
fn run_with_base(
    args: &[String],
    stdin: impl BufRead + Send + 'static,
    invoking_uid: u32,
    invoking_user: &str,
    base: &Path,
) -> i32 {
    run_with_base_for(
        args,
        stdin,
        invoking_uid,
        invoking_user,
        base,
        current_euid(),
    )
}

fn run_with_base_for(
    args: &[String],
    stdin: impl BufRead + Send + 'static,
    invoking_uid: u32,
    invoking_user: &str,
    base: &Path,
    run_dir_owner: u32,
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
        "disconnect" => run_disconnect(invoking_uid, base, run_dir_owner),
        "connect" => run_connect(stdin, invoking_uid, invoking_user, base, run_dir_owner),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn may_disconnect(owner: u32, caller: u32) -> bool {
    owner == caller || caller == 0
}

fn run_disconnect(invoking_uid: u32, base: &Path, run_dir_owner: u32) -> i32 {
    let dir = match RunDir::open(base, run_dir_owner, false) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return 0,
        Err(error) => {
            eprintln!("portalis-helper: cannot prepare run directory: {error}");
            return 1;
        }
    };
    let owner = match dir.read_owner() {
        Ok(owner) => owner,
        Err(error) => {
            eprintln!("portalis-helper: cannot read tunnel owner: {error}");
            return 1;
        }
    };
    let Some(owner) = owner else {
        return 0;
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
    reset_signals_before_exec(&mut command);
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
    // Fixed capacity prevents reallocations that would leave partial secret copies behind.
    let mut line = Vec::with_capacity(MAX_REQUEST_LINE_BYTES);
    match read_request_line_into(reader, &mut line) {
        Ok(()) => Ok(line),
        Err(error) => {
            line.zeroize();
            Err(error)
        }
    }
}

fn read_request_line_into<R: BufRead>(reader: &mut R, line: &mut Vec<u8>) -> Result<(), String> {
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
            return Ok(());
        }
    }
}

fn run_connect<R: BufRead + Send + 'static>(
    mut stdin: R,
    invoking_uid: u32,
    invoking_user: &str,
    base: &Path,
    run_dir_owner: u32,
) -> i32 {
    let lock = match acquire_connect_lock_for(base, run_dir_owner) {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };
    let dir = &lock.dir;
    if let Err(error) = dir.cleanup_stale() {
        eprintln!("portalis-helper: cannot clean run directory: {error}");
        return 1;
    }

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
    line.zeroize();
    let mut req = match parsed {
        Ok(req) => req,
        Err(_) => {
            eprintln!("portalis-helper: invalid request JSON");
            return 1;
        }
    };
    let decoded = decode_hex(&req.payload_hex);
    let mut hex_bytes = std::mem::take(&mut req.payload_hex).into_bytes();
    hex_bytes.zeroize();
    let mut payload = match decoded {
        Ok(payload) => payload,
        Err(error) => {
            eprintln!("portalis-helper: invalid payload: {error}");
            return 1;
        }
    };
    let canonical = match validate_request_with_payload(&req, invoking_uid, &payload) {
        Ok(paths) => paths,
        Err(error) => {
            payload.zeroize();
            eprintln!("portalis-helper: invalid request: {error}");
            return 1;
        }
    };
    apply_canonical_paths(&mut req, &canonical);
    if let Err(error) = ensure_vpnc_script(&mut req, default_vpnc_script) {
        payload.zeroize();
        eprintln!("portalis-helper: {error}");
        return 1;
    }
    if let Some(hip_script) = canonical.hip_script() {
        if let Err(error) = verify_hip_script(hip_script, invoking_uid) {
            payload.zeroize();
            eprintln!("portalis-helper: invalid request: {error}");
            return 1;
        }
    }
    let mut staged = match StagedFiles::new(dir) {
        Ok(staged) => staged,
        Err(error) => {
            payload.zeroize();
            eprintln!("portalis-helper: cannot prepare staged credentials: {error}");
            return 1;
        }
    };
    if let Some(certificate) = canonical.certificate() {
        match staged.stage_credential(certificate, "certificate", invoking_uid, true) {
            Ok(path) => req.target.options.certificate = path.display().to_string(),
            Err(error) => {
                payload.zeroize();
                eprintln!("portalis-helper: invalid request: {error}");
                return 1;
            }
        }
    }
    if let Some(ssl_key) = canonical.ssl_key() {
        match staged.stage_credential(ssl_key, "ssl_key", invoking_uid, true) {
            Ok(path) => req.target.options.ssl_key = path.display().to_string(),
            Err(error) => {
                payload.zeroize();
                eprintln!("portalis-helper: invalid request: {error}");
                return 1;
            }
        }
    }
    let program = match resolve_gpclient() {
        Ok(program) => program,
        Err(error) => {
            payload.zeroize();
            eprintln!("portalis-helper: {error}");
            return 1;
        }
    };
    let argv = build_argv(&req, invoking_user);
    let password_auth = req.target.options.auth_method == AuthMethod::Password;
    spawn_connect(
        &program,
        &argv,
        payload,
        password_auth,
        stdin,
        invoking_uid,
        dir,
    )
}

mod credentials;
mod process;
mod run_dir;
#[cfg(test)]
mod tests;

use credentials::*;
use process::*;
pub use process::{reset_signals_to_default, unblock_all_signals};
use run_dir::*;
