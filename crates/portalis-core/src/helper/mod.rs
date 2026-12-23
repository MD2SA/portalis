mod request;
#[cfg(test)]
use crate::config::ConnectTarget;
#[cfg(test)]
use crate::options::{root_protected, VPNC_SCRIPT_ALLOWLIST};
pub use request::{
    apply_canonical_paths, build_argv, decode_hex, default_vpnc_script, encode_hex,
    ensure_vpnc_script, file_error, owner_allowed, validate_payload, validate_request,
    validate_request_with_payload, validate_root_ancestors, CanonicalPaths, ConnectRequest,
    NO_TRUSTED_VPNC_SCRIPT,
};
#[cfg(test)]
use request::{select_default_vpnc_script, validate_vpnc_script};

use crate::platform::linux::tools::is_executable_file;
use crate::platform::{
    ChildStopper, EnvSnapshot, LinuxToolLocator, ManagedChild, ToolId, ToolLocator,
};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const HELPER_PATH: &str = "/usr/libexec/portalis/portalis-helper";
pub(crate) const POLICY_PATH: &str = "/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy";

// Must fit a 64 KiB pipe with the newline, so writing the credential cannot block.
pub(crate) const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
const HELPER_STOP_GRACE: Duration = Duration::from_secs(6);

fn privilege_override(env: &EnvSnapshot) -> Option<String> {
    env.get_lossy("PORTALIS_PRIVILEGE")
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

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

pub fn helper_available() -> bool {
    let env = EnvSnapshot::from_process();
    let path_dirs = env.path_dirs();
    let tools = LinuxToolLocator::new(env.clone(), path_dirs);
    helper_available_for(&env, &tools)
}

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

struct HelperControl {
    stdin: Mutex<Option<Box<dyn Write + Send>>>,
}

impl HelperControl {
    fn new(stdin: Option<Box<dyn Write + Send>>) -> Self {
        Self {
            stdin: Mutex::new(stdin),
        }
    }

    fn write_all(&self, data: &[u8]) -> io::Result<()> {
        let mut guard = self
            .stdin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stdin = guard.as_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "portalis-helper stdin is not piped",
            )
        })?;
        stdin.write_all(data)?;
        stdin.flush()
    }

    fn take_stdin(&self) -> Option<Box<dyn Write + Send>> {
        self.stdin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    fn close(&self) {
        let _ = self.take_stdin();
    }

    fn request_stop(&self) -> bool {
        let mut guard = self
            .stdin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let sent = guard.as_mut().is_some_and(|stdin| {
            stdin
                .write_all(b"stop\n")
                .and_then(|()| stdin.flush())
                .is_ok()
        });
        // EOF makes the helper escalate from SIGTERM to SIGKILL after its grace period.
        *guard = None;
        sent
    }
}

impl ChildStopper for HelperControl {
    fn request_stop(&self) -> bool {
        HelperControl::request_stop(self)
    }
}

// Stdin is the control channel: `request_stop` sends "stop" and closes it so the helper escalates.
pub(crate) struct HelperChild {
    control: Arc<HelperControl>,
    inner: Box<dyn ManagedChild>,
    stop_deadline: Option<Instant>,
}

impl HelperChild {
    pub(crate) fn new(mut inner: Box<dyn ManagedChild>) -> Self {
        let stdin = inner.take_stdin();
        Self {
            control: Arc::new(HelperControl::new(stdin)),
            inner,
            stop_deadline: None,
        }
    }

    pub(crate) fn write_initial(&mut self, data: &[u8]) -> io::Result<()> {
        self.control.write_all(data)
    }
}

impl Drop for HelperChild {
    fn drop(&mut self) {
        self.control.close();
    }
}

impl ManagedChild for HelperChild {
    fn pid(&self) -> u32 {
        self.inner.pid()
    }

    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.control.take_stdin()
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
        // Closing stdin (EOF) makes the helper escalate to SIGKILL.
        self.control.close();
        self.inner.terminate()
    }

    fn is_grouped(&self) -> bool {
        self.inner.is_grouped()
    }

    fn stop_control(&self) -> Option<Arc<dyn ChildStopper>> {
        Some(Arc::clone(&self.control) as Arc<dyn ChildStopper>)
    }

    fn request_stop(&mut self) -> bool {
        let sent = HelperControl::request_stop(&self.control);
        if sent {
            self.stop_deadline
                .get_or_insert_with(|| Instant::now() + HELPER_STOP_GRACE);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests;
