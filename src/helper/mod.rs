//! Root helper protocol, request validation, and gpclient supervision.
//!
//! The helper is launched by `pkexec` and only ever executes a fixed gpclient
//! path with an argv it builds itself from a validated request.

use crate::backend::gpclient::gpclient_connect_args_for;
use crate::config::{AuthMethod, ConnectTarget};
use crate::options::{
    expand_home, root_protected, vpnc_script_path_allowed, OptionField, VPNC_SCRIPT_ALLOWLIST,
};
use crate::platform::linux::tools::is_executable_file;
use crate::platform::{EnvSnapshot, LinuxToolLocator, ManagedChild, ToolId, ToolLocator};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const HELPER_PATH: &str = "/usr/libexec/portalis/portalis-helper";
pub(crate) const POLICY_PATH: &str = "/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy";
pub(crate) const RUN_DIR: &str = "/run/portalis-helper";
pub(crate) const GPCLIENT_CANDIDATES: &[&str] = &["/usr/bin/gpclient", "/usr/local/bin/gpclient"];
const OWNER_FILE_NAME: &str = "owner";
const CONNECT_LOCK_FILE_NAME: &str = "connect.lock";
const REQUEST_ALARM_SECONDS: u32 = 15;

// Payload plus the optional newline must always fit in a fresh 64 KiB pipe
// buffer, so writing the credential to gpclient's stdin cannot block before the
// control thread starts and the helper keeps handling the control channel.
pub(crate) const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
const MAX_REQUEST_LINE_BYTES: usize = 256 * 1024;
const MAX_CONTROL_LINE_BYTES: usize = 1024;
const CONTROL_KILL_DELAY: Duration = Duration::from_secs(5);
const HELPER_STOP_GRACE: Duration = Duration::from_secs(6);

const USAGE: &str = "usage: portalis-helper <check|disconnect|connect>";

fn privilege_override(env: &EnvSnapshot) -> Option<String> {
    env.get_lossy("PORTALIS_PRIVILEGE")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

/// Resolve `pkexec` via the platform tool locator, falling back to `PATH`.
pub(crate) fn find_pkexec(env: &EnvSnapshot, tools: &dyn ToolLocator) -> Option<PathBuf> {
    if let Some(tool) = tools.locate(ToolId::Pkexec) {
        if tool.path.is_absolute() {
            return Some(tool.path);
        }
    }
    env.path_dirs().into_iter().find_map(|dir| {
        if !dir.is_absolute() {
            return None;
        }
        let candidate = dir.join("pkexec");
        is_executable_file(&candidate).then_some(candidate)
    })
}

/// True when the installed root helper and its polkit action can be used.
pub fn helper_available() -> bool {
    let env = EnvSnapshot::from_process();
    let path_dirs = env.path_dirs();
    let tools = LinuxToolLocator::new(env.clone(), path_dirs);
    helper_available_for(&env, &tools)
}

/// [`helper_available`] against an injected environment and tool locator.
pub(crate) fn helper_available_for(env: &EnvSnapshot, tools: &dyn ToolLocator) -> bool {
    helper_available_at(env, tools, Path::new(HELPER_PATH), Path::new(POLICY_PATH))
}

pub(crate) fn helper_available_at(
    env: &EnvSnapshot,
    tools: &dyn ToolLocator,
    helper_path: &Path,
    policy_path: &Path,
) -> bool {
    match privilege_override(env).as_deref() {
        Some("sudo") | Some("doas") | Some("none") => return false,
        Some("helper") => return true,
        _ => {}
    }
    fs::metadata(helper_path).is_ok_and(|metadata| metadata.is_file())
        && policy_path.exists()
        && find_pkexec(env, tools).is_some()
}

/// Managed child for a spawned `pkexec portalis-helper connect` process.
///
/// Unlike a plain child its stdin pipe is kept open as a control channel:
/// `request_stop` sends `"stop\n"`, and dropping the struct closes stdin so
/// the helper treats EOF as a stop request.
pub(crate) struct HelperChild {
    // Declared before `inner` so dropping this struct closes stdin (EOF) before
    // the inner child is dropped and reaped.
    stdin: Option<Box<dyn Write + Send>>,
    inner: Box<dyn ManagedChild>,
    stop_deadline: Option<Instant>,
}

impl HelperChild {
    pub(crate) fn new(mut inner: Box<dyn ManagedChild>) -> Self {
        let stdin = inner.take_stdin();
        Self {
            stdin,
            inner,
            stop_deadline: None,
        }
    }

    /// Write the one connect request line while keeping the control pipe open.
    pub(crate) fn write_initial(&mut self, data: &[u8]) -> io::Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "portalis-helper stdin is not piped",
            )
        })?;
        stdin.write_all(data)?;
        stdin.flush()
    }

    fn send_control(&mut self, line: &[u8]) -> bool {
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        stdin.write_all(line).and_then(|()| stdin.flush()).is_ok()
    }
}

