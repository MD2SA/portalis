use super::{App, Backend, Modal, Msg, NoticeKind, Page, SudoAction, SudoPrompt};
use crate::client;
use crate::connection::ChildGuard;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

impl App {
    pub(super) fn spawn_connect(&mut self) {
        if self.backend != Backend::Official {
            self.push_log("official globalprotect CLI not found".to_string());
            return;
        }
        if self.log_collect_inflight
            || self.pending_quit.is_some()
            || self.connection.is_active()
            || self.connection.has_child()
        {
            self.push_log("already connected or busy".to_string());
            return;
        }
        if !self.installed {
            self.push_log(
                "globalprotect not found in PATH; install it with installers/arch/gp_install_arch.sh first"
                    .to_string(),
            );
            return;
        }
        if self.cfg.portal().trim().is_empty() {
            self.push_log("portal is empty; press 'p' to configure it".to_string());
            return;
        }
        if self.cfg.username().trim().is_empty() {
            self.push_log(
                "warning: username is empty; press 'u' if the client asks for one".to_string(),
            );
        }

        self.error = None;
        let epoch = self.connection.begin_official_connect();
        let Some(control) = self.connection.auth_control() else {
            self.error = Some("internal error: missing connect handle".to_string());
            return;
        };
        self.push_log(format!(
            "> globalprotect connect --portal {}",
            self.cfg.portal().trim()
        ));
        self.push_log("waiting for the browser (SSO/MFA)...".to_string());

        let tx = self.tx.clone();
        let portal = self.cfg.portal().to_string();
        let username = self.cfg.username().to_string();
        thread::spawn(move || {
            let result = client::connect(&portal, &username, control);
            let _ = tx.send(Msg::ConnectDone(epoch, result));
        });
    }

    pub(super) fn spawn_disconnect(&mut self) {
        if self.backend != Backend::Official {
            self.push_log("official globalprotect CLI not found".to_string());
            return;
        }
        if self.log_collect_inflight || self.connection.state().is_busy() {
            self.push_log("already connecting or disconnecting".to_string());
            return;
        }
        self.begin_official_disconnect();
    }

