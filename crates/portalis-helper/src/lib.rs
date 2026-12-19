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

pub(crate) const RUN_DIR: &str = "/run/portalis-helper";
pub(crate) const GPCLIENT_CANDIDATES: &[&str] = &["/usr/bin/gpclient", "/usr/local/bin/gpclient"];
const OWNER_FILE_NAME: &str = "owner";
const CONNECT_LOCK_FILE_NAME: &str = "connect.lock";
const REQUEST_ALARM_SECONDS: u32 = 15;
const MAX_REQUEST_LINE_BYTES: usize = 256 * 1024;
const MAX_CONTROL_LINE_BYTES: usize = 1024;
const CONTROL_KILL_DELAY: Duration = Duration::from_secs(5);
const USAGE: &str = "usage: portalis-helper <check|disconnect|connect>";
pub(crate) const MAX_CREDENTIAL_BYTES: usize = 1024 * 1024;
const STAGED_CREDENTIAL_PREFIX: &str = ".portalis-credential-";
const OWNER_TEMP_PREFIX: &str = ".portalis-owner-";
const RUN_DIR_MODE: u32 = 0o755;
const MAX_OWNER_FILE_BYTES: u64 = 64;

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

fn reset_signals_before_exec(command: &mut Command) {
    // SAFETY: the pre-exec closure only calls async-signal-safe signal and sigprocmask.
    unsafe {
        command.pre_exec(|| {
            reset_signals_to_default();
            unblock_all_signals();
            Ok(())
        });
    }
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

#[cfg(test)]
fn owner_path(base: &Path) -> PathBuf {
    base.join(OWNER_FILE_NAME)
}

#[cfg(test)]
fn connect_lock_path(base: &Path) -> PathBuf {
    base.join(CONNECT_LOCK_FILE_NAME)
}

#[cfg(test)]
fn current_euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

fn may_disconnect(owner: u32, caller: u32) -> bool {
    owner == caller || caller == 0
}

fn c_string(name: &str) -> io::Result<CString> {
    CString::new(name).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name"))
}

fn fchmod_fd(fd: RawFd, mode: u32) -> io::Result<()> {
    // SAFETY: fchmod only operates on the valid open descriptor.
    let result = unsafe { libc::fchmod(fd, mode as libc::mode_t) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn openat(dir_fd: RawFd, name: &CStr, flags: libc::c_int, mode: u32) -> io::Result<fs::File> {
    // SAFETY: dir_fd is a valid directory descriptor, name is NUL-terminated, and a new fd is returned.
    let fd = unsafe {
        libc::openat(
            dir_fd,
            name.as_ptr(),
            flags | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: fd is a newly opened descriptor owned by this File.
        Ok(unsafe { fs::File::from_raw_fd(fd) })
    }
}

fn unlinkat(dir_fd: RawFd, name: &CStr) -> io::Result<()> {
    // SAFETY: dir_fd and name are valid for unlinkat.
    let result = unsafe { libc::unlinkat(dir_fd, name.as_ptr(), 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn renameat(dir_fd: RawFd, from: &CStr, to: &CStr) -> io::Result<()> {
    // SAFETY: dir_fd and both NUL-terminated names are valid for renameat.
    let result = unsafe { libc::renameat(dir_fd, from.as_ptr(), dir_fd, to.as_ptr()) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn random_suffix() -> io::Result<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        // SAFETY: the remaining slice is writable for the length passed to getrandom.
        let result = unsafe {
            libc::getrandom(bytes[filled..].as_mut_ptr().cast(), bytes.len() - filled, 0)
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if result == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "random source returned no data",
            ));
        }
        filled += result as usize;
    }
    let mut suffix = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        suffix.push(HEX[usize::from(byte >> 4)] as char);
        suffix.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    Ok(suffix)
}

#[derive(Debug)]
struct RunDir {
    base: PathBuf,
    dir: fs::File,
}

impl RunDir {
    fn open(base: &Path, owner_uid: u32, create: bool) -> io::Result<Self> {
        if create {
            match fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(base)
            {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(base)?;
        let metadata = dir.metadata()?;
        if !metadata.is_dir() || metadata.uid() != owner_uid || metadata.mode() & 0o022 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "run directory is not secure",
            ));
        }
        fchmod_fd(dir.as_raw_fd(), RUN_DIR_MODE)?;
        Ok(Self {
            base: base.to_path_buf(),
            dir,
        })
    }

    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            base: self.base.clone(),
            dir: self.dir.try_clone()?,
        })
    }

    fn fd(&self) -> RawFd {
        self.dir.as_raw_fd()
    }

    fn write_owner(&self, uid: u32) -> io::Result<()> {
        let temp = format!("{OWNER_TEMP_PREFIX}{}", random_suffix()?);
        let temp_name = c_string(&temp)?;
        let owner_name = c_string(OWNER_FILE_NAME)?;
        let mut file = openat(
            self.fd(),
            &temp_name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
            0o600,
        )?;
        let result = (|| -> io::Result<()> {
            fchmod_fd(file.as_raw_fd(), 0o644)?;
            writeln!(file, "{uid}")?;
            file.sync_all()?;
            Ok(())
        })();
        drop(file);
        if let Err(error) = result {
            let _ = unlinkat(self.fd(), &temp_name);
            return Err(error);
        }
        if let Err(error) = renameat(self.fd(), &temp_name, &owner_name) {
            let _ = unlinkat(self.fd(), &temp_name);
            return Err(error);
        }
        Ok(())
    }

    fn read_owner(&self) -> io::Result<Option<u32>> {
        let owner_name = c_string(OWNER_FILE_NAME)?;
        let mut file = match openat(
            self.fd(),
            &owner_name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0,
        ) {
            Ok(file) => file,
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
            Err(error) => return Err(error),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_OWNER_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "tunnel owner file is invalid",
            ));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        text.trim()
            .parse::<u32>()
            .map(Some)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "tunnel owner file is invalid"))
    }

    fn remove_owner(&self) -> io::Result<()> {
        let owner_name = c_string(OWNER_FILE_NAME)?;
        match unlinkat(self.fd(), &owner_name) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn unlink_name(&self, name: &str) -> io::Result<()> {
        let name = c_string(name)?;
        match unlinkat(self.fd(), &name) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn cleanup_stale(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.base)? {
            let entry = entry?;
            let name = entry.file_name();
            let bytes = name.as_bytes();
            let stale = bytes.starts_with(STAGED_CREDENTIAL_PREFIX.as_bytes())
                || bytes.starts_with(OWNER_TEMP_PREFIX.as_bytes());
            if !stale {
                continue;
            }
            let Ok(name) = CString::new(bytes) else {
                continue;
            };
            match unlinkat(self.fd(), &name) {
                Ok(()) => {}
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

struct StagedFiles {
    dir: RunDir,
    names: Vec<String>,
}

impl StagedFiles {
    fn new(dir: &RunDir) -> io::Result<Self> {
        Ok(Self {
            dir: dir.try_clone()?,
            names: Vec::new(),
        })
    }

    fn stage_credential(
        &mut self,
        source: &Path,
        label: &str,
        invoking_uid: u32,
        allow_root_readable: bool,
    ) -> Result<PathBuf, String> {
        let rejected = || format!("{label}: file is missing or not allowed");
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(source)
            .map_err(|_| rejected())?;
        let metadata = file.metadata().map_err(|_| rejected())?;
        if !metadata.is_file()
            || metadata.len() > MAX_CREDENTIAL_BYTES as u64
            || !owner_allowed(
                metadata.uid(),
                metadata.mode(),
                invoking_uid,
                allow_root_readable,
            )
        {
            return Err(rejected());
        }
        let mut contents = Vec::new();
        let read_result = (&mut file)
            .take(MAX_CREDENTIAL_BYTES as u64 + 1)
            .read_to_end(&mut contents);
        drop(file);
        match read_result {
            Ok(_) if contents.len() <= MAX_CREDENTIAL_BYTES => {}
            _ => {
                contents.fill(0);
                return Err(rejected());
            }
        }
        let extension = credential_extension(source);
        let (name, mut staged) = match self.create_staged(&extension) {
            Ok(created) => created,
            Err(error) => {
                contents.fill(0);
                return Err(format!("cannot stage {label}: {error}"));
            }
        };
        let write_result = staged.write_all(&contents).and_then(|()| staged.sync_all());
        drop(staged);
        contents.fill(0);
        if let Err(error) = write_result {
            let _ = self.dir.unlink_name(&name);
            return Err(format!("cannot stage {label}: {error}"));
        }
        let path = self.dir.base.join(&name);
        self.names.push(name);
        Ok(path)
    }

    fn create_staged(&self, extension: &str) -> io::Result<(String, fs::File)> {
        for _ in 0..8 {
            let name = format!(
                "{STAGED_CREDENTIAL_PREFIX}{}{}",
                random_suffix()?,
                extension
            );
            let c_name = c_string(&name)?;
            match openat(
                self.dir.fd(),
                &c_name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
                0o600,
            ) {
                Ok(file) => {
                    if let Err(error) = fchmod_fd(file.as_raw_fd(), 0o600) {
                        let _ = unlinkat(self.dir.fd(), &c_name);
                        return Err(error);
                    }
                    return Ok((name, file));
                }
                Err(error) if error.raw_os_error() == Some(libc::EEXIST) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "cannot allocate staged credential name",
        ))
    }
}

impl Drop for StagedFiles {
    fn drop(&mut self) {
        for name in &self.names {
            if let Err(error) = self.dir.unlink_name(name) {
                eprintln!("portalis-helper: failed to remove staged credential: {error}");
            }
        }
    }
}

fn credential_extension(path: &Path) -> String {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension)
            if !extension.is_empty()
                && extension.len() <= 32
                && extension
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) =>
        {
            format!(".{extension}")
        }
        _ => String::new(),
    }
}

fn verify_hip_script(path: &Path, invoking_uid: u32) -> Result<(), String> {
    let rejected = || file_error("hip_script");
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| rejected())?;
    let metadata = file.metadata().map_err(|_| rejected())?;
    if !metadata.is_file() || !owner_allowed(metadata.uid(), metadata.mode(), invoking_uid, false) {
        return Err(rejected());
    }
    Ok(())
}