impl ManagedChild for HelperChild {
    fn pid(&self) -> u32 {
        self.inner.pid()
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.inner.take_stdin()
    }

    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.inner.take_stdout()
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.inner.take_stderr()
    }

    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.inner.try_wait()
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        self.inner.wait()
    }

    fn terminate(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.stop_deadline.is_none() {
            let _ = self.request_stop();
        }
        let deadline = self
            .stop_deadline
            .take()
            .unwrap_or_else(|| Instant::now() + HELPER_STOP_GRACE);
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(Some(status));
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        // Closing stdin sends EOF, which makes the helper escalate to SIGKILL,
        // then fall back to the inner termination path.
        self.stdin = None;
        self.inner.terminate()
    }

    fn is_grouped(&self) -> bool {
        self.inner.is_grouped()
    }

    fn request_stop(&mut self) -> bool {
        if self.send_control(b"stop\n") {
            self.stop_deadline
                .get_or_insert_with(|| Instant::now() + HELPER_STOP_GRACE);
            true
        } else {
            false
        }
    }
}

/// One connect request sent by the unprivileged app over the helper's stdin.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectRequest {
    pub(crate) target: ConnectTarget,
    pub(crate) payload_hex: String,
}

impl fmt::Debug for ConnectRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectRequest")
            .field("target", &self.target)
            .field("payload_hex", &"<redacted>")
            .finish()
    }
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        encoded.push(HEX[usize::from(byte >> 4)] as char);
        encoded.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex payload has an odd number of digits".to_string());
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0])
            .ok_or_else(|| "hex payload contains an invalid digit".to_string())?;
        let low = hex_nibble(pair[1])
            .ok_or_else(|| "hex payload contains an invalid digit".to_string())?;
        decoded.push((high << 4) | low);
    }
    Ok(decoded)
}

fn owner_allowed(uid: u32, invoking_uid: u32) -> bool {
    uid == 0 || uid == invoking_uid
}

fn validate_token(name: &str, value: &str, required: bool) -> Result<(), String> {
    if required && value.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    if value.starts_with('-') {
        return Err(format!("{name} must not start with '-'"));
    }
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(format!(
            "{name} must not contain whitespace or control characters"
        ));
    }
    Ok(())
}

fn file_error(field: &str) -> String {
    format!("{field}: file is missing or not allowed")
}

fn option_field_name(field: OptionField) -> Option<&'static str> {
    match field {
        OptionField::HipScript => Some("hip_script"),
        OptionField::Certificate => Some("certificate"),
        OptionField::SslKey => Some("ssl_key"),
        OptionField::VpncScript => Some("vpnc_script"),
        _ => None,
    }
}

fn canonical_metadata(path: &str, label: &str) -> Result<(PathBuf, fs::Metadata), String> {
    let expanded = expand_home(path.trim());
    let canonical = fs::canonicalize(&expanded)
        .map_err(|error| format!("{label} cannot be resolved: {error}"))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|error| format!("{label} metadata cannot be read: {error}"))?;
    Ok((canonical, metadata))
}