    pub(super) fn begin_official_disconnect(&mut self) {
        self.error = None;
        let epoch = self.connection.begin_disconnect();
        self.push_log("> globalprotect disconnect".to_string());

        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::disconnect();
            let _ = tx.send(Msg::DisconnectDone(epoch, result));
        });
    }

    pub(super) fn cancel_auth(&mut self, timeout: bool) {
        if self.connection.auth_cancel_reason().is_some() {
            return;
        }
        let requested = if timeout {
            self.connection.request_auth_cancel(true)
        } else {
            self.connection.cancel_auth()
        };
        if requested.is_none() && self.connection.auth_cancel_reason().is_none() {
            return;
        }
        let message = if timeout {
            "Authentication timed out; cancelling..."
        } else {
            "Cancelling authentication..."
        };
        self.push_log(message.to_string());
        self.set_notice_kind("Cancelling authentication", NoticeKind::Info);
    }

    pub(super) fn check_auth_timeout(&mut self) {
        if self
            .connection
            .auth_started()
            .is_some_and(|started| started.elapsed() > Duration::from_secs(180))
        {
            self.cancel_auth(true);
        }
    }

    pub(super) fn gpclient_connect(&mut self) {
        if self.log_collect_inflight
            || self.pending_quit.is_some()
            || self.connection.is_active()
            || self.connection.has_child()
        {
            self.push_log("already connected or busy".to_string());
            return;
        }
        let target = match self.connect_target() {
            Ok(target) => target,
            Err(error) => {
                self.push_log(error.clone());
                self.error = Some(error);
                self.set_notice_kind("Connection target is not configured", NoticeKind::Warning);
                return;
            }
        };

        self.error = None;
        let (epoch, auth_control) = self.connection.begin_auth();
        self.pending_connect_target = Some(target.clone());
        self.push_log(format!("> {}", client::describe_gpauth(&target)));
        self.push_log("browser will open; complete SSO/MFA. The TUI stays visible.".to_string());

        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::gpclient_auth(&target, auth_control);
            let _ = tx.send(Msg::GpclientAuth(epoch, result));
        });
    }

    pub(super) fn finish_gpclient_connect(&mut self, auth: client::AuthResult) {
        self.push_log("SSO done; starting gpclient".to_string());
        if auth.sudo_ready {
            self.start_gpclient(auth.cookie);
        } else {
            self.begin_sudo_connect(auth.cookie);
        }
    }

    pub(super) fn begin_sudo_connect(&mut self, cookie: String) {
        self.connection
            .begin_waiting_sudo(SudoAction::Connect, Some(cookie));
        if self.sudo_prompt().is_none() {
            self.push_log("sudo needs a password; enter it in the prompt".to_string());
            self.open_sudo_prompt();
        }
    }

    pub(super) fn start_gpclient(&mut self, cookie: String) {
        let Some(target) = self.pending_connect_target.clone() else {
            self.push_log("connection target expired; reconnect".to_string());
            self.error = Some("connection target expired; reconnect".to_string());
            self.connection.failed();
            return;
        };
        self.push_log(format!("> {}", client::describe_gpclient(&target)));
        let result = client::gpclient_start(&cookie, &target);

        match result {
            Ok(client::GpclientStart::Running(child)) => {
                self.connection.start_gpclient(ChildGuard::new_group(child));
                self.gpclient_log = client::gpclient_log_path();
                self.push_log("gpclient started in the background".to_string());
                self.set_notice("gpclient started");
                self.clear_pending_connect_target();
                if let Some(path) = &self.gpclient_log {
                    self.push_log(format!("gpclient log: {}", path.display()));
                }
            }
            Ok(client::GpclientStart::EarlyExit(exit)) => {
                self.gpclient_log = client::gpclient_log_path();
                for line in &exit.log {
                    self.push_log(format!("gpclient: {line}"));
                }
                if exit.needs_sudo {
                    // The cookie was consumed by the failed start, but this
                    // function still owns it. Keep it with the pending sudo
                    // request so the retry after authentication can reuse it.
                    self.push_log(
                        "gpclient exited immediately; sudo needs a password again".to_string(),
                    );
                    self.begin_sudo_connect(cookie);
                } else {
                    let log = self
                        .gpclient_log
                        .as_ref()
                        .map(|path| format!("; see {}", path.display()))
                        .unwrap_or_default();
                    let message = format!("gpclient exited immediately ({}){log}", exit.status);
                    self.push_log(message.clone());
                    self.error = Some(message);
                    self.connection.failed();
                    self.clear_pending_connect_target();
                }
            }
            Err(error) => {
                self.push_log(format!("gpclient connect failed: {error}"));
                self.error = Some(error);
                self.connection.failed();
                self.clear_pending_connect_target();
            }
        }
        self.spawn_refresh();
    }

    pub(super) fn gpclient_disconnect(&mut self) {
        if self.log_collect_inflight || self.pending_quit.is_some() {
            self.push_log("already connecting or disconnecting".to_string());
            return;
        }
        if self.connection.state().is_busy() {
            self.push_log("already connecting or disconnecting".to_string());
            return;
        }

        // Try the cached timestamp first. If it expired, the worker reports
        // it and Msg::GpclientDisconnected opens the password prompt.
        self.begin_gpclient_disconnect();
    }

    pub(super) fn begin_gpclient_disconnect(&mut self) {
        self.error = None;
        let epoch = self.connection.begin_disconnect();
        self.push_log("> sudo -n gpclient disconnect".to_string());

        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::gpclient_disconnect();
            let _ = tx.send(Msg::GpclientDisconnected(epoch, result));
        });
    }

    pub(super) fn open_sudo_prompt(&mut self) {
        if self.sudo_prompt().is_some() {
            return;
        }
        if !matches!(self.modal, Modal::None) {
            // Do not overwrite an unrelated modal (help, edit, profile, ...).
            // The run loop opens the prompt once that modal is closed.
            self.sudo_prompt_pending = true;
            return;
        }
        self.modal = Modal::Sudo(SudoPrompt::new());
        self.sudo_prompt_pending = false;
    }

    pub(super) fn sync_sudo_prompt(&mut self) {
        if self.connection.sudo_action().is_none() {
            if self.take_sudo_prompt().is_some() {
                self.push_log("sudo prompt closed; the connection moved on".to_string());
            }
            self.sudo_prompt_pending = false;
            return;
        }
        if self.sudo_prompt().is_some() {
            self.sudo_prompt_pending = false;
            return;
        }
        if self.sudo_prompt_pending && matches!(self.modal, Modal::None) {
            self.modal = Modal::Sudo(SudoPrompt::new());
            self.sudo_prompt_pending = false;
        }
    }

    pub(super) fn sudo_prompt(&self) -> Option<&SudoPrompt> {
        match &self.modal {
            Modal::Sudo(prompt) => Some(prompt),
            _ => None,
        }
    }

    pub(super) fn sudo_prompt_mut(&mut self) -> Option<&mut SudoPrompt> {
        match &mut self.modal {
            Modal::Sudo(prompt) => Some(prompt),
            _ => None,
        }
    }

    pub(super) fn take_sudo_prompt(&mut self) -> Option<SudoPrompt> {
        let prompt = match std::mem::replace(&mut self.modal, Modal::None) {
            Modal::Sudo(prompt) => Some(prompt),
            modal => {
                self.modal = modal;
                None
            }
        };
        if prompt.is_some() {
            self.sudo_prompt_pending = false;
        }
        prompt
    }

    pub(super) fn handle_sudo_key(&mut self, key: KeyEvent) -> bool {
        if self.sudo_prompt().is_none() {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            self.cancel_sudo_prompt();
            return false;
        }
        match key.code {
            KeyCode::Enter => self.submit_sudo(),
            KeyCode::Esc => self.cancel_sudo_prompt(),
            KeyCode::Backspace => {
                if let Some(prompt) = self.sudo_prompt_mut() {
                    prompt.pop_char();
                }
            }
            KeyCode::Char(character) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(prompt) = self.sudo_prompt_mut() {
                    prompt.push_char(character);
                }
            }
            _ => {}
        }
        false
    }

    pub(super) fn submit_sudo(&mut self) {
        let Some(prompt) = self.sudo_prompt() else {
            return;
        };
        if prompt.inflight {
            return;
        }
        if self.connection.sudo_action().is_none() {
            // The phase moved on while the prompt was open.
            self.take_sudo_prompt();
            return;
        }
        if prompt.password.is_empty() {
            if let Some(prompt) = self.sudo_prompt_mut() {
                prompt.error = Some("password cannot be empty".to_string());
            }
            return;
        }

        let epoch = self.connection.begin_sudo_auth();
        let Some(prompt) = self.sudo_prompt_mut() else {
            return;
        };
        prompt.inflight = true;
        prompt.error = None;
        let mut password = std::mem::take(&mut prompt.password);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::sudo_authenticate(&password);
            password.fill(0);
            let _ = tx.send(Msg::SudoAuth(epoch, result));
        });
    }

    pub(super) fn cancel_sudo_prompt(&mut self) {
        if self.take_sudo_prompt().is_none() {
            return;
        }
        self.pending_quit = None;
        self.connection.cancel_sudo();
        self.clear_pending_connect_target();
        self.push_log("sudo authentication cancelled".to_string());
        self.set_notice_kind("Sudo cancelled", NoticeKind::Warning);
    }

    pub(super) fn sudo_authenticated(&mut self) {
        if self.take_sudo_prompt().is_none() {
            return;
        }
        let Some(request) = self.connection.take_sudo_request() else {
            return;
        };
        self.push_log("sudo authenticated".to_string());

        match request.action {
            SudoAction::Connect => {
                if let Some(cookie) = request.cookie {
                    self.start_gpclient(cookie);
                } else {
                    self.connection.disconnected();
                    self.clear_pending_connect_target();
                    self.push_log("authentication cookie expired; reconnect".to_string());
                    self.set_notice_kind("Authentication expired", NoticeKind::Warning);
                }
            }
            SudoAction::Disconnect => self.begin_gpclient_disconnect(),
            SudoAction::Quit => {
                self.start_pending_quit(false);
                self.begin_gpclient_disconnect();
            }
        }
    }

    pub(super) fn spawn_start_gpa(&mut self) {
        if self.backend != Backend::Official {
            self.push_log("gpa is only used by the official backend".to_string());
            return;
        }
        self.push_log("> systemctl --user start gpa.service".to_string());
        let epoch = self.connection.operation_epoch();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::start_gpa();
            let _ = tx.send(Msg::GpaStarted(epoch, result));
        });
    }

    pub(super) fn spawn_collect_log(&mut self) {
        if self.backend == Backend::Gpclient {
            if self.log_collect_inflight {
                self.push_log("log collection is already running".to_string());
                return;
            }
            self.log_collect_inflight = true;
            self.push_log("> reading gpclient log".to_string());
            let epoch = self.connection.operation_epoch();
            let tx = self.tx.clone();
            thread::spawn(move || {
                let result = client::gpclient_log_tail(40).map(|lines| {
                    if lines.is_empty() {
                        "gpclient log is empty".to_string()
                    } else {
                        lines
                            .into_iter()
                            .map(|line| format!("gpclient: {line}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                });
                let _ = tx.send(Msg::LogCollected(epoch, result));
            });
            return;
        }
        if self.backend != Backend::Official {
            self.push_log("no backend installed".to_string());
            return;
        }
        if self.log_collect_inflight || self.connection.state().is_busy() {
            self.push_log("wait for the current operation to finish".to_string());
            return;
        }
        self.log_collect_inflight = true;
        self.push_log("> globalprotect collect-log".to_string());
        let epoch = self.connection.operation_epoch();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::collect_log();
            let _ = tx.send(Msg::LogCollected(epoch, result));
        });
    }

    pub(super) fn write_diagnostics(&mut self) {
        self.spawn_diagnostics();
    }

    pub(super) fn spawn_diagnostics(&mut self) {
        if self.diagnostics_inflight {
            self.push_log("diagnostics are already being written".to_string());
            return;
        }
        self.diagnostics_inflight = true;
        let input = DiagnosticsInput {
            state: self.state().label(),
            backend: self.backend.label(),
            preference: self.preference.as_str(),
            portal: self.cfg.portal().to_string(),
            gateway: self.effective_gateway(),
            mode: self.effective_mode().as_str().to_string(),
            username: self.cfg.username().to_string(),
            installed: self.installed,
            details: self.details.clone(),
            error: self.error.clone(),
            gpclient_log: self.gpclient_log.clone(),
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = write_diagnostics(input);
            let _ = tx.send(Msg::DiagnosticsDone(result));
        });
    }

    pub(super) fn maybe_load_ssl_only(&mut self) {
        self.track_page_change();
        if !self.ssl_only_needs_load() {
            return;
        }
        self.ssl_only_attempted = true;
        self.ssl_only_inflight = true;
        let epoch = self.connection.operation_epoch();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::ssl_only_status();
            let _ = tx.send(Msg::SslOnlyLoaded(epoch, result));
        });
    }

    pub(super) fn ssl_only_needs_load(&self) -> bool {
        self.page == Page::Config
            && self.backend == Backend::Official
            && self.ssl_only.is_none()
            && !self.ssl_only_inflight
            && !self.ssl_only_attempted
    }

    pub(super) fn toggle_ssl_only(&mut self) {
        if self.backend != Backend::Official {
            self.push_log("SSL-only is only available with the official backend".to_string());
            return;
        }
        let Some(current) = self.ssl_only else {
            self.push_log("SSL-only status is still loading".to_string());
            return;
        };
        if self.ssl_only_inflight {
            return;
        }
        self.ssl_only_inflight = true;
        let epoch = self.connection.operation_epoch();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = client::toggle_ssl_only(current);
            let _ = tx.send(Msg::SslOnlySet(epoch, result));
        });
    }
}

