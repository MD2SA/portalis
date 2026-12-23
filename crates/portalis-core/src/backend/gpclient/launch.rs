use super::*;
use std::os::unix::fs::OpenOptionsExt;
use zeroize::{Zeroize, Zeroizing};

const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

const GPCLIENT_START_GRACE: Duration = Duration::from_millis(500);

pub(super) fn open_gpclient_log(path: &Path) -> std::io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

impl GpclientBackend {
    pub fn gpclient_auth(
        &self,
        target: &ConnectTarget,
        control: Arc<AuthControl>,
    ) -> Result<AuthResult, BackendError> {
        let binary = self.resolve_tool(ToolId::Gpauth, "gpauth")?;
        let spec = SpawnSpec::new(binary)
            .args(gpauth_args(target))
            .terminate_on_parent_death(true)
            .stdin(SpawnStdio::Null)
            .stdout(SpawnStdio::Piped)
            .stderr(SpawnStdio::Piped)
            .env("LC_ALL", "C");
        let child = self
            .platform
            .commands
            .spawn(&spec)
            .map_err(|error| BackendError::failed(format!("failed to run gpauth: {error}")))?;
        let _ = control.register_child(child.pid());
        let outcome = run_controlled_child(child, &control, AUTH_TIMEOUT);
        control.complete();

        let mut output = match outcome {
            Ok(output) => output,
            Err(ControlledError::Cancelled) => return Err(BackendError::Cancelled),
            Err(ControlledError::TimedOut) => {
                return Err(BackendError::sign_in_timed_out(format!(
                    "gpauth timed out after {}s",
                    AUTH_TIMEOUT.as_secs()
                )))
            }
            Err(ControlledError::Wait(error)) => {
                return Err(BackendError::failed(format!("waiting for gpauth: {error}")))
            }
        };
        if control.is_cancelled() {
            output.stdout.zeroize();
            return Err(BackendError::Cancelled);
        }

        let stdout = Zeroizing::new(String::from_utf8_lossy(&output.stdout).to_string());
        output.stdout.zeroize();
        let stderr = clean_output(&String::from_utf8_lossy(&output.stderr));
        let mut logs = lines(&stderr);

        if !output.status.success() {
            let message = stderr.trim();
            return Err(BackendError::failed(if message.is_empty() {
                format!("gpauth failed (exit {})", output.status)
            } else {
                message.to_string()
            }));
        }

        let mut cookie = stdout.trim().to_string();
        if cookie.is_empty() {
            return Err(BackendError::failed("gpauth returned an empty cookie"));
        }
        if let Some(error) = gpauth_failure(&cookie) {
            cookie.zeroize();
            return Err(BackendError::failed(error));
        }

        if control.is_cancelled() {
            cookie.zeroize();
            return Err(BackendError::Cancelled);
        }
        let sudo_ready = self.sudo_connect_ready_for(&target.options);
        if !sudo_ready && (!top_level_flags(&target.options).is_empty()) {
            let flags = top_level_flags(&target.options).join(" ");
            logs.push(format!(
                "passwordless sudo not available for `gpclient {flags} connect`. \
                 A sudoers rule must allow `gpclient {flags} connect *`"
            ));
        }
        if control.is_cancelled() {
            cookie.zeroize();
            return Err(BackendError::Cancelled);
        }
        Ok(AuthResult {
            cookie,
            logs,
            sudo_ready,
        })
    }

    pub fn sudo_connect_ready(&self) -> bool {
        self.sudo_connect_ready_for(&ConnectionOptions::default())
    }

    pub fn sudo_connect_ready_for(&self, options: &ConnectionOptions) -> bool {
        if self.helper_path.is_some() {
            // pkexec prompts itself; no password is cached.
            return true;
        }
        let Ok(binary) = self.resolve_gpclient() else {
            return false;
        };
        let args = sudo_probe_args(options);
        self.platform.privileges.probe_ready(&binary, &args)
    }

    pub(super) fn resolve_pkexec(&self) -> Result<PathBuf, BackendError> {
        find_pkexec(&self.platform.env, &*self.platform.tools)
            .ok_or_else(|| BackendError::unavailable("cannot find pkexec for portalis-helper"))
    }

    pub fn sudo_authenticate(&self, password: &[u8]) -> Result<(), BackendError> {
        self.platform
            .privileges
            .authenticate(password)
            .map_err(map_privilege_error)
    }