fn validate_root_ancestors(path: &Path, label: &str) -> Result<(), String> {
    for ancestor in path.ancestors().skip(1) {
        let directory = fs::metadata(ancestor)
            .map_err(|error| format!("{label} directory cannot be read: {error}"))?;
        if !directory.is_dir() {
            return Err(format!("{label} has a non-directory parent"));
        }
        if !root_protected(directory.uid(), directory.mode()) {
            return Err(format!(
                "{label} directory {} must be owned by root with no group or other write permission",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

fn validate_vpnc_script(script: &str) -> Result<PathBuf, String> {
    let (canonical, metadata) = canonical_metadata(script, "vpnc_script")?;
    if !metadata.is_file() {
        return Err("vpnc_script must be a regular file".to_string());
    }
    if !root_protected(metadata.uid(), metadata.mode()) {
        return Err(
            "vpnc_script must be owned by root with no group or other write permission".to_string(),
        );
    }
    validate_root_ancestors(&canonical, "vpnc_script")?;
    if !vpnc_script_path_allowed(&canonical) {
        return Err(
            "vpnc_script must be a vpnc-script installed by your system or placed in /etc/vpnc/"
                .to_string(),
        );
    }
    Ok(canonical)
}

fn select_default_vpnc_script(
    candidates: &[&str],
    validate: impl Fn(&str) -> Result<PathBuf, String>,
) -> Option<PathBuf> {
    candidates
        .iter()
        .find_map(|candidate| validate(candidate).ok())
}

fn default_vpnc_script() -> Option<PathBuf> {
    select_default_vpnc_script(VPNC_SCRIPT_ALLOWLIST, validate_vpnc_script)
}

fn apply_default_vpnc_script(req: &mut ConnectRequest, resolve: impl FnOnce() -> Option<PathBuf>) {
    if !req.target.options.vpnc_script.trim().is_empty() {
        return;
    }
    if let Some(script) = resolve() {
        req.target.options.vpnc_script = script.display().to_string();
    }
}

fn validate_owned_file(
    path: &str,
    label: &str,
    invoking_uid: u32,
    require_regular_file: bool,
) -> Result<PathBuf, String> {
    let (canonical, metadata) = canonical_metadata(path, label)?;
    if require_regular_file && !metadata.is_file() {
        return Err(format!("{label} must be a regular file"));
    }
    if !owner_allowed(metadata.uid(), invoking_uid) {
        return Err(format!(
            "{label} must be owned by the invoking user or root"
        ));
    }
    Ok(canonical)
}

/// Canonical absolute paths resolved by [`validate_request`].
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CanonicalPaths {
    pub(crate) vpnc_script: Option<PathBuf>,
    pub(crate) certificate: Option<PathBuf>,
    pub(crate) ssl_key: Option<PathBuf>,
    pub(crate) hip_script: Option<PathBuf>,
}

/// Validate every field of a connect request against the invoking uid.
pub(crate) fn validate_request(
    req: &ConnectRequest,
    invoking_uid: u32,
) -> Result<CanonicalPaths, String> {
    let options = &req.target.options;
    // The app expands `~/` as the invoking user before sending the request. The
    // helper runs as root and must never resolve a non-absolute path.
    for (field, value) in [
        ("certificate", &options.certificate),
        ("ssl_key", &options.ssl_key),
        ("hip_script", &options.hip_script),
        ("vpnc_script", &options.vpnc_script),
    ] {
        let path = value.trim();
        if !path.is_empty() && !path.starts_with('/') {
            return Err(format!("{field} must be an absolute path"));
        }
    }
    options
        .validate()
        .map_err(|error| format!("invalid connection option: {error}"))?;
    options
        .validate_with_files()
        .map_err(|error| match option_field_name(error.field) {
            Some(field) => file_error(field),
            None => format!("invalid connection option or file: {error}"),
        })?;

    validate_token("host", &req.target.host, true)?;
    validate_token("username", &req.target.username, false)?;

    let mut paths = CanonicalPaths::default();
    if !options.vpnc_script.trim().is_empty() {
        paths.vpnc_script = Some(
            validate_vpnc_script(&options.vpnc_script).map_err(|_| file_error("vpnc_script"))?,
        );
    }
    if !options.certificate.trim().is_empty() {
        paths.certificate = Some(
            validate_owned_file(&options.certificate, "certificate", invoking_uid, true)
                .map_err(|_| file_error("certificate"))?,
        );
    }
    if !options.ssl_key.trim().is_empty() {
        paths.ssl_key = Some(
            validate_owned_file(&options.ssl_key, "ssl_key", invoking_uid, true)
                .map_err(|_| file_error("ssl_key"))?,
        );
    }
    if !options.hip_script.trim().is_empty() {
        paths.hip_script = Some(
            validate_owned_file(&options.hip_script, "hip_script", invoking_uid, false)
                .map_err(|_| file_error("hip_script"))?,
        );
    }

    let payload = decode_hex(&req.payload_hex)?;
    if payload
        .iter()
        .any(|&byte| matches!(byte, b'\n' | b'\r' | 0))
    {
        return Err("invalid payload".to_string());
    }
    if payload.is_empty() {
        return Err("payload must not be empty".to_string());
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err("payload is too large".to_string());
    }
    Ok(paths)
}

/// Rewrite the request's configured file options to the canonical paths that
/// validation approved, so argv cannot point at a swapped symlink.
pub(crate) fn apply_canonical_paths(req: &mut ConnectRequest, paths: &CanonicalPaths) {
    let options = &mut req.target.options;
    if let Some(path) = &paths.vpnc_script {
        options.vpnc_script = path.display().to_string();
    }
    if let Some(path) = &paths.certificate {
        options.certificate = path.display().to_string();
    }
    if let Some(path) = &paths.ssl_key {
        options.ssl_key = path.display().to_string();
    }
    if let Some(path) = &paths.hip_script {
        options.hip_script = path.display().to_string();
    }
}

/// Build the exact gpclient argv from the existing shared builder.
pub(crate) fn build_argv(req: &ConnectRequest, invoking_user: &str) -> Vec<String> {
    gpclient_connect_args_for(&req.target, Some(invoking_user.to_string()))
}

/// Resolve the first installed gpclient candidate that is safe to execute as root.
pub(crate) fn resolve_gpclient() -> Result<PathBuf, String> {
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