#[cfg(test)]
fn write_owner_at(base: &Path, uid: u32) -> io::Result<()> {
    RunDir::open(base, current_euid(), true)?.write_owner(uid)
}

#[cfg(test)]
fn read_owner_at(base: &Path) -> io::Result<Option<u32>> {
    match RunDir::open(base, current_euid(), false) {
        Ok(dir) => dir.read_owner(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
fn remove_owner_at(base: &Path) -> io::Result<()> {
    match RunDir::open(base, current_euid(), false) {
        Ok(dir) => dir.remove_owner(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

struct OwnerGuard {
    dir: RunDir,
}

impl OwnerGuard {
    fn write_in(dir: &RunDir, uid: u32) -> io::Result<Self> {
        let held = dir.try_clone()?;
        held.write_owner(uid)?;
        Ok(Self { dir: held })
    }

    #[cfg(test)]
    fn write(base: &Path, uid: u32) -> io::Result<Self> {
        let dir = RunDir::open(base, current_euid(), true)?;
        Self::write_in(&dir, uid)
    }
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        if let Err(error) = self.dir.remove_owner() {
            eprintln!("portalis-helper: failed to remove tunnel owner: {error}");
        }
    }
}

#[derive(Debug)]
struct ConnectLock {
    _lock: fs::File,
    dir: RunDir,
}

fn acquire_connect_lock_for(base: &Path, owner_uid: u32) -> Result<ConnectLock, String> {
    let dir = RunDir::open(base, owner_uid, true)
        .map_err(|error| format!("cannot prepare run directory: {error}"))?;
    let name = c_string(CONNECT_LOCK_FILE_NAME)
        .map_err(|error| format!("cannot open connection lock: {error}"))?;
    let file = openat(
        dir.fd(),
        &name,
        libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        0o600,
    )
    .map_err(|error| format!("cannot open connection lock: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot open connection lock: {error}"))?;
    if !metadata.is_file() {
        return Err("cannot open connection lock: not a regular file".to_string());
    }
    fchmod_fd(file.as_raw_fd(), 0o600)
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
    Ok(ConnectLock { _lock: file, dir })
}

#[cfg(test)]
fn acquire_connect_lock_at(base: &Path) -> Result<ConnectLock, String> {
    acquire_connect_lock_for(base, current_euid())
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
    line.fill(0);
    let mut req = match parsed {
        Ok(req) => req,
        Err(_) => {
            eprintln!("portalis-helper: invalid request JSON");
            return 1;
        }
    };
    let decoded = decode_hex(&req.payload_hex);
    let mut hex_bytes = std::mem::take(&mut req.payload_hex).into_bytes();
    hex_bytes.fill(0);
    drop(hex_bytes);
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
            payload.fill(0);
            eprintln!("portalis-helper: invalid request: {error}");
            return 1;
        }
    };
    apply_canonical_paths(&mut req, &canonical);
    if let Err(error) = ensure_vpnc_script(&mut req, default_vpnc_script) {
        payload.fill(0);
        eprintln!("portalis-helper: {error}");
        return 1;
    }
    if let Some(hip_script) = canonical.hip_script() {
        if let Err(error) = verify_hip_script(hip_script, invoking_uid) {
            payload.fill(0);
            eprintln!("portalis-helper: invalid request: {error}");
            return 1;
        }
    }
    let mut staged = match StagedFiles::new(dir) {
        Ok(staged) => staged,
        Err(error) => {
            payload.fill(0);
            eprintln!("portalis-helper: cannot prepare staged credentials: {error}");
            return 1;
        }
    };
    if let Some(certificate) = canonical.certificate() {
        match staged.stage_credential(certificate, "certificate", invoking_uid, true) {
            Ok(path) => req.target.options.certificate = path.display().to_string(),
            Err(error) => {
                payload.fill(0);
                eprintln!("portalis-helper: invalid request: {error}");
                return 1;
            }
        }
    }
    if let Some(ssl_key) = canonical.ssl_key() {
        match staged.stage_credential(ssl_key, "ssl_key", invoking_uid, true) {
            Ok(path) => req.target.options.ssl_key = path.display().to_string(),
            Err(error) => {
                payload.fill(0);
                eprintln!("portalis-helper: invalid request: {error}");
                return 1;
            }
        }
    }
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
            payload.fill(0);
            eprintln!("portalis-helper: failed to record tunnel owner: {error}");
            return 1;
        }
    };
    let mut child: Child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            payload.fill(0);
            eprintln!("portalis-helper: failed to start gpclient: {error}");
            return 1;
        }
    };
    let pgid = child.id() as libc::pid_t;

    if password_auth {
        // gpclient reads --passwd-on-stdin as a line.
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