    pub fn gpclient_start(
        &self,
        cookie: &str,
        target: &ConnectTarget,
    ) -> Result<GpclientStart, BackendError> {
        let log_path = self
            .gpclient_log_path()
            .ok_or_else(|| BackendError::unavailable("cannot determine cache directory"))?;
        if let Some(parent) = log_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                BackendError::failed(format!("creating {}: {error}", parent.display()))
            })?;
        }
        let log = open_gpclient_log(&log_path).map_err(|error| {
            BackendError::failed(format!("creating {}: {error}", log_path.display()))
        })?;
        let log_err = log
            .try_clone()
            .map_err(|error| BackendError::failed(format!("cloning log handle: {error}")))?;

        let options = SpawnOptions::new()
            .process_group(true)
            .stdin(SpawnStdio::Piped)
            .stdout(SpawnStdio::File(log))
            .stderr(SpawnStdio::File(log_err))
            .env("LC_ALL", "C");
        let helper_mode = self.helper_path.is_some();
        let (managed, write_error): (Box<dyn ManagedChild>, Option<std::io::Error>) = if let Some(
            helper,
        ) =
            self.helper_path.clone()
        {
            if cookie.bytes().any(|byte| matches!(byte, b'\n' | b'\r' | 0)) {
                return Err(BackendError::failed(
                    "The credential contains a newline or NUL byte, which portalis-helper does not allow.",
                ));
            }
            if cookie.len() > MAX_PAYLOAD_BYTES {
                return Err(BackendError::failed(format!(
                        "credential is too large for portalis-helper ({} bytes, maximum {MAX_PAYLOAD_BYTES})",
                        cookie.len()
                    )));
            }
            let mut request_target = target.clone();
            expand_target_paths(&mut request_target.options);
            let pkexec = self.resolve_pkexec()?;
            let spec = SpawnSpec::from_parts(
                &pkexec,
                [helper.into_os_string(), "connect".into()],
                options,
            );
            let spawned = self.platform.commands.spawn(&spec).map_err(|error| {
                BackendError::failed(format!("failed to run portalis-helper: {error}"))
            })?;
            let mut child = HelperChild::new(spawned);
            let mut request = ConnectRequest {
                target: request_target,
                payload_hex: encode_hex(cookie.as_bytes()),
            };
            let result = serde_json::to_vec(&request);
            let mut hex_bytes = std::mem::take(&mut request.payload_hex).into_bytes();
            hex_bytes.zeroize();
            let mut line = match result {
                Ok(line) => line,
                Err(error) => {
                    return Err(BackendError::failed(format!(
                        "failed to encode portalis-helper request: {error}"
                    )))
                }
            };
            let error = child
                .write_initial(&line)
                .err()
                .or_else(|| child.write_initial(b"\n").err());
            line.zeroize();
            (Box::new(child) as Box<dyn ManagedChild>, error)
        } else {
            let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient")?;
            let args = gpclient_sudo_connect_args(target, current_username())?;
            let mut managed = self
                .platform
                .privileges
                .spawn_privileged(&binary, &args, options)
                .map_err(|error| {
                    BackendError::failed(format!("failed to run sudo gpclient: {error}"))
                })?;

            // Keep EPIPE: an early exit is classified below, and a child running without its cookie is unhealthy.
            let write_error = if target.options.auth_method == AuthMethod::Password {
                // gpclient reads --passwd-on-stdin as a line.
                let mut payload = Vec::with_capacity(cookie.len() + 1);
                payload.extend_from_slice(cookie.as_bytes());
                payload.push(b'\n');
                let error = managed.write_stdin(&payload).err();
                payload.zeroize();
                error
            } else {
                managed.write_stdin(cookie.as_bytes()).err()
            };
            (managed, write_error)
        };

        let mut guard = ChildGuard::new_group(managed);
        if let Some(status) = wait_for_early_exit(&mut guard, GPCLIENT_START_GRACE) {
            let log = log_tail_from(&log_path, 20);
            if helper_mode {
                match status.code() {
                    Some(126) => {
                        return Err(BackendError::classified(
                            Failure::authorization_not_granted(
                                "Polkit authorization was dismissed",
                            ),
                        ))
                    }
                    Some(127) => {
                        return Err(BackendError::classified(
                            Failure::authorization_not_granted(
                                "Polkit did not authorize the Portalis helper",
                            ),
                        ))
                    }
                    _ => {}
                }
            }
            // Re-probe sudo instead of parsing its localized message.
            let needs_sudo = if helper_mode {
                false
            } else {
                !status.success() && !self.sudo_connect_ready_for(&target.options)
            };
            return Ok(GpclientStart::EarlyExit(GpclientEarlyExit {
                status,
                log,
                needs_sudo,
            }));
        }

        if let Some(error) = write_error {
            let _ = guard.terminate();
            let message = if helper_mode {
                format!("failed to pass the cookie to portalis-helper: {error}")
            } else {
                format!("failed to pass the cookie to gpclient: {error}")
            };
            return Err(BackendError::failed(message));
        }

        let child = guard
            .into_child()
            .ok_or_else(|| BackendError::failed("gpclient exited before it was ready"))?;
        Ok(GpclientStart::Running(child))
    }
}

// gpauth 2.6 reports failures as JSON on stdout with exit 0; never pass that to gpclient as a cookie.
pub(super) fn gpauth_failure(stdout: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(stdout).ok()?;
    value
        .get("failure")
        .and_then(|message| message.as_str())
        .map(|message| format!("gpauth failed: {message}"))
}

pub(super) fn wait_for_early_exit(
    child: &mut ChildGuard,
    grace: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn map_privilege_error(error: PrivilegeError) -> BackendError {
    let message = error.message().to_string();
    match error {
        PrivilegeError::CredentialsRequired { .. } => BackendError::credentials_required(message),
        PrivilegeError::Unsupported { .. } => BackendError::unsupported(message),
        PrivilegeError::Unavailable { .. } => BackendError::unavailable(message),
        PrivilegeError::Timeout { .. } => BackendError::timeout(message),
        PrivilegeError::Failed { .. }
        | PrivilegeError::InvalidCommand { .. }
        | PrivilegeError::Io { .. } => BackendError::failed(message),
    }
}
