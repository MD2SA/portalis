use super::*;

impl Engine {
    pub fn connect(&mut self) {
        if self.connection.is_active() || self.connection.has_child() {
            self.push_log("already connected or busy");
            return;
        }
        self.lifecycle.after_teardown = None;
        self.lifecycle.scheduled = None;
        self.lifecycle.attempt = 0;
        self.lifecycle.established = false;
        self.lifecycle.gateway_override = None;
        self.lifecycle.resumed_at = None;
        self.lifecycle.network_lost_at = None;
        self.lifecycle.armed = true;
        self.begin_connect();
        self.sync_lifecycle_fields();
    }

    pub(super) fn begin_connect(&mut self) {
        self.arm_quit_stop(None);
        match self.backend {
            Backend::Gpclient => self.start_gpclient_auth(),
            Backend::Official => self.start_official_connect(),
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    pub fn disconnect(&mut self) {
        self.disarm_reconnect();
        if self.connection.state().is_busy() {
            self.push_log("already connecting or disconnecting");
            return;
        }
        // UserStop must precede the Disconnecting transition.
        match self.backend {
            Backend::Gpclient => {
                self.events.push_back(EngineEvent::UserStop);
                self.start_gpclient_disconnect();
            }
            Backend::Official => {
                self.events.push_back(EngineEvent::UserStop);
                self.start_official_disconnect();
            }
            Backend::None => self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            ),
        }
    }

    pub fn submit_sudo(&mut self, password: impl Into<Vec<u8>>) -> Result<(), String> {
        let mut password = password.into();
        if self.connection.sudo_action().is_none() {
            password.fill(0);
            return Err("no sudo prompt is active".to_string());
        }
        if self.sudo_inflight.is_some() {
            password.fill(0);
            return Err("sudo authentication is already running".to_string());
        }
        if password.is_empty() {
            password.fill(0);
            return Err("password cannot be empty".to_string());
        }

        self.clear_error();
        let epoch = self.connection.begin_sudo_auth();
        self.sudo_inflight = Some(epoch);
        self.push_log("authenticating sudo...");
        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .sudo_authenticate(&password)
                .map_err(|error| error.to_string());
            password.fill(0);
            let _ = tx.send(WorkerMessage::SudoAuth(epoch, result));
        });
        Ok(())
    }

    // Reuses the cookie handoff through AuthResult so the password is zeroed with it.
    pub fn submit_vpn_password(&mut self, password: impl Into<Vec<u8>>) -> Result<(), String> {
        let mut password = password.into();
        if self.password_pending.is_none() {
            password.fill(0);
            return Err("no password prompt is active".to_string());
        }
        if password.is_empty() {
            password.fill(0);
            return Err("password cannot be empty".to_string());
        }
        let Some(target) = self.pending_connect_target.clone() else {
            password.fill(0);
            self.password_pending = None;
            return Err("connection target expired. Reconnect".to_string());
        };
        let password = match String::from_utf8(password) {
            Ok(password) => password,
            Err(error) => {
                let mut bytes = error.into_bytes();
                bytes.fill(0);
                return Err("password must be valid UTF-8".to_string());
            }
        };
        let Some(epoch) = self.password_pending.take() else {
            let mut bytes = password.into_bytes();
            bytes.fill(0);
            return Err("no password prompt is active".to_string());
        };

        self.clear_error();
        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let sudo_ready = backends.gpclient().sudo_connect_ready_for(&target.options);
            let result = AuthResult {
                cookie: password,
                logs: Vec::new(),
                sudo_ready,
            };
            send_gpclient_auth_result(&tx, epoch, Ok(result));
        });
        Ok(())
    }

    fn start_gpclient_auth(&mut self) {
        let target = match self.lifecycle.gateway_override.as_deref() {
            Some(gateway) => self
                .config
                .connect_target(ConnectMode::Gateway, Some(gateway)),
            None => self.config.connect_target(self.config.mode(), None),
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                self.push_log(error.clone());
                self.set_error(error);
                return;
            }
        };

        self.clear_error();
        self.password_pending = None;
        if target.options.auth_method == AuthMethod::Password {
            if target.username.trim().is_empty() {
                self.set_error(
                    "Password sign-in needs a username. Set it in the server's Connection tab.",
                );
                return;
            }
            let (epoch, _control) = self.connection.begin_auth();
            self.pending_connect_target = Some(target);
            self.password_pending = Some(epoch);
            self.push_log("enter the VPN password to continue");
            self.events.push_back(EngineEvent::AuthStarted);
            self.events.push_back(EngineEvent::PasswordRequired);
            self.sync_state();
            return;
        }
        let (epoch, control) = self.connection.begin_auth();
        self.pending_connect_target = Some(target.clone());
        self.push_log(format!(
            "> {}",
            self.backends.gpclient().describe_gpauth(&target)
        ));
        self.push_log("browser will open. Complete SSO/MFA there");
        self.events.push_back(EngineEvent::AuthStarted);
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .gpclient_auth(&target, control)
                .map_err(|error| error.to_string());
            send_gpclient_auth_result(&tx, epoch, result);
        });
    }

    fn start_official_connect(&mut self) {
        if self.config.portal().trim().is_empty() {
            let error = "portal is empty. Set it in Settings".to_string();
            self.push_log(error.clone());
            self.set_error(error);
            return;
        }
        if self.config.username().trim().is_empty() {
            self.push_log("warning: username is empty, the client may ask for one");
        }
        let unsupported = self.config.options().unsupported_by_official();
        if !unsupported.is_empty() {
            self.push_log(format!(
                "warning: not supported by the official backend, ignored: {}",
                unsupported.join(", ")
            ));
        }

        self.clear_error();
        let epoch = self.connection.begin_official_connect();
        let Some(control) = self.connection.auth_control() else {
            self.connection.failed();
            self.set_error("internal error: missing connect handle");
            self.sync_state();
            return;
        };
        let portal = self.config.portal().to_string();
        let username = self.config.username().to_string();
        self.push_log(format!(
            "> globalprotect connect --portal {}",
            portal.trim()
        ));
        self.push_log("waiting for the browser (SSO/MFA)...");
        self.events.push_back(EngineEvent::AuthStarted);
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .official()
                .connect(&portal, &username, control)
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::OfficialConnect(epoch, result));
        });
    }

    pub(super) fn start_gpclient_disconnect(&mut self) {
        self.clear_error();
        let epoch = self.connection.begin_disconnect();
        self.push_log("> sudo -n gpclient disconnect");
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .gpclient()
                .gpclient_disconnect()
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::GpclientDisconnected(epoch, result));
        });
    }

    pub(super) fn start_official_disconnect(&mut self) {
        self.clear_error();
        let epoch = self.connection.begin_disconnect();
        self.push_log("> globalprotect disconnect");
        self.sync_state();

        let tx = self.worker_tx.clone();
        let backends = self.backends.clone();
        thread::spawn(move || {
            let result = backends
                .official()
                .disconnect()
                .map_err(|error| error.to_string());
            let _ = tx.send(WorkerMessage::OfficialDisconnect(epoch, result));
        });
    }

    pub(super) fn begin_sudo_connect(&mut self, cookie: String) {
        self.connection
            .begin_waiting_sudo(SudoAction::Connect, Some(cookie));
        self.sudo_inflight = None;
        self.push_log("sudo needs a password. Enter it to continue");
        self.events.push_back(EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        });
        self.sync_state();
    }

    pub(super) fn start_gpclient(&mut self, mut cookie: String) {
        let Some(target) = self.pending_connect_target.clone() else {
            zero_string(&mut cookie);
            let error = "connection target expired. Reconnect".to_string();
            self.connection.failed();
            self.sync_state();
            self.push_log(error.clone());
            self.set_error(error);
            return;
        };
        self.push_log(format!(
            "> {}",
            self.backends.gpclient().describe_gpclient(&target)
        ));

        let started = self
            .backends
            .gpclient()
            .gpclient_start(&cookie, &target)
            .map_err(|error| error.to_string());
        match started {
            Ok(GpclientStart::Running(child)) => {
                zero_string(&mut cookie);
                let stop_control = child.stop_control();
                self.connection.start_gpclient(ChildGuard::new_group(child));
                self.arm_quit_stop(stop_control);
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.push_log("gpclient started in the background");
                if let Some(path) = self.backends.gpclient().gpclient_log_path() {
                    self.push_log(format!("gpclient log: {}", path.display()));
                }
                self.sync_state();
            }
            Ok(GpclientStart::EarlyExit(exit)) => {
                let log_path = self.backends.gpclient().gpclient_log_path();
                for line in &exit.log {
                    self.push_log(format!("gpclient: {line}"));
                }
                if exit.needs_sudo {
                    // This function still owns the cookie after the failed start. Keep it for the sudo retry.
                    self.push_log("gpclient exited immediately. sudo needs the password again");
                    self.sudo_inflight = None;
                    self.begin_sudo_connect(cookie);
                } else {
                    zero_string(&mut cookie);
                    let log = log_hint(log_path.as_deref());
                    let message = format!("gpclient exited immediately ({}){log}", exit.status);
                    self.connection.failed();
                    self.pending_connect_target = None;
                    self.sudo_inflight = None;
                    self.sync_state();
                    self.push_log(message.clone());
                    self.set_error(message);
                }
            }
            Err(error) => {
                zero_string(&mut cookie);
                self.connection.failed();
                self.pending_connect_target = None;
                self.sudo_inflight = None;
                self.sync_state();
                self.push_log(format!("gpclient connect failed: {error}"));
                self.set_error(error);
            }
        }
    }

    pub(super) fn sudo_authenticated(&mut self) {
        let Some(mut request) = self.connection.take_sudo_request() else {
            return;
        };
        self.sudo_inflight = None;
        self.clear_error();
        self.push_log("sudo authenticated");

        let action = request.action;
        match action {
            SudoAction::Connect => {
                if let Some(cookie) = request.cookie.take() {
                    self.start_gpclient(cookie);
                } else {
                    self.connection.disconnected();
                    self.pending_connect_target = None;
                    self.sync_state();
                    self.push_log("authentication cookie expired. Reconnect");
                }
            }
            SudoAction::Disconnect | SudoAction::Quit => self.start_gpclient_disconnect(),
        }
    }
}
