//! Read-only state engine shared by the GPUI app and future frontends.
//!
//! The engine owns a [`Config`], resolves the backend preference exactly like
//! the TUI and maps a fresh [`client::Snapshot`] into a UI-friendly
//! [`EngineSnapshot`]. It only polls status: it never starts `gpauth` or
//! `gpclient`, never asks for sudo and never writes the config.

use crate::client::{self, Backend, BackendPreference, Details};
use crate::config::{ClientOs, Config, ConnectMode};
use crate::model::VpnState;

/// Everything a frontend needs to render the current state.
///
/// Values are plain owned data so the snapshot can be cloned into UI state
/// without holding locks or borrowing the engine.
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
    pub client_os: ClientOs,
    pub username: String,
    pub details: Details,
    pub gpa_active: bool,
    pub error: Option<String>,
}

impl EngineSnapshot {
    /// Snapshot for a freshly loaded config, before the first refresh.
    ///
    /// Without a live status the state is `NoBackend` when detection found
    /// nothing and `Unknown` otherwise. Call [`Engine::refresh`] for the real
    /// state.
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
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: Details::default(),
            gpa_active: false,
            error: None,
        }
    }

    /// Pure mapping from a backend snapshot; used by [`Engine::refresh`] and
    /// directly by tests that cannot rely on a host backend.
    pub fn from_client_snapshot(
        config: &Config,
        preference: BackendPreference,
        snapshot: &client::Snapshot,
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
            client_os: config.client_os(),
            username: config.username().to_string(),
            details: snapshot.details.clone(),
            gpa_active: snapshot.gpa_active,
            error: snapshot.error.clone(),
        }
    }
}

fn active_profile_name(config: &Config) -> String {
    config
        .active_profile()
        .map(|profile| profile.name.clone())
        .unwrap_or_default()
}

/// Read-only owner of the config and the latest backend snapshot.
#[derive(Debug, Clone)]
pub struct Engine {
    config: Config,
    preference: BackendPreference,
    backend: Backend,
    snapshot: EngineSnapshot,
}

impl Engine {
    /// Load the config and detect the backend. No backend command is run until
    /// [`Engine::refresh`] is called.
    pub fn new(config: Config) -> Self {
        let preference = BackendPreference::parse(config.backend());
        let backend = client::detect_backend(preference);
        let snapshot = EngineSnapshot::from_config(&config, preference, backend);
        Self {
            config,
            preference,
            backend,
            snapshot,
        }
    }

    /// Poll the backend once and replace the cached snapshot.
    pub fn refresh(&mut self) {
        let snapshot = client::snapshot(self.preference);
        self.backend = snapshot.backend;
        self.snapshot =
            EngineSnapshot::from_client_snapshot(&self.config, self.preference, &snapshot);
    }

