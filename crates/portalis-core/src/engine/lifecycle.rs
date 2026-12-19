use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedReconnect {
    pub(super) reason: ReconnectReason,
    attempt: u32,
    gateway: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Lifecycle {
    pub(super) armed: bool,
    pub(super) established: bool,
    pub(super) attempt: u32,
    pub(super) gateway_override: Option<String>,
    pub(super) after_teardown: Option<PlannedReconnect>,
    pub(super) scheduled: Option<(Instant, PlannedReconnect)>,
    pub(super) session: Option<SessionInfo>,
    pub(super) warned: Option<ExpiryWarning>,
    pub(super) known_gateways: Vec<GatewayInfo>,
    pub(super) gateways_loaded_for: Option<VpnState>,
    pub(super) resumed_at: Option<Instant>,
    pub(super) network_lost_at: Option<Instant>,
}

impl Engine {
    pub fn retry(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::Retry, gateway);
    }

    pub fn switch_gateway(&mut self, gateway: &str) {
        if self.backend != Backend::Gpclient {
            let message = "switching gateways needs the gpclient backend".to_string();
            self.push_log(message.clone());
            self.set_error(message);
            return;
        }
        let host = normalize_server(gateway);
        if host.is_empty() {
            self.push_log("switch gateway: no gateway selected");
            return;
        }
        self.request_reconnect(ReconnectReason::SwitchGateway, Some(host));
    }

    // No backend can extend in place, so extend re-authenticates.
    pub fn extend_session(&mut self) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(ReconnectReason::ExtendSession, gateway);
    }

    pub fn clear_credentials_and_retry(&mut self) {
        if self.clear_credentials().is_ok() {
            let gateway = self.lifecycle.gateway_override.clone();
            self.request_reconnect(ReconnectReason::ClearCredentials, gateway);
        }
    }

    pub fn cancel_reconnect(&mut self) {
        self.disarm_reconnect();
    }

    pub fn handle_system_event(&mut self, event: SystemEvent) {
        if !self.config.session.reconnect_on_network_change {
            return;
        }
        match event {
            SystemEvent::Suspending => self.push_log("system is suspending"),
            SystemEvent::Resumed => self.handle_resumed(),
            SystemEvent::NetworkDown => self.handle_network_down(),
            SystemEvent::NetworkUp => self.handle_network_up(),
        }
    }

    fn handle_network_down(&mut self) {
        if !self.session_is_established() || !self.tunnel_is_live() {
            return;
        }
        self.lifecycle.network_lost_at = Some(Instant::now());
        self.push_log("network lost");
    }

    fn handle_network_up(&mut self) {
        let lost = self.lifecycle.network_lost_at.take().is_some();
        if self.reconnect_pending_or_running() {
            return;
        }
        if self.session_was_lost() {
            self.reconnect_now(ReconnectReason::NetworkChanged);
            return;
        }
        if lost && self.session_is_established() && self.tunnel_is_live() {
            self.restart_live_tunnel(ReconnectReason::NetworkChanged);
            return;
        }
        if self.connection.state() == VpnState::Connected {
            self.push_log(format!(
                "{}: tunnel still up",
                ReconnectReason::NetworkChanged.label()
            ));
        }
    }

    fn handle_resumed(&mut self) {
        self.lifecycle.resumed_at = Some(Instant::now());
        if self.session_was_lost() {
            self.reconnect_now(ReconnectReason::Resumed);
            return;
        }
        if self.session_is_established()
            && self.connection.has_child()
            && !self.reconnect_pending_or_running()
        {
            self.lifecycle.network_lost_at = None;
            self.restart_live_tunnel(ReconnectReason::Resumed);
            return;
        }
        if self.connection.state() == VpnState::Connected {
            self.push_log(format!(
                "{}: tunnel still up",
                ReconnectReason::Resumed.label()
            ));
        }
    }

    fn session_is_established(&self) -> bool {
        self.lifecycle.established || self.connection.state() == VpnState::Connected
    }

    fn tunnel_is_live(&self) -> bool {
        self.connection.state() == VpnState::Connected || self.connection.has_child()
    }

    fn reconnect_pending_or_running(&self) -> bool {
        self.lifecycle.after_teardown.is_some()
            || self.lifecycle.scheduled.is_some()
            || self.connection.state().is_busy()
            || self.connection.auth_cancel_reason().is_some()
    }

    fn restart_live_tunnel(&mut self, reason: ReconnectReason) {
        let gateway = self.lifecycle.gateway_override.clone();
        self.request_reconnect(reason, gateway);
    }

    pub fn session_info(&self) -> Option<&SessionInfo> {
        self.lifecycle.session.as_ref()
    }

    fn session_was_lost(&self) -> bool {
        self.lifecycle.armed
            && self.lifecycle.established
            && matches!(
                self.connection.state(),
                VpnState::Disconnected | VpnState::Error
            )
            && !self.connection.has_child()
            && self.connection.auth_cancel_reason().is_none()
    }

    fn reconnect_now(&mut self, reason: ReconnectReason) {
        let planned = PlannedReconnect {
            reason,
            attempt: self.lifecycle.attempt,
            gateway: self.lifecycle.gateway_override.clone(),
        };
        self.lifecycle.network_lost_at = None;
        self.push_log(format!(
            "{}: reconnecting the dropped session",
            reason.label()
        ));
        self.lifecycle.scheduled = Some((Instant::now(), planned));
        self.check_reconnect(Instant::now());
    }

    fn request_reconnect(&mut self, reason: ReconnectReason, gateway: Option<String>) {
        if self.backend == Backend::None {
            self.push_log(
                "no backend installed: install globalprotect or globalprotect-openconnect",
            );
            return;
        }
        let state = self.connection.state();
        if state.is_busy() || self.connection.auth_cancel_reason().is_some() {
            self.push_log(format!(
                "{}: wait for the current operation to finish",
                reason.label()
            ));
            return;
        }
        self.lifecycle.armed = true;
        self.lifecycle.attempt = 0;
        self.lifecycle.scheduled = None;
        self.lifecycle.gateway_override = gateway.clone();
        let planned = PlannedReconnect {
            reason,
            attempt: 0,
            gateway,
        };
        if self.connection.has_child() || state == VpnState::Connected {
            self.events.push_back(EngineEvent::UserStop);
            self.lifecycle.after_teardown = Some(planned);
            self.push_log(format!(
                "{}: disconnecting first, then signing in again",
                reason.label()
            ));
            match self.backend {
                Backend::Gpclient => self.start_gpclient_disconnect(),
                Backend::Official => self.start_official_disconnect(),
                Backend::None => {}
            }
        } else {
            self.lifecycle.after_teardown = None;
            self.start_planned(planned);
        }
        self.sync_lifecycle_fields();
    }

    fn start_planned(&mut self, planned: PlannedReconnect) {
        self.lifecycle.gateway_override = planned.gateway.clone();
        self.push_log(format!("Reconnecting ({})", planned.reason.label()));
        self.events.push_back(EngineEvent::Reconnecting {
            reason: planned.reason,
            attempt: planned.attempt,
        });
        self.begin_connect();
    }

    pub(super) fn check_reconnect(&mut self, now: Instant) {
        if !matches!(&self.lifecycle.scheduled, Some((at, _)) if *at <= now) {
            return;
        }
        let Some((_, planned)) = self.lifecycle.scheduled.take() else {
            return;
        };
        if self.connection.is_active()
            || self.connection.has_child()
            || self.connection.auth_cancel_reason().is_some()
        {
            self.push_log("reconnect skipped: a connection is already in progress");
        } else {
            self.start_planned(planned);
        }
        self.sync_lifecycle_fields();
    }

    pub(super) fn disarm_reconnect(&mut self) {
        let teardown = self.lifecycle.after_teardown.take().is_some();
        let scheduled = self.lifecycle.scheduled.take().is_some();
        self.lifecycle.armed = false;
        self.lifecycle.established = false;
        self.lifecycle.attempt = 0;
        self.lifecycle.resumed_at = None;
        self.lifecycle.network_lost_at = None;
        if teardown || scheduled {
            self.push_log("pending reconnect cancelled");
            self.events.push_back(EngineEvent::ReconnectCancelled);
        }
        self.sync_lifecycle_fields();
    }

    pub(super) fn lifecycle_transition(&mut self, previous: VpnState, state: VpnState) {
        if previous == VpnState::Connected || state == VpnState::Connected {
            self.lifecycle.session = None;
            self.lifecycle.warned = None;
        }
        if state == VpnState::Connected {
            if self.lifecycle.armed {
                self.lifecycle.established = true;
            }
            self.lifecycle.attempt = 0;
            self.lifecycle.network_lost_at = None;
            return;
        }
        if !matches!(state, VpnState::Disconnected | VpnState::Error) {
            return;
        }
        if let Some(planned) = self.lifecycle.after_teardown.take() {
            if state == VpnState::Disconnected {
                self.lifecycle.scheduled = Some((Instant::now(), planned));
            } else {
                self.push_log("reconnect abandoned: the tunnel could not be stopped");
            }
            return;
        }
        if !previous.is_active() || !self.lifecycle.armed || !self.lifecycle.established {
            return;
        }
        let resumed_recently = self
            .lifecycle
            .resumed_at
            .is_some_and(|at| at.elapsed() <= RESUME_RECONNECT_WINDOW);
        if resumed_recently && self.config.session.reconnect_on_network_change {
            self.lifecycle.resumed_at = None;
            let planned = PlannedReconnect {
                reason: ReconnectReason::Resumed,
                attempt: self.lifecycle.attempt,
                gateway: self.lifecycle.gateway_override.clone(),
            };
            self.push_log("tunnel dropped after resume, reconnecting");
            self.lifecycle.scheduled = Some((Instant::now(), planned));
        } else if self.config.session.auto_reconnect {
            self.schedule_auto_reconnect();
        }
    }

    fn schedule_auto_reconnect(&mut self) {
        let attempt = self.lifecycle.attempt + 1;
        match session::reconnect_delay(attempt) {
            Some(delay) => {
                self.lifecycle.attempt = attempt;
                let planned = PlannedReconnect {
                    reason: ReconnectReason::AutoReconnect,
                    attempt,
                    gateway: self.lifecycle.gateway_override.clone(),
                };
                self.lifecycle.scheduled = Some((Instant::now() + delay, planned));
                self.push_log(format!(
                    "Connection lost. Reconnecting in {}s (attempt {attempt}/{MAX_RECONNECT_ATTEMPTS})",
                    delay.as_secs()
                ));
                self.events.push_back(EngineEvent::ReconnectScheduled {
                    reason: ReconnectReason::AutoReconnect,
                    attempt,
                    delay,
                });
            }
            None => {
                let attempts = self.lifecycle.attempt;
                self.lifecycle.attempt = 0;
                self.lifecycle.established = false;
                self.push_log(format!("Auto-reconnect gave up after {attempts} attempts"));
                self.events
                    .push_back(EngineEvent::ReconnectGaveUp { attempts });
            }
        }
    }

    pub(super) fn check_session_expiry(&mut self, now: SystemTime) {
        if self.connection.state() != VpnState::Connected {
            return;
        }
        let Some(expires_at) = self.lifecycle.session.as_ref().map(|info| info.expires_at) else {
            return;
        };
        let remaining = expires_at.duration_since(now).unwrap_or(Duration::ZERO);
        let Some(warning) = ExpiryWarning::for_remaining(remaining) else {
            return;
        };
        if self.lifecycle.warned.is_some_and(|sent| sent >= warning) {
            return;
        }
        self.lifecycle.warned = Some(warning);
        self.push_log(format!(
            "Session expires in {}",
            session::format_remaining(remaining)
        ));
        self.events.push_back(EngineEvent::SessionExpiring {
            warning,
            expires_at,
        });
    }

    // Only trust the lifetime for a tunnel this engine owns, so another run's log cannot invent an expiry.
    pub(super) fn refresh_session_details(&mut self) {
        let state = self.connection.state();
        let backend = match self.backend {
            Backend::Gpclient => Some(self.backends.gpclient().clone()),
            Backend::Official => Some(self.backends.official().clone()),
            Backend::None => None,
        };
        if let Some(backend) = backend {
            let owned = self.connection.has_child() || self.backend == Backend::Official;
            if state == VpnState::Connected && owned && self.lifecycle.session.is_none() {
                if let Some(info) = backend
                    .session_info()
                    .filter(|info| info.expires_at > SystemTime::now())
                {
                    if let Ok(remaining) = info.expires_at.duration_since(SystemTime::now()) {
                        self.push_log(format!(
                            "Session lifetime: expires in {}{}",
                            session::format_remaining(remaining),
                            if info.gateway_allows_extension {
                                " (gateway allows extension)"
                            } else {
                                ""
                            }
                        ));
                    }
                    self.lifecycle.session = Some(info);
                }
            }
            if self.lifecycle.gateways_loaded_for != Some(state) {
                self.lifecycle.gateways_loaded_for = Some(state);
                for gateway in backend.known_gateways() {
                    if !self
                        .lifecycle
                        .known_gateways
                        .iter()
                        .any(|known| known.host == gateway.host)
                    {
                        self.lifecycle.known_gateways.push(gateway);
                    }
                }
            }
        }
        self.sync_lifecycle_fields();
        self.check_session_expiry(SystemTime::now());
    }

    fn gateway_choices(&self) -> Vec<GatewayInfo> {
        let mut gateways = self.lifecycle.known_gateways.clone();
        for (name, host) in [
            ("Configured gateway", self.config.gateway()),
            ("Portal host", self.config.portal()),
        ] {
            let host = normalize_server(host);
            if !host.is_empty() && !gateways.iter().any(|known| known.host == host) {
                gateways.push(GatewayInfo {
                    name: name.to_string(),
                    host,
                });
            }
        }
        gateways
    }

    pub(super) fn sync_lifecycle_fields(&mut self) {
        let connected = self.connection.state() == VpnState::Connected;
        self.snapshot.session_expires_at = self
            .lifecycle
            .session
            .as_ref()
            .filter(|_| connected)
            .map(|info| info.expires_at);
        let status = |planned: &PlannedReconnect, at: Option<Instant>| ReconnectStatus {
            reason: planned.reason,
            attempt: planned.attempt,
            max_attempts: MAX_RECONNECT_ATTEMPTS,
            at,
        };
        self.snapshot.reconnect = match (&self.lifecycle.scheduled, &self.lifecycle.after_teardown)
        {
            (Some((at, planned)), _) => Some(status(planned, Some(*at))),
            (None, Some(planned)) => Some(status(planned, None)),
            (None, None) => None,
        };
        self.snapshot.known_gateways = self.gateway_choices();
        self.snapshot.can_switch_gateway = self.backend == Backend::Gpclient;
        self.snapshot.can_clear_credentials = self.backend == Backend::Gpclient;
    }
}
