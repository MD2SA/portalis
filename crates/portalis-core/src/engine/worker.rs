use super::*;

pub(super) fn send_gpclient_auth_result(
    tx: &Sender<WorkerMessage>,
    epoch: u64,
    result: Result<AuthResult, backend::BackendError>,
) {
    if let Err(mpsc::SendError(WorkerMessage::GpclientAuth(_, Ok(mut auth)))) =
        tx.send(WorkerMessage::GpclientAuth(epoch, result))
    {
        zero_string(&mut auth.cookie);
    }
}

pub(super) enum WorkerMessage {
    GpclientAuth(u64, Result<AuthResult, backend::BackendError>),
    SudoAuth(u64, Result<(), String>),
    GpclientDisconnected(u64, Result<(), backend::BackendError>),
    OfficialConnect(u64, Result<Vec<String>, backend::BackendError>),
    OfficialDisconnect(u64, Result<Vec<String>, backend::BackendError>),
}

impl Engine {
    pub(super) fn handle_worker(&mut self, message: WorkerMessage) {
        match message {
            WorkerMessage::GpclientAuth(epoch, result) => {
                if !self.connection.is_authenticating(epoch) {
                    if let Ok(mut auth) = result {
                        zero_string(&mut auth.cookie);
                    }
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    let succeeded = match result {
                        Ok(mut auth) => {
                            zero_string(&mut auth.cookie);
                            true
                        }
                        Err(_) => false,
                    };
                    self.connection.auth_cancelled();
                    self.pending_connect_target = None;
                    self.password_pending = None;
                    self.sync_state();
                    self.report_auth_cancelled(reason, succeeded);
                    return;
                }
                match result {
                    Ok(auth) => {
                        for line in auth.logs {
                            self.push_log(line);
                        }
                        self.push_log("SSO complete");
                        if auth.sudo_ready {
                            self.start_gpclient(auth.cookie);
                        } else {
                            self.begin_sudo_connect(auth.cookie);
                        }
                    }
                    Err(backend::BackendError::Cancelled) => {
                        let reason = self.complete_cancellation();
                        self.pending_connect_target = None;
                        self.sync_state();
                        self.report_auth_cancelled(reason, false);
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.pending_connect_target = None;
                        self.sync_state();
                        self.push_log(format!("gpauth failed: {error}"));
                        self.set_failure(error.failure());
                    }
                }
            }
            WorkerMessage::SudoAuth(epoch, result) => {
                // A late reply from a cancelled attempt must not unlock a newer submission.
                if self.sudo_inflight == Some(epoch) {
                    self.sudo_inflight = None;
                }
                if !self.connection.is_current_sudo_auth(epoch) {
                    return;
                }
                match result {
                    Ok(()) => self.sudo_authenticated(),
                    Err(error) => {
                        self.push_log(format!("sudo authentication failed: {error}"));
                        self.snapshot.error = Some(Failure::local(error.clone()));
                        self.events.push_back(EngineEvent::SudoAuthFailed(error));
                    }
                }
            }
            WorkerMessage::GpclientDisconnected(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.connection.disconnected();
                        self.sync_state();
                        self.push_log("gpclient: disconnected");
                    }
                    Err(error) if backend::sudo_needs_password(error.message()) => {
                        self.connection
                            .begin_waiting_sudo(SudoAction::Disconnect, None);
                        self.sudo_inflight = None;
                        self.push_log("sudo credentials expired. Enter the password again");
                        self.events.push_back(EngineEvent::SudoRequired {
                            purpose: SudoPurpose::Disconnect,
                        });
                        self.sync_state();
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("gpclient disconnect failed: {error}"));
                        self.set_failure(error.failure().for_disconnect());
                    }
                }
            }
            WorkerMessage::OfficialConnect(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    self.connection.auth_cancelled();
                    self.sync_state();
                    self.report_auth_cancelled(reason, result.is_ok());
                    return;
                }
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.connected();
                        self.sync_state();
                    }
                    Err(backend::BackendError::Cancelled) => {
                        let reason = self.complete_cancellation();
                        self.sync_state();
                        self.report_auth_cancelled(reason, false);
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("connect failed: {error}"));
                        self.set_failure(error.failure());
                    }
                }
            }
            WorkerMessage::OfficialDisconnect(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.disconnected();
                        self.sync_state();
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.sync_state();
                        self.push_log(format!("disconnect failed: {error}"));
                        self.set_failure(error.failure().for_disconnect());
                    }
                }
            }
        }
    }

    pub(super) fn apply_client_snapshot(&mut self, snapshot: Snapshot) {
        let previous_state = self.connection.state();
        let previous_error = self.snapshot.error.clone();
        let previous_poll_error = self.connection.poll_error().cloned();

        self.backend = snapshot.backend;
        let poll_state = VpnState::from_snapshot(&snapshot.status);
        let gpclient_running = snapshot.backend == Backend::Gpclient && self.connection.has_child();
        let reconcile = self.connection.reconcile_snapshot(
            poll_state,
            gpclient_running,
            snapshot.tunnel_process,
        );

        let mut mapped =
            EngineSnapshot::from_client_snapshot(&self.config, self.preference, &snapshot);
        // A successful poll clears only the error it published itself, never a local failure.
        let poll_error_shown = previous_poll_error.is_some()
            && previous_error.as_ref() == previous_poll_error.as_ref();
        match snapshot.error {
            Some(error) => {
                if previous_error.is_none() || poll_error_shown {
                    mapped.error = Some(error.clone());
                } else {
                    mapped.error = previous_error.clone();
                }
                self.connection.set_poll_error(Some(error));
            }
            None => {
                if poll_error_shown {
                    mapped.error = None;
                } else {
                    mapped.error = previous_error.clone();
                }
                self.connection.set_poll_error(None);
            }
        }
        if let ReconcileOutcome::PersistentStoppedTunnel(identity) = reconcile {
            let message = format!(
                "gpclient process {} is still running after stop. Retry or stop it manually",
                identity.pid
            );
            let failure = Failure::local(message.clone());
            self.push_log(message);
            mapped.error = Some(failure.clone());
            self.events.push_back(EngineEvent::Error(failure));
        }
        mapped.state = self.connection.state();
        mapped.has_child = self.connection.has_child();
        mapped.auth_cancelling = self.connection.is_auth_cancelling();
        self.snapshot = mapped;
        self.transition_state(previous_state, self.snapshot.state);
        self.sync_lifecycle_fields();

        if let Some(error) = &self.snapshot.error {
            if previous_error.as_ref() != Some(error) {
                self.events.push_back(EngineEvent::Error(error.clone()));
            }
        }
    }

    pub(super) fn reap_child(&mut self) {
        let Some(status) = self.connection.reap_child() else {
            return;
        };
        self.push_log(format!("gpclient exited: {status}"));
        if !status.success() {
            let backend = self.backends.gpclient();
            let log_path = backend.gpclient_log_path();
            let log = log_hint(log_path.as_deref());
            let message = format!("gpclient exited with {status}{log}");
            let output = backend
                .gpclient_log_tail(20)
                .map(|lines| lines.join("\n"))
                .unwrap_or_default();
            let failure = Failure::from_output_with_detail(&output, message);
            self.set_failure(failure);
        }
        self.sync_state();
    }
}
