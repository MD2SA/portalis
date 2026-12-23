use super::*;

impl Engine {
    pub fn cancel_auth(&mut self) {
        // A user cancel always wins over a pending or future reconnect.
        self.disarm_reconnect();
        if self.connection.sudo_action().is_some() {
            self.connection.cancel_sudo();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.password_pending = None;
            self.push_log("sudo authentication cancelled");
            self.sync_state();
            return;
        }
        if self.password_pending.take().is_some() {
            // No worker owns this phase yet, so finish cancellation immediately.
            let _ = self.connection.cancel_auth();
            let _ = self.connection.auth_cancelled();
            self.pending_connect_target = None;
            self.sudo_inflight = None;
            self.events.push_back(EngineEvent::UserStop);
            self.push_log("Authentication cancelled");
            self.sync_state();
            return;
        }
        if self.connection.auth_cancel_reason().is_some() {
            // Already cancelling: only resync the snapshot flag.
            if self.snapshot.auth_cancelling != self.connection.is_auth_cancelling() {
                self.sync_state();
            }
            return;
        }

        match self.connection.state() {
            VpnState::Connecting if self.connection.has_child() => {
                if let Some(report) = self.connection.cancel_connecting() {
                    self.events.push_back(EngineEvent::UserStop);
                    self.pending_connect_target = None;
                    self.sudo_inflight = None;
                    self.password_pending = None;
                    self.push_log("Connection cancelled");
                    self.sync_state();
                    if !report.survivors.is_empty() {
                        let pids = report
                            .survivors
                            .iter()
                            .map(|identity| identity.pid.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let message = format!(
                            "gpclient process {pids} survived cancellation. Retry or stop it manually"
                        );
                        self.push_log(message.clone());
                        self.set_error(message);
                    }
                }
                return;
            }
            VpnState::Connecting => {
                self.events.push_back(EngineEvent::UserStop);
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.password_pending = None;
                match self.backend {
                    Backend::Gpclient => {
                        // Remember the tunnel process so stale polls cannot bounce back to Connecting.
                        self.connection.suppress_stale_polls();
                        self.push_log("Cancelling connection...");
                        self.start_gpclient_disconnect();
                    }
                    Backend::Official => {
                        self.push_log("Cancelling connection...");
                        self.start_official_disconnect();
                    }
                    Backend::None => {
                        self.connection.disconnected();
                        self.push_log("Connection cancelled");
                        self.sync_state();
                    }
                }
                return;
            }
            VpnState::Disconnecting => return,
            _ => {}
        }

        let previous = self.connection.state();
        let requested = self.connection.cancel_auth();
        if requested.is_none() && self.connection.auth_cancel_reason().is_none() {
            if self.connection.state() != previous {
                self.events.push_back(EngineEvent::UserStop);
                self.pending_connect_target = None;
                self.password_pending = None;
                self.push_log("Authentication cancelled");
                self.sync_state();
            }
            return;
        }
        self.events.push_back(EngineEvent::UserStop);
        self.push_log("Cancelling authentication...");
        self.sync_state();
    }

    pub(super) fn check_auth_timeout(&mut self) {
        if self.connection.auth_cancel_reason().is_some() {
            if self
                .connection
                .auth_cancel_elapsed()
                .is_some_and(|elapsed| elapsed >= AUTH_CANCEL_TIMEOUT)
            {
                let reason = self.complete_cancellation();
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.password_pending = None;
                self.push_log("Cancellation timed out, connection reset");
                self.sync_state();
                self.report_auth_cancelled(reason, false);
            }
            return;
        }
        let Some(started) = self.connection.auth_started() else {
            return;
        };
        if started.elapsed() <= AUTH_TIMEOUT {
            return;
        }

        let previous = self.connection.state();
        let requested = self.connection.request_auth_cancel(true);
        if requested.is_some() || self.connection.auth_cancel_reason().is_some() {
            self.password_pending = None;
            self.push_log("Authentication timed out, cancelling...");
            self.sync_state();
        } else if self.connection.state() != previous {
            self.pending_connect_target = None;
            self.password_pending = None;
            self.set_failure(Failure::sign_in_timed_out("authentication timed out"));
            self.sync_state();
        }
    }

    pub(super) fn complete_cancellation(&mut self) -> AuthCancelReason {
        self.password_pending = None;
        if self.connection.auth_cancel_reason().is_none() {
            let _ = self.connection.cancel_auth();
        }
        self.connection
            .auth_cancelled()
            .unwrap_or(AuthCancelReason::User)
    }

    pub(super) fn report_auth_cancelled(&mut self, reason: AuthCancelReason, succeeded: bool) {
        match reason {
            AuthCancelReason::Timeout => {
                self.push_log("Authentication timed out");
                self.set_failure(Failure::sign_in_timed_out("authentication timed out"));
            }
            AuthCancelReason::User => self.push_log("Authentication cancelled"),
        }

        if succeeded && self.backend == Backend::Official {
            // Connect completed as cancellation arrived. Tear the tunnel down.
            self.start_official_disconnect();
        }
    }
}
