use super::{App, Backend, Msg, NoticeKind, SudoAction, VpnState};
use crate::client;
use crate::connection::AuthCancelReason;
use std::time::Instant;

impl App {
    pub(super) fn handle_msg(&mut self, message: Msg) {
        match message {
            Msg::Snapshot(epoch, connection_epoch, snapshot) => {
                if epoch != self.poll_epoch {
                    return;
                }
                if connection_epoch != self.connection.epoch() {
                    self.poll_inflight = false;
                    return;
                }
                let previous = self.state();
                let previous_backend = self.backend;
                self.backend = snapshot.backend;
                if self.backend != previous_backend {
                    self.gpclient_log = None;
                }
                self.installed = snapshot.installed;
                self.details = snapshot.details;
                self.gpa_active = snapshot.gpa_active;
                self.last_snapshot = Some(Instant::now());
                self.connection.reconcile(
                    VpnState::from_snapshot(&snapshot.status),
                    snapshot.backend == Backend::Gpclient && self.connection.has_child(),
                );
                // Reconcile polling errors separately from local operation
                // errors. A successful poll clears only the error it published
                // itself; a connect/disconnect failure stays until the user
                // retries or a deliberate action clears it.
                let poll_error_shown = self.connection.poll_error().is_some()
                    && self.error.as_deref() == self.connection.poll_error();
                match snapshot.error {
                    Some(error) => {
                        if self.error.is_none() || poll_error_shown {
                            self.error = Some(error.clone());
                        }
                        self.connection.set_poll_error(Some(error));
                    }
                    None => {
                        if poll_error_shown {
                            self.error = None;
                        }
                        self.connection.set_poll_error(None);
                    }
                }
                self.poll_inflight = false;

                if previous != self.state() {
                    self.push_log(format!("state: {}", self.state().label()));
                }
            }
            Msg::GpclientAuth(epoch, result) => {
                if !self.connection.is_authenticating(epoch) {
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    self.connection.auth_cancelled();
                    let succeeded = result.is_ok();
                    self.clear_pending_connect_target();
                    self.report_auth_cancelled(reason, succeeded);
                    return;
                }
                match result {
                    Ok(auth) => {
                        for line in auth.logs.iter() {
                            self.push_log(line.clone());
                        }
                        self.push_log("SSO complete".to_string());
                        self.finish_gpclient_connect(auth);
                    }
                    Err(error) if error == client::AUTH_CANCELLED => {
                        let reason = self.complete_cancellation();
                        self.clear_pending_connect_target();
                        self.report_auth_cancelled(reason, false);
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.clear_pending_connect_target();
                        self.push_log(format!("gpauth failed: {error}"));
                        self.error = Some(error);
                    }
                }
            }
            Msg::SudoAuth(epoch, result) => {
                if !self.connection.is_current_sudo_auth(epoch) {
                    if let Some(prompt) = self.sudo_prompt_mut() {
                        prompt.inflight = false;
                    }
                    return;
                }
                match result {
                    Ok(()) => self.sudo_authenticated(),
                    Err(error) => {
                        if let Some(prompt) = self.sudo_prompt_mut() {
                            prompt.inflight = false;
                            prompt.error = Some(error.clone());
                        }
                        self.push_log(format!("sudo authentication failed: {error}"));
                    }
                }
            }
            Msg::GpclientDisconnected(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                let pending = self.pending_quit.is_some();
                let signal = self
                    .pending_quit
                    .as_ref()
                    .is_some_and(|pending| pending.signal);
                match result {
                    Ok(()) => {
                        self.connection.disconnected();
                        self.push_log("gpclient: disconnected".to_string());
                        self.set_notice("Disconnected");
                        if pending {
                            self.finish_pending_quit();
                        }
                    }
                    Err(error) if client::sudo_needs_password(&error) => {
                        if pending && signal {
                            self.push_log(
                                "sudo credentials expired; terminating gpclient before exit"
                                    .to_string(),
                            );
                            self.error = Some(error);
                            self.connection.terminate_child();
                            self.finish_pending_quit();
                            return;
                        }
                        let action = if pending {
                            SudoAction::Quit
                        } else {
                            SudoAction::Disconnect
                        };
                        self.connection.begin_waiting_sudo(action, None);
                        self.push_log(
                            "sudo credentials expired; enter the password again".to_string(),
                        );
                        self.open_sudo_prompt();
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.push_log(format!("gpclient disconnect failed: {error}"));
                        self.error = Some(error);
                        if pending {
                            self.fail_pending_quit();
                        }
                    }
                }
                if !self.should_quit {
                    self.spawn_refresh();
                }
            }
            Msg::ConnectDone(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                if let Some(reason) = self.connection.auth_cancel_reason() {
                    self.connection.auth_cancelled();
                    let succeeded = result.is_ok();
                    self.report_auth_cancelled(reason, succeeded);
                    return;
                }
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.connected();
                        self.set_notice("Connected");
                    }
                    Err(error) if error == client::AUTH_CANCELLED => {
                        let reason = self.complete_cancellation();
                        self.report_auth_cancelled(reason, false);
                        return;
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.push_log(format!("connect failed: {error}"));
                        self.error = Some(error);
                    }
                }
                self.spawn_refresh();
            }
            Msg::DisconnectDone(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                let pending = self.pending_quit.is_some();
                match result {
                    Ok(lines) => {
                        for line in lines {
                            self.push_log(line);
                        }
                        self.connection.disconnected();
                        self.set_notice("Disconnected");
                        if pending {
                            self.finish_pending_quit();
                        }
                    }
                    Err(error) => {
                        self.connection.failed();
                        self.push_log(format!("disconnect failed: {error}"));
                        self.error = Some(error);
                        if pending {
                            self.fail_pending_quit();
                        }
                    }
                }
                if !self.should_quit {
                    self.spawn_refresh();
                }
            }
            Msg::GpaStarted(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(()) => {
                        self.push_log("gpa.service started".to_string());
                        self.set_notice("gpa.service started");
                    }
                    Err(error) => self.push_log(format!("could not start gpa: {error}")),
                }
                self.spawn_refresh();
            }
            Msg::LogCollected(epoch, result) => {
                if !self.connection.is_current_operation(epoch) {
                    self.log_collect_inflight = false;
                    return;
                }
                self.log_collect_inflight = false;
                match result {
                    Ok(message) => {
                        self.push_log(message);
                        self.set_notice("Logs loaded");
                    }
                    Err(error) => self.push_log(format!("collect-log failed: {error}")),
                }
            }
            Msg::DiagnosticsDone(result) => {
                self.diagnostics_inflight = false;
                match result {
                    Ok(path) => {
                        self.push_log(format!("diagnostics written to {}", path.display()));
                        self.set_notice(format!("Diagnostics: {}", path.display()));
                    }
                    Err(error) => {
                        self.push_log(format!("diagnostics failed: {error}"));
                        self.error = Some(error);
                        self.set_notice_kind("Diagnostics failed", NoticeKind::Error);
                    }
                }
            }
            Msg::SslOnlyLoaded(epoch, result) => {
                self.ssl_only_inflight = false;
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(value) => self.ssl_only = Some(value),
                    Err(error) => self.push_log(format!("SSL-only status unavailable: {error}")),
                }
            }
            Msg::SslOnlySet(epoch, result) => {
                self.ssl_only_inflight = false;
                if !self.connection.is_current_operation(epoch) {
                    return;
                }
                match result {
                    Ok(value) => {
                        self.ssl_only = Some(value);
                        let label = if value { "on" } else { "off" };
                        self.push_log(format!("SSL-only: {label}"));
                        self.set_notice(format!("SSL-only {label}"));
                    }
                    Err(error) => {
                        self.push_log(format!("SSL-only change failed: {error}"));
                        self.set_notice_kind("SSL-only change failed", NoticeKind::Error);
                    }
                }
            }
        }
    }

    fn complete_cancellation(&mut self) -> AuthCancelReason {
        if self.connection.auth_cancel_reason().is_none() {
            let _ = self.connection.cancel_auth();
        }
        self.connection
            .auth_cancelled()
            .unwrap_or(AuthCancelReason::User)
    }

    fn report_auth_cancelled(&mut self, reason: AuthCancelReason, succeeded: bool) {
        match reason {
            AuthCancelReason::Timeout => {
                self.error = Some("authentication timed out".to_string());
                self.push_log("Authentication timed out".to_string());
                self.set_notice_kind("Authentication timed out", NoticeKind::Warning);
            }
            AuthCancelReason::User => {
                self.push_log("Authentication cancelled".to_string());
                self.set_notice_kind("Authentication cancelled", NoticeKind::Info);
            }
        }

        if succeeded && self.backend == Backend::Official {
            // The connect command completed just as cancellation was
            // requested. Tear the tunnel down before leaving it behind.
            self.begin_official_disconnect();
        } else if self.pending_quit.is_some() {
            self.finish_pending_quit();
        } else {
            self.spawn_refresh();
        }
    }
}