struct DiagnosticsInput {
    state: &'static str,
    backend: &'static str,
    preference: &'static str,
    portal: String,
    gateway: String,
    mode: String,
    username: String,
    installed: bool,
    details: client::Details,
    error: Option<String>,
    gpclient_log: Option<PathBuf>,
}

fn write_diagnostics(input: DiagnosticsInput) -> Result<PathBuf, String> {
    let mut text = format!(
        "gp-tui {}\nstate: {}\nbackend: {}\npreference: {}\nmode: {}\nportal: {}\nconnect_gateway: {}\nuser: {}\noverall: {}\n",
        env!("CARGO_PKG_VERSION"),
        input.state,
        input.backend,
        input.preference,
        input.mode,
        input.portal,
        input.gateway,
        input.username,
        if input.installed {
            "installed"
        } else {
            "missing"
        },
    );
    text.push_str(&format!(
        "ip: {}\ngateway: {}\ngateway_ip: {}\nprotocol: {}\nuptime: {}\n",
        input.details.ip,
        input.details.gateway,
        input.details.gateway_ip,
        input.details.protocol,
        input.details.uptime,
    ));
    text.push_str(&format!(
        "gpa: {}\ngpd: {}\n",
        super::systemctl_state(&["--user", "is-active", "gpa.service"]),
        super::systemctl_state(&["is-active", "gpd.service"]),
    ));
    if let Some(error) = &input.error {
        text.push_str(&format!("error: {error}\n"));
    }
    if let Some(path) = &input.gpclient_log {
        text.push_str(&format!("gpclient_log: {}\n", path.display()));
        if let Ok(lines) = client::gpclient_log_tail(60) {
            text.push_str("--- gpclient.log ---\n");
            for line in lines {
                text.push_str(&line);
                text.push('\n');
            }
        }
    }

    let Some(cache) = dirs::cache_dir() else {
        return Err("cannot determine cache directory".to_string());
    };
    let dir = cache.join("gp-tui");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("creating {}: {error}", dir.display()))?;
    let path = dir.join("diagnostics.txt");
    std::fs::write(&path, text).map_err(|error| format!("writing {}: {error}", path.display()))?;
    if let Ok(metadata) = std::fs::metadata(&path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o600);
        let _ = std::fs::set_permissions(&path, permissions);
    }
    Ok(path)
}
