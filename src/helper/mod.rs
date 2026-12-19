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

pub const HELPER_PATH: &str = "/usr/libexec/portalis/portalis-helper";
pub const POLICY_PATH: &str = "/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy";
pub const RUN_DIR: &str = "/run/portalis-helper";
pub const GPCLIENT_CANDIDATES: &[&str] = &["/usr/bin/gpclient", "/usr/local/bin/gpclient"];
const OWNER_FILE_NAME: &str = "owner";
const CONNECT_LOCK_FILE_NAME: &str = "connect.lock";
const REQUEST_ALARM_SECONDS: u32 = 15;

// Payload plus the optional newline must always fit in a fresh 64 KiB pipe
// buffer, so writing the credential to gpclient's stdin cannot block before the
// control thread starts and the helper keeps handling the control channel.
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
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
pub fn find_pkexec(env: &EnvSnapshot, tools: &dyn ToolLocator) -> Option<PathBuf> {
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
pub fn helper_available_for(env: &EnvSnapshot, tools: &dyn ToolLocator) -> bool {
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
pub struct HelperChild {
    // Declared before `inner` so dropping this struct closes stdin (EOF) before
    // the inner child is dropped and reaped.
    stdin: Option<Box<dyn Write + Send>>,
    inner: Box<dyn ManagedChild>,
    stop_deadline: Option<Instant>,
}

impl HelperChild {
    pub fn new(mut inner: Box<dyn ManagedChild>) -> Self {
        let stdin = inner.take_stdin();
        Self {
            stdin,
            inner,
            stop_deadline: None,
        }
    }

    /// Write the one connect request line while keeping the control pipe open.
    pub fn write_initial(&mut self, data: &[u8]) -> io::Result<()> {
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
pub struct ConnectRequest {
    pub target: ConnectTarget,
    pub payload_hex: String,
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

/// Encode bytes as lowercase hexadecimal.
pub fn encode_hex(bytes: &[u8]) -> String {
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

/// Decode a hexadecimal string (either case) into bytes.
pub fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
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
pub struct CanonicalPaths {
    pub vpnc_script: Option<PathBuf>,
    pub certificate: Option<PathBuf>,
    pub ssl_key: Option<PathBuf>,
    pub hip_script: Option<PathBuf>,
}

/// Validate every field of a connect request against the invoking uid.
pub fn validate_request(req: &ConnectRequest, invoking_uid: u32) -> Result<CanonicalPaths, String> {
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
pub fn apply_canonical_paths(req: &mut ConnectRequest, paths: &CanonicalPaths) {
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
pub fn build_argv(req: &ConnectRequest, invoking_user: &str) -> Vec<String> {
    gpclient_connect_args_for(&req.target, Some(invoking_user.to_string()))
}

/// Resolve the first installed gpclient candidate that is safe to execute as root.
pub fn resolve_gpclient() -> Result<PathBuf, String> {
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
            send_group_signal(pgid, libc::SIGTERM);
            let _ = child.kill();
            let _ = child.wait();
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
        send_group_signal(pgid, libc::SIGTERM);
        let _ = child.kill();
        let _ = child.wait();
        return 1;
    }

    let spawned = thread::Builder::new()
        .name("portalis-helper-control".to_string())
        .spawn(move || control_loop(&mut stdin, pgid));
    if let Err(error) = spawned {
        eprintln!("portalis-helper: failed to start control thread: {error}");
        send_group_signal(pgid, libc::SIGTERM);
        let _ = child.kill();
        let _ = child.wait();
        return 1;
    }

    match child.wait() {
        Ok(status) => status_code(status),
        Err(error) => {
            eprintln!("portalis-helper: failed to wait for gpclient: {error}");
            send_group_signal(pgid, libc::SIGTERM);
            let _ = child.kill();
            let _ = child.wait();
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
mod tests {
    use super::*;
    use crate::backend::gpclient::gpclient_connect_args_for;
    use crate::config::{ClientOs, ConnectMode, ConnectionOptions};
    use crate::platform::linux::test_support::TempDir;
    use std::io::Cursor;
    use std::sync::Arc;

    fn sample_target() -> ConnectTarget {
        ConnectTarget {
            mode: ConnectMode::Portal,
            host: "vpn.example.com".to_string(),
            username: "alice".to_string(),
            client_os: ClientOs::Linux,
            options: ConnectionOptions::default(),
        }
    }

    fn request(target: ConnectTarget, payload: &[u8]) -> ConnectRequest {
        ConnectRequest {
            target,
            payload_hex: encode_hex(payload),
        }
    }

    fn valid_request() -> ConnectRequest {
        request(sample_target(), b"cookie-value")
    }

    fn current_uid() -> u32 {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    #[test]
    fn hex_round_trips_and_rejects_bad_input() {
        for bytes in [
            &b""[..],
            &b"\x00"[..],
            &b"hello world"[..],
            &[0xff, 0x00, 0x7f, 0x80][..],
        ] {
            let encoded = encode_hex(bytes);
            assert_eq!(decode_hex(&encoded).unwrap(), bytes);
        }
        assert_eq!(encode_hex(&[0x0a, 0xff]), "0aff");
        assert_eq!(decode_hex("0AFF").unwrap(), vec![0x0a, 0xff]);
        assert!(decode_hex("abc").is_err());
        assert!(decode_hex("zz").is_err());
        assert!(decode_hex("0g").is_err());
        assert!(decode_hex(" 0a").is_err());
    }

    #[test]
    fn debug_redacts_payload() {
        let req = request(sample_target(), b"super-secret-cookie");
        let debug = format!("{req:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains(&req.payload_hex));
        assert!(!debug.contains("super-secret-cookie"));
    }

    #[test]
    fn ownership_predicates_enforce_root_and_invoking_uid() {
        assert!(root_protected(0, 0o755));
        assert!(root_protected(0, 0o700));
        assert!(!root_protected(0, 0o775));
        assert!(!root_protected(0, 0o757));
        assert!(!root_protected(1000, 0o755));
        assert!(owner_allowed(0, 1000));
        assert!(owner_allowed(1000, 1000));
        assert!(!owner_allowed(1001, 1000));
    }

    #[test]
    fn accepts_valid_request_with_owned_files() {
        let dir = TempDir::new("helper-valid");
        let cert = dir.write_file("client.pem", b"cert", 0o600);
        let key = dir.write_file("client.key", b"key", 0o600);
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let uid = current_uid();
        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        req.target.options.ssl_key = key.display().to_string();
        req.target.options.hip = true;
        req.target.options.hip_script = hip.display().to_string();
        assert!(validate_request(&req, uid).is_ok());
    }

    #[test]
    fn rejects_invalid_options() {
        let mut req = valid_request();
        req.target.options.mtu = Some(0);
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.options.certificate = "/definitely/missing/portalis-cert.pem".to_string();
        assert!(validate_request(&req, current_uid()).is_err());
    }

    #[test]
    fn rejects_bad_host_and_username() {
        let mut req = valid_request();
        req.target.host.clear();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.host = "-oops.example.com".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.host = "vpn.example.com extra".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.host = "vpn.example.com\n".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.username = "-alice".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.username = "al ice".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.username = "alice\x07".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.target.username.clear();
        assert!(validate_request(&req, current_uid()).is_ok());
    }

    #[test]
    fn rejects_user_owned_vpnc_script() {
        let dir = TempDir::new("helper-vpnc");
        let script = dir.write_file("vpnc.sh", b"#!/bin/sh\n", 0o755);
        let mut req = valid_request();
        req.target.options.vpnc_script = script.display().to_string();
        let error = validate_request(&req, current_uid()).unwrap_err();
        assert_eq!(error, "vpnc_script: file is missing or not allowed");
    }

    #[test]
    fn rejects_non_vpnc_scripts_even_when_root_owned() {
        for script in ["/bin/sh", "/bin/bash", "/usr/bin/python3"] {
            if !Path::new(script).exists() {
                continue;
            }
            let mut req = valid_request();
            req.target.options.vpnc_script = script.to_string();
            let error = validate_request(&req, current_uid()).unwrap_err();
            assert_eq!(
                error, "vpnc_script: file is missing or not allowed",
                "{script}"
            );
        }
    }

    #[test]
    fn default_vpnc_script_uses_first_candidate_that_validates() {
        let seen = std::cell::RefCell::new(Vec::new());
        let selected = select_default_vpnc_script(&["/first", "/second", "/third"], |candidate| {
            seen.borrow_mut().push(candidate.to_string());
            match candidate {
                "/first" => Err("missing".to_string()),
                "/second" => Ok(PathBuf::from("/canonical/second")),
                _ => panic!("must stop at the first valid script"),
            }
        });
        assert_eq!(selected, Some(PathBuf::from("/canonical/second")));
        assert_eq!(*seen.borrow(), vec!["/first", "/second"]);

        let none =
            select_default_vpnc_script(&["/first", "/second"], |_| Err("missing".to_string()));
        assert_eq!(none, None);
    }

    #[test]
    fn default_vpnc_script_is_added_to_argv_only_when_configured_empty() {
        let mut req = valid_request();
        apply_default_vpnc_script(&mut req, || {
            Some(PathBuf::from("/usr/libexec/gpclient/vpnc-script"))
        });
        let argv = build_argv(&req, "alice");
        assert!(argv.contains(&"--script=/usr/libexec/gpclient/vpnc-script".to_string()));

        let mut req = valid_request();
        req.target.options.vpnc_script = "/etc/vpnc/custom-script".to_string();
        apply_default_vpnc_script(&mut req, || {
            panic!("configured script must not be replaced")
        });
        assert_eq!(req.target.options.vpnc_script, "/etc/vpnc/custom-script");

        let mut req = valid_request();
        apply_default_vpnc_script(&mut req, || None);
        assert!(req.target.options.vpnc_script.is_empty());
        let argv = build_argv(&req, "alice");
        assert!(!argv.iter().any(|arg| arg.starts_with("--script=")));
    }

    #[test]
    fn rejects_non_absolute_and_tilde_paths() {
        let dir = TempDir::new("helper-relative");
        let cert = dir.write_file("client.pem", b"cert", 0o600);
        let key = dir.write_file("client.key", b"key", 0o600);
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let uid = current_uid();

        for (field, value) in [
            ("certificate", "~/client.pem"),
            ("certificate", "relative.pem"),
            ("certificate", "~"),
            ("ssl_key", "~/client.key"),
            ("hip_script", "~/hip.sh"),
            ("vpnc_script", "~/vpnc.sh"),
        ] {
            let mut req = valid_request();
            req.target.options.certificate = cert.display().to_string();
            req.target.options.ssl_key = key.display().to_string();
            req.target.options.hip = true;
            req.target.options.hip_script = hip.display().to_string();
            let target_field = match field {
                "certificate" => &mut req.target.options.certificate,
                "ssl_key" => &mut req.target.options.ssl_key,
                "hip_script" => &mut req.target.options.hip_script,
                "vpnc_script" => &mut req.target.options.vpnc_script,
                _ => unreachable!(),
            };
            *target_field = value.to_string();
            let error = validate_request(&req, uid).unwrap_err();
            assert!(
                error.starts_with(field) && error.contains("absolute"),
                "{field} {value}: {error}"
            );
        }
    }

    #[test]
    fn file_validation_errors_do_not_leak_existence_or_ownership() {
        let dir = TempDir::new("helper-generic-errors");
        let cert = dir.write_file("client.pem", b"cert", 0o600);
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let uid = current_uid();

        let missing = dir.join("does-not-exist.pem");
        let mut req = valid_request();
        req.target.options.certificate = missing.display().to_string();
        let error = validate_request(&req, uid).unwrap_err();
        assert_eq!(error, "certificate: file is missing or not allowed");
        assert!(!error.contains(&missing.display().to_string()));

        let mut req = valid_request();
        req.target.options.hip = true;
        req.target.options.hip_script = missing.display().to_string();
        let error = validate_request(&req, uid).unwrap_err();
        assert_eq!(error, "hip_script: file is missing or not allowed");

        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        req.target.options.ssl_key = dir.join("missing.key").display().to_string();
        let error = validate_request(&req, uid).unwrap_err();
        assert_eq!(error, "ssl_key: file is missing or not allowed");

        if uid != 0 {
            let foreign_uid = if uid == u32::MAX { 1 } else { uid + 1 };
            let mut req = valid_request();
            req.target.options.certificate = cert.display().to_string();
            let error = validate_request(&req, foreign_uid).unwrap_err();
            assert_eq!(error, "certificate: file is missing or not allowed");
        }

        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        req.target.options.hip_script = hip.display().to_string();
        assert!(validate_request(&req, uid).is_ok());
    }

    #[test]
    fn canonical_paths_replace_symlinks_before_building_argv() {
        let dir = TempDir::new("helper-canonical");
        let cert = dir.write_file("client.pem", b"cert", 0o600);
        let key = dir.write_file("client.key", b"key", 0o600);
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let cert_link = dir.join("client-link.pem");
        let key_link = dir.join("client-link.key");
        let hip_link = dir.join("hip-link.sh");
        use std::os::unix::fs::symlink;
        symlink(&cert, &cert_link).unwrap();
        symlink(&key, &key_link).unwrap();
        symlink(&hip, &hip_link).unwrap();

        let mut req = valid_request();
        req.target.options.certificate = cert_link.display().to_string();
        req.target.options.ssl_key = key_link.display().to_string();
        req.target.options.hip = true;
        req.target.options.hip_script = hip_link.display().to_string();
        // Use an installed root-owned vpnc-script when the system has one to
        // cover the root-only vpnc_script path too.
        let vpnc_expected = VPNC_SCRIPT_ALLOWLIST
            .iter()
            .find_map(|candidate| validate_vpnc_script(candidate).ok());
        if let Some(expected) = &vpnc_expected {
            let vpnc_link = dir.join("vpnc-link.sh");
            symlink(expected, &vpnc_link).unwrap();
            req.target.options.vpnc_script = vpnc_link.display().to_string();
        }

        let paths = validate_request(&req, current_uid()).expect("request validates");
        apply_canonical_paths(&mut req, &paths);
        let canonical_cert = fs::canonicalize(&cert).unwrap();
        let canonical_key = fs::canonicalize(&key).unwrap();
        let canonical_hip = fs::canonicalize(&hip).unwrap();
        assert_eq!(
            req.target.options.certificate,
            canonical_cert.display().to_string()
        );
        assert_eq!(
            req.target.options.ssl_key,
            canonical_key.display().to_string()
        );
        assert_eq!(
            req.target.options.hip_script,
            canonical_hip.display().to_string()
        );

        let argv = build_argv(&req, "alice");
        assert!(argv.contains(&format!("--certificate={}", canonical_cert.display())));
        assert!(argv.contains(&format!("--sslkey={}", canonical_key.display())));
        assert!(argv.contains(&format!("--hip={}", canonical_hip.display())));
        assert!(!argv
            .iter()
            .any(|arg| arg.contains(&cert_link.display().to_string())));
        if let Some(expected) = &vpnc_expected {
            assert_eq!(
                req.target.options.vpnc_script,
                expected.display().to_string()
            );
            assert!(argv.contains(&format!("--script={}", expected.display())));
        }
    }

    #[test]
    fn status_code_remaps_gpclient_126_and_127_to_1() {
        use std::os::unix::process::ExitStatusExt;
        for (raw, expected) in [
            (0, 0),
            (2 << 8, 2),
            (125 << 8, 125),
            (126 << 8, 1),
            (127 << 8, 1),
            (libc::SIGKILL, 128 + libc::SIGKILL),
        ] {
            // `from_raw` expects a wait status: exit codes live in the high byte.

            assert_eq!(status_code(ExitStatus::from_raw(raw)), expected, "{raw}");
        }
    }

    #[test]
    fn gpclient_pre_exec_resets_sighup_to_default() {
        // Child ignores SIGHUP, then runs our reset in pre_exec. If the reset
        // works, the shell dies from SIGHUP instead of printing "survived".
        let mut command = Command::new("sh");
        command.arg("-c").arg("kill -HUP $$; echo survived");
        // SAFETY: the closure only calls async-signal-safe signal(2).
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                reset_sighup_to_default();
                Ok(())
            });
        }
        let output = command.output().expect("spawn child");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("survived"));
        assert_eq!(output.status.signal(), Some(libc::SIGHUP));

        // A child that keeps SIGHUP ignored survives and prints.
        let mut command = Command::new("sh");
        command.arg("-c").arg("kill -HUP $$; echo survived");
        // SAFETY: the closure only calls async-signal-safe signal(2).
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                Ok(())
            });
        }
        let output = command.output().expect("spawn child");
        assert!(String::from_utf8_lossy(&output.stdout).contains("survived"));
    }

    #[test]
    fn parent_death_signal_can_be_cleared() {
        // SAFETY: prctl with PR_SET/GET_PDEATHSIG only touches this process's
        // parent-death signal.
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            let mut current: libc::c_int = -1;
            libc::prctl(libc::PR_GET_PDEATHSIG, &mut current);
            assert_eq!(current, libc::SIGTERM);
            libc::prctl(libc::PR_SET_PDEATHSIG, 0);
            let mut cleared: libc::c_int = -1;
            libc::prctl(libc::PR_GET_PDEATHSIG, &mut cleared);
            assert_eq!(cleared, 0);
        }
    }

    #[test]
    fn rejects_foreign_owned_certificate_key_and_hip() {
        let dir = TempDir::new("helper-owner");
        let cert = dir.write_file("client.pem", b"cert", 0o600);
        let key = dir.write_file("client.key", b"key", 0o600);
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let uid = current_uid();
        if uid == 0 {
            // Root-owned files are always allowed; the pure predicate covers
            // the rejection policy when running the tests as root.
            assert!(owner_allowed(uid, 1234));
            return;
        }
        let foreign_uid = uid.checked_add(1).unwrap_or(1);
        let foreign_uid = if foreign_uid == 0 { 1 } else { foreign_uid };

        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        assert!(validate_request(&req, foreign_uid).is_err());

        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        req.target.options.ssl_key = key.display().to_string();
        assert!(validate_request(&req, uid).is_ok());
        assert!(validate_request(&req, foreign_uid).is_err());

        let mut req = valid_request();
        req.target.options.hip = true;
        req.target.options.hip_script = hip.display().to_string();
        assert!(validate_request(&req, uid).is_ok());
        assert!(validate_request(&req, foreign_uid).is_err());
    }

    #[test]
    fn rejects_bad_payloads() {
        let mut req = valid_request();
        req.payload_hex = String::new();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.payload_hex = "not-hex".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let mut req = valid_request();
        req.payload_hex = "abc".to_string();
        assert!(validate_request(&req, current_uid()).is_err());

        let max_payload = vec![b'x'; MAX_PAYLOAD_BYTES];
        let mut req = request(sample_target(), &max_payload);
        assert!(validate_request(&req, current_uid()).is_ok());
        let too_large = vec![b'x'; MAX_PAYLOAD_BYTES + 1];
        req.payload_hex = encode_hex(&too_large);
        assert!(validate_request(&req, current_uid()).is_err());
    }

    #[test]
    fn rejects_multiline_or_nul_payloads() {
        for payload in [&b"pw\nrest"[..], &b"pw\r"[..], &b"a\0b"[..]] {
            let req = request(sample_target(), payload);
            let error = validate_request(&req, current_uid()).unwrap_err();
            assert_eq!(error, "invalid payload", "{payload:?}");
        }
    }

    #[test]
    fn build_argv_matches_shared_builder() {
        let req = valid_request();
        assert_eq!(
            build_argv(&req, "alice"),
            gpclient_connect_args_for(&req.target, Some("alice".to_string()))
        );

        let dir = TempDir::new("helper-hip-argv");
        let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
        let mut req = valid_request();
        req.target.mode = ConnectMode::Gateway;
        req.target.options.hip = true;
        req.target.options.hip_script = hip.display().to_string();
        let argv = build_argv(&req, "alice");
        assert_eq!(
            argv,
            gpclient_connect_args_for(&req.target, Some("alice".to_string()))
        );
        assert!(argv.contains(&format!("--hip={}", hip.display())));
        assert!(argv.contains(&"--hip-user=alice".to_string()));
    }

    #[test]
    fn resolve_gpclient_rejects_unsafe_predicate_values() {
        assert!(!root_protected(1000, 0o755));
        assert!(!root_protected(0, 0o775));
        assert!(root_protected(0, 0o755));
    }

    #[test]
    fn resolve_gpclient_requires_executable_root_protected_candidate_and_ancestors() {
        let error =
            resolve_gpclient_from(&["/definitely/missing/gpclient", "/etc/passwd"]).unwrap_err();
        assert!(error.contains("not executable"), "{error}");

        let dir = TempDir::new("helper-gpclient-ancestors");
        let open = dir.mkdir("open");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
        let error = validate_root_ancestors(&open.join("gpclient"), "gpclient").unwrap_err();
        assert!(error.contains("must be owned by root"), "{error}");
    }

    #[test]
    fn disconnect_ownership_decision_and_owner_file_lifecycle() {
        assert!(may_disconnect(None, 1000));
        assert!(may_disconnect(Some(1000), 1000));
        assert!(!may_disconnect(Some(1000), 1001));
        assert!(!may_disconnect(Some(0), 1000));
        assert!(may_disconnect(Some(1000), 0));
        assert!(may_disconnect(Some(0), 0));

        let dir = TempDir::new("helper-owner-file");
        let base = dir.join("run");

        write_owner_at(&base, 1234).unwrap();
        assert_eq!(read_owner_at(&base).unwrap(), Some(1234));
        assert_eq!(
            fs::metadata(&base).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(owner_path(&base))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        let entries: Vec<_> = fs::read_dir(&base)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from(OWNER_FILE_NAME)]);

        write_owner_at(&base, 5678).unwrap();
        assert_eq!(read_owner_at(&base).unwrap(), Some(5678));

        {
            let _owner = OwnerGuard::write(&base, 4321).unwrap();
            assert_eq!(read_owner_at(&base).unwrap(), Some(4321));
        }
        assert_eq!(read_owner_at(&base).unwrap(), None);
        remove_owner_at(&base).unwrap();

        let other = TempDir::new("helper-owner-refuse");
        write_owner_at(other.path(), 1000).unwrap();
        assert_eq!(
            run_with_base(
                &["disconnect".to_string()],
                Cursor::new(Vec::new()),
                1001,
                "bob",
                other.path(),
            ),
            1
        );
    }

    #[test]
    fn connect_lock_rejects_second_holder_until_released() {
        let dir = TempDir::new("helper-connect-lock");
        let base = dir.join("run");
        let first = acquire_connect_lock_at(&base).expect("first lock succeeds");
        assert_eq!(
            fs::metadata(connect_lock_path(&base))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let error = acquire_connect_lock_at(&base).expect_err("second lock must fail");
        assert_eq!(error, "another connection is already running");
        drop(first);
        let _second = acquire_connect_lock_at(&base).expect("lock works after release");
    }

    #[test]
    fn run_rejects_bad_action_without_spawning() {
        let stdin = Cursor::new(Vec::new());
        assert_eq!(run(&["bogus".to_string()], stdin, 1000, "alice"), 2);
        let stdin = Cursor::new(Vec::new());
        assert_eq!(run(&[], stdin, 1000, "alice"), 2);
        let stdin = Cursor::new(Vec::new());
        assert_eq!(
            run(
                &["check".to_string(), "extra".to_string()],
                stdin,
                1000,
                "alice"
            ),
            2
        );
        let stdin = Cursor::new(Vec::new());
        assert_eq!(run(&["check".to_string()], stdin, 1000, "alice"), 0);
    }

    #[test]
    fn run_rejects_oversized_json_without_spawning() {
        let dir = TempDir::new("helper-oversized-json");
        let mut line = vec![b' '; MAX_REQUEST_LINE_BYTES + 1];
        line.push(b'\n');
        let stdin = Cursor::new(line);
        assert_ne!(
            run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
            0
        );
    }

    #[test]
    fn run_rejects_invalid_json_and_invalid_request_without_spawning() {
        let dir = TempDir::new("helper-invalid-json");
        let stdin = Cursor::new(b"{not json\n".to_vec());
        assert_ne!(
            run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
            0
        );

        let mut req = valid_request();
        req.target.host = "-bad.example.com".to_string();
        let json = serde_json::to_vec(&req).unwrap();
        let mut line = json;
        line.push(b'\n');
        let stdin = Cursor::new(line);
        assert_ne!(
            run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
            0
        );
    }

    #[test]
    fn request_line_reader_splits_lines_preserving_following_commands() {
        let data = b"{\"a\":1}\nstop\n";
        let mut reader = Cursor::new(&data[..]);
        let first = read_request_line(&mut reader).unwrap();
        assert_eq!(first, b"{\"a\":1}");
        let second = read_control_line(&mut reader).unwrap().unwrap();
        assert_eq!(second, b"stop");
        assert!(read_control_line(&mut reader).unwrap().is_none());
    }

    #[test]
    fn helper_available_requires_helper_policy_and_pkexec() {
        use crate::backend::test_support::locator_for;
        use crate::platform::{EnvSnapshot, LinuxToolLocator};

        let dir = TempDir::new("helper-available");
        let helper = dir.write_file("portalis-helper", b"#!/bin/sh\nexit 0\n", 0o755);
        let policy = dir.write_file("policy", b"<policy/>", 0o644);
        let env = EnvSnapshot::new();
        let tools = locator_for(dir.path());

        // No pkexec yet.
        assert!(!helper_available_at(&env, &tools, &helper, &policy));

        let pkexec = dir.write_script("pkexec", "exit 0");
        // The locator caches misses; rebuild it after adding pkexec.
        let tools = locator_for(dir.path());
        assert!(helper_available_at(&env, &tools, &helper, &policy));
        assert!(find_pkexec(&env, &tools).is_some());

        // Missing policy, missing helper, or non-regular helper.
        assert!(!helper_available_at(
            &env,
            &tools,
            &helper,
            &dir.join("missing.policy")
        ));
        assert!(!helper_available_at(
            &env,
            &tools,
            &dir.join("missing-helper"),
            &policy
        ));
        let helper_dir = dir.mkdir("helper-dir");
        assert!(!helper_available_at(&env, &tools, &helper_dir, &policy));

        // Explicit privilege overrides win over installed files.
        for forced in ["sudo", "doas", "none", " SUDO "] {
            let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", forced);
            assert!(!helper_available_at(&env, &tools, &helper, &policy));
            assert!(!helper_available_for(&env, &tools));
        }
        let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper");
        assert!(helper_available_for(&env, &tools));
        assert!(helper_available_at(
            &env,
            &tools,
            &dir.join("missing-helper"),
            &dir.join("missing.policy")
        ));

        // PATH fallback when the tool locator cannot resolve pkexec.
        let empty = TempDir::new("helper-available-empty");
        let fallback_tools = LinuxToolLocator::new(EnvSnapshot::new(), Vec::new())
            .with_common_dirs(Vec::<PathBuf>::new());
        let path_env = EnvSnapshot::new().with("PATH", dir.path().to_string_lossy().into_owned());
        assert!(helper_available_at(
            &path_env,
            &fallback_tools,
            &helper,
            &policy
        ));
        assert_eq!(find_pkexec(&path_env, &fallback_tools), Some(pkexec));
        assert!(!helper_available_at(
            &EnvSnapshot::new(),
            &fallback_tools,
            &helper,
            &policy
        ));
        assert!(!helper_available_at(
            &EnvSnapshot::new().with("PATH", empty.path().to_string_lossy().into_owned()),
            &fallback_tools,
            &helper,
            &policy
        ));
    }

    struct SharedStdin(Arc<std::sync::Mutex<Vec<u8>>>);

    impl Write for SharedStdin {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FakeManagedChild {
        stdin: Option<Box<dyn Write + Send>>,
        written: Arc<std::sync::Mutex<Vec<u8>>>,
        stop_wait: Option<Instant>,
    }

    impl ManagedChild for FakeManagedChild {
        fn pid(&self) -> u32 {
            4242
        }
        fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
            self.stdin.take()
        }
        fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
            None
        }
        fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
            None
        }
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            let _ = &self.stop_wait;
            let bytes = self.written.lock().unwrap();
            if bytes.ends_with(b"stop\n") {
                use std::os::unix::process::ExitStatusExt;
                Ok(Some(ExitStatus::from_raw(0)))
            } else {
                Ok(None)
            }
        }
        fn wait(&mut self) -> io::Result<ExitStatus> {
            loop {
                if let Some(status) = self.try_wait()? {
                    return Ok(status);
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        fn terminate(&mut self) -> io::Result<Option<ExitStatus>> {
            Ok(None)
        }
        fn is_grouped(&self) -> bool {
            true
        }
    }

    #[test]
    fn helper_child_keeps_stdin_for_initial_request_and_stop() {
        let written = Arc::new(std::sync::Mutex::new(Vec::new()));
        let child = FakeManagedChild {
            stdin: Some(Box::new(SharedStdin(Arc::clone(&written)))),
            written: Arc::clone(&written),
            stop_wait: None,
        };
        let mut child = HelperChild::new(Box::new(child));
        child.write_initial(b"{\"request\":true}\n").unwrap();
        assert!(child.request_stop());
        let status = child.terminate().unwrap().expect("stop exited");
        assert!(status.success());
        assert_eq!(
            written.lock().unwrap().as_slice(),
            b"{\"request\":true}\nstop\n"
        );
    }
}