    /// Latest snapshot; cheap to clone for UI state.
    pub fn snapshot(&self) -> &EngineSnapshot {
        &self.snapshot
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn preference(&self) -> BackendPreference {
        self.preference
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Swap in a config that was edited elsewhere (for future settings writes).
    ///
    /// Re-detects the backend and rebuilds the config-derived part of the
    /// snapshot. The previous live status and details are dropped; call
    /// [`Engine::refresh`] afterwards to poll the backend again.
    pub fn replace_config(&mut self, config: Config) {
        self.config = config;
        self.preference = BackendPreference::parse(self.config.backend());
        self.backend = client::detect_backend(self.preference);
        self.snapshot = EngineSnapshot::from_config(&self.config, self.preference, self.backend);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with(backend: &str) -> Config {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.set_gateway("gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.set_username("alice".to_string());
        config.set_backend(backend.to_string());
        config
    }

    fn snapshot() -> client::Snapshot {
        client::Snapshot {
            backend: Backend::Gpclient,
            installed: true,
            status: "Connected".to_string(),
            details: Details {
                ip: "10.0.0.5".to_string(),
                gateway: "gw.example.com".to_string(),
                gateway_ip: "203.0.113.9".to_string(),
                protocol: "ESP".to_string(),
                uptime: "01:02:03".to_string(),
            },
            gpa_active: true,
            error: None,
        }
    }

    #[test]
    fn maps_client_snapshot_and_config() {
        let config = config_with("gpclient");
        let mapped =
            EngineSnapshot::from_client_snapshot(&config, BackendPreference::Gpclient, &snapshot());

        assert_eq!(mapped.state, VpnState::Connected);
        assert_eq!(mapped.backend_label, "gpclient (openconnect)");
        assert_eq!(mapped.preference, BackendPreference::Gpclient);
        assert!(mapped.installed);
        assert_eq!(mapped.active_profile, "work");
        assert_eq!(mapped.portal, "vpn.example.com");
        assert_eq!(mapped.mode, ConnectMode::Gateway);
        assert_eq!(mapped.gateway, "gw.example.com");
        assert_eq!(mapped.client_os, ClientOs::Windows);
        assert_eq!(mapped.username, "alice");
        assert_eq!(mapped.details.ip, "10.0.0.5");
        assert_eq!(mapped.details.gateway, "gw.example.com");
        assert_eq!(mapped.details.gateway_ip, "203.0.113.9");
        assert_eq!(mapped.details.protocol, "ESP");
        assert_eq!(mapped.details.uptime, "01:02:03");
        assert!(mapped.gpa_active);
        assert_eq!(mapped.error, None);
    }

    #[test]
    fn maps_missing_backend_and_error_text() {
        let config = config_with("auto");
        let mut client_snapshot = snapshot();
        client_snapshot.backend = Backend::None;
        client_snapshot.installed = false;
        client_snapshot.status = "Not installed".to_string();
        client_snapshot.gpa_active = false;
        client_snapshot.error = Some("no usable backend".to_string());

        let mapped = EngineSnapshot::from_client_snapshot(
            &config,
            BackendPreference::Auto,
            &client_snapshot,
        );

        assert_eq!(mapped.state, VpnState::NoBackend);
        assert_eq!(mapped.backend_label, "none");
        assert!(!mapped.installed);
        assert_eq!(mapped.error.as_deref(), Some("no usable backend"));
    }

    #[test]
    fn config_only_snapshot_depends_on_detected_backend() {
        let config = config_with("official");

        let missing =
            EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::None);
        assert_eq!(missing.state, VpnState::NoBackend);
        assert!(!missing.installed);
        assert_eq!(missing.backend_label, "none");
        assert_eq!(missing.active_profile, "work");
        assert_eq!(missing.mode, ConnectMode::Gateway);

        let detected =
            EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::Official);
        assert_eq!(detected.state, VpnState::Unknown);
        assert!(detected.installed);
        assert_eq!(detected.backend_label, "official globalprotect CLI");
    }

    #[test]
    fn engine_exposes_and_replaces_config_without_commands() {
        let mut engine = Engine::new(config_with("gpclient"));
        assert_eq!(engine.preference(), BackendPreference::Gpclient);
        assert_eq!(engine.snapshot().active_profile, "work");
        assert_eq!(engine.snapshot().portal, "vpn.example.com");
        assert_eq!(engine.snapshot().mode, ConnectMode::Gateway);
        assert_eq!(engine.snapshot().gateway, "gw.example.com");
        assert_eq!(engine.snapshot().client_os, ClientOs::Windows);
        assert_eq!(engine.snapshot().username, "alice");
        assert_eq!(engine.snapshot().preference, BackendPreference::Gpclient);
        assert_eq!(engine.config().active_profile().unwrap().name, "work");

        let mut next = Config::default();
        next.add_profile("home".to_string(), "home.example.com".to_string())
            .unwrap();
        next.set_mode(ConnectMode::Portal);
        next.set_client_os(ClientOs::Linux);
        next.set_username("bob".to_string());
        next.set_backend("auto".to_string());

        engine.replace_config(next);

        let snapshot = engine.snapshot();
        assert_eq!(engine.preference(), BackendPreference::Auto);
        assert_eq!(engine.config().active_profile().unwrap().name, "home");
        assert_eq!(snapshot.active_profile, "home");
        assert_eq!(snapshot.portal, "home.example.com");
        assert_eq!(snapshot.mode, ConnectMode::Portal);
        assert_eq!(snapshot.gateway, "");
        assert_eq!(snapshot.client_os, ClientOs::Linux);
        assert_eq!(snapshot.username, "bob");
        assert_eq!(snapshot.preference, BackendPreference::Auto);
    }
}
