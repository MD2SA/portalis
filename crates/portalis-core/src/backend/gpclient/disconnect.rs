use super::*;

const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(30);

impl GpclientBackend {
    pub fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        self.gpclient_disconnect_with(&self.lock_candidates())
    }

    pub fn gpclient_disconnect_detached(&self) -> Result<(), BackendError> {
        if self.helper_path.is_some() {
            return Err(BackendError::unsupported(
                "the helper stops its owned tunnel through the control channel",
            ));
        }
        let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient disconnect")?;
        let args = vec!["disconnect".to_string()];
        let spec = self
            .platform
            .privileges
            .prepare_command(&binary, &args)
            .map_err(super::launch::map_privilege_error)?;
        self.platform
            .commands
            .spawn_detached(&spec)
            .map_err(|error| {
                BackendError::failed(format!("failed to start gpclient disconnect: {error}"))
            })
    }

    pub fn gpclient_disconnect_with(&self, candidates: &[PathBuf]) -> Result<(), BackendError> {
        let mut verified = false;
        let mut permission_denied = false;
        let mut read_error: Option<String> = None;
        for path in candidates {
            match fs::read_to_string(path) {
                Ok(text) => {
                    if let Some(pid) = lock_pid(&text) {
                        if matches!(self.inspect_process(pid), ProcessProbe::Gpclient(_)) {
                            verified = true;
                            break;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    // Root-only lock: sudo gpclient disconnect can read it itself.
                    permission_denied = true;
                }
                Err(error) => {
                    if read_error.is_none() {
                        read_error = Some(format!("reading {}: {error}", path.display()));
                    }
                }
            }
        }

        if !verified && !permission_denied {
            if let Some(error) = read_error {
                return Err(BackendError::failed(error));
            }
            let lock_display = candidates
                .first()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "/run/gpclient.lock".to_string());
            return match self.gpclient_running_for(candidates) {
                RunningProbe::NotRunning => Ok(()),
                RunningProbe::Running(identity) => Err(BackendError::failed(format!(
                    "gpclient process {} is running without a valid lock file at {}. It may still be connecting",
                    identity.pid, lock_display
                ))),
                RunningProbe::Unknown(error) => Err(BackendError::failed(format!(
                    "cannot verify gpclient state before disconnect: {error}"
                ))),
            };
        }

        if let Some(helper) = self.helper_path.clone() {
            return self.gpclient_disconnect_helper(&helper);
        }

        let binary = self.resolve_tool(ToolId::Gpclient, "sudo gpclient")?;
        let args = vec!["disconnect".to_string()];
        match self
            .platform
            .privileges
            .run_privileged(DISCONNECT_TIMEOUT, &binary, &args)
        {
            Ok(_) => Ok(()),
            Err(PrivilegeError::CredentialsRequired { message }) => {
                Err(BackendError::credentials_required(message))
            }
            Err(PrivilegeError::Timeout { .. }) => Err(BackendError::timeout(format!(
                "gpclient disconnect timed out after {}s",
                DISCONNECT_TIMEOUT.as_secs()
            ))),
            Err(PrivilegeError::Unsupported { message }) => Err(BackendError::unsupported(message)),
            Err(PrivilegeError::Failed { message, .. }) => {
                let message = if let Some(rest) = message.strip_prefix("sudo failed (") {
                    format!("sudo gpclient disconnect failed ({rest}")
                } else {
                    message
                };
                Err(BackendError::failed(message))
            }
            Err(PrivilegeError::Unavailable { message })
            | Err(PrivilegeError::InvalidCommand { message })
            | Err(PrivilegeError::Io { message }) => Err(BackendError::failed(message)),
        }
    }

    fn gpclient_disconnect_helper(&self, helper: &Path) -> Result<(), BackendError> {
        let pkexec = self.resolve_pkexec()?;
        let spec = CommandSpec::new(&pkexec)
            .arg(helper)
            .arg("disconnect")
            .timeout(DISCONNECT_TIMEOUT)
            .stdio(StdioConfig::Null)
            .env("LC_ALL", "C");
        let output = self
            .platform
            .commands
            .run(&spec)
            .map_err(|error| match error {
                CommandError::Timeout { .. } => BackendError::timeout(format!(
                    "gpclient disconnect timed out after {}s",
                    DISCONNECT_TIMEOUT.as_secs()
                )),
                other => {
                    BackendError::failed(format!("portalis-helper disconnect failed: {other}"))
                }
            })?;
        if output.status.success() {
            return Ok(());
        }
        match output.status.code() {
            Some(126) => {
                return Err(BackendError::classified(
                    Failure::authorization_not_granted("Polkit authorization was dismissed"),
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
        let stderr = clean_output(&output.stderr_lossy());
        let message = stderr.trim();
        Err(BackendError::failed(if message.is_empty() {
            format!("portalis-helper disconnect failed ({})", output.status)
        } else {
            message.to_string()
        }))
    }
}
