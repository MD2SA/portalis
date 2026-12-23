use super::*;

#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub state: VpnState,
    pub backend_label: &'static str,
    pub preference: BackendPreference,
    pub installed: bool,
    pub active_profile: String,
    pub portal: String,
    pub mode: ConnectMode,
    pub gateway: String,
    pub selected_gateway: String,
    pub client_os: ClientOs,
    pub username: String,
    pub details: Details,
    pub gpa_active: bool,
    pub error: Option<Failure>,
    // Offer Disconnect even in Error while a child is still tracked.
    pub has_child: bool,
    pub auth_cancelling: bool,
    pub session_expires_at: Option<SystemTime>,
    pub reconnect: Option<ReconnectStatus>,
    pub known_gateways: Vec<GatewayInfo>,
    pub can_switch_gateway: bool,
    pub can_clear_credentials: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectStatus {
    pub reason: ReconnectReason,
    pub attempt: u32,
    pub max_attempts: u32,
    pub at: Option<Instant>,
}

impl EngineSnapshot {
    pub fn from_config(config: &Config, preference: BackendPreference, backend: Backend) -> Self {
        let state = if backend == Backend::None {
            VpnState::NoBackend
        } else {
            VpnState::Unknown
        };
        Self {
            state,
            backend_label: backend.label(),
            preference,
            installed: backend != Backend::None,
            active_profile: active_profile_name(config),
            portal: config.portal().to_string(),
            mode: config.mode(),
            gateway: config.gateway().to_string(),
            selected_gateway: config.options().selected_gateway,
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
            has_child: false,
            auth_cancelling: false,
            session_expires_at: None,
            reconnect: None,
            known_gateways: Vec::new(),
            can_switch_gateway: false,
            can_clear_credentials: false,
        }
    }

    pub fn from_client_snapshot(
        config: &Config,
        preference: BackendPreference,
        snapshot: &Snapshot,
    ) -> Self {
        Self {
            state: VpnState::from_snapshot(&snapshot.status),
            backend_label: snapshot.backend.label(),
            preference,
            installed: snapshot.installed,
            active_profile: active_profile_name(config),
            portal: config.portal().to_string(),
            mode: config.mode(),
            gateway: config.gateway().to_string(),
            selected_gateway: config.options().selected_gateway,
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: snapshot.details.clone(),
            gpa_active: snapshot.gpa_active,
            error: snapshot.error.clone(),
            has_child: false,
            auth_cancelling: false,
            session_expires_at: None,
            reconnect: None,
            known_gateways: Vec::new(),
            can_switch_gateway: false,
            can_clear_credentials: false,
        }
    }
}

fn active_profile_name(config: &Config) -> String {
    config
        .active_profile()
        .map(|profile| profile.name.clone())
        .unwrap_or_default()
}
