//! Read-only view of the TUI config for the GPUI shell.
//!
//! This wave only displays what the TUI already stores. Nothing in this module
//! writes the config or starts a connection.

use gp_tui::client::BackendPreference;
use gp_tui::config::{Config, ConnectMode};

/// Owned snapshot of the active profile, taken once when the app starts.
#[derive(Debug, Clone)]
pub struct ConfigView {
    /// The full config, kept so the GUI can build an engine from the same
    /// values the TUI would use.
    config: Config,
    pub profile: Option<String>,
    pub portal: String,
    pub gateway: String,
    pub mode: &'static str,
    pub client_os: &'static str,
    pub username: String,
    pub backend: String,
    pub backend_label: String,
    pub notice: Option<String>,
}

impl ConfigView {
    /// Load the same file the TUI loads, including its migration warning.
    pub fn load() -> Self {
        let (config, notice) = Config::load();
        Self::from_owned_config(config, notice)
    }

    fn from_owned_config(config: Config, notice: Option<String>) -> Self {
        let profile = config.active_profile();
        let mode = profile.map(|profile| profile.mode).unwrap_or_default();
        let portal = profile
            .map(|profile| profile.portal.clone())
            .unwrap_or_default();
        let gateway = profile
            .map(|profile| profile.gateway.clone())
            .unwrap_or_default();
        let backend = profile
            .map(|profile| profile.backend.clone())
            .unwrap_or_else(|| "auto".to_string());
        let preference = BackendPreference::parse(&backend);
        let profile_name = profile.map(|profile| profile.name.clone());
        let client_os = config.client_os().as_arg();
        let username = config.username().to_string();

        Self {
            config,
            profile: profile_name,
            portal,
            gateway,
            mode: match mode {
                ConnectMode::Portal => "Portal",
                ConnectMode::Gateway => "Gateway",
            },
            client_os,
            username,
            backend_label: preference.label().to_string(),
            backend,
            notice,
        }
    }

    /// The full config behind this view. Used to build the status engine.
    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn profile_display(&self) -> &str {
        self.profile.as_deref().unwrap_or("No profile")
    }

    pub fn portal_display(&self) -> &str {
        display_or(&self.portal, "Not configured")
    }

    pub fn gateway_display(&self) -> &str {
        display_or(&self.gateway, "(portal host)")
    }

    pub fn username_display(&self) -> &str {
        display_or(&self.username, "(not set)")
    }

    /// Preference plus the friendly label when the TUI maps one explicitly.
    pub fn backend_display(&self) -> String {
        match (self.backend.as_str(), self.backend_label.as_str()) {
            ("official", "official only") | ("gpclient", "gpclient only") => {
                format!("{} · {}", self.backend, self.backend_label)
            }
            _ => self.backend.clone(),
        }
    }
}

fn display_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.trim().is_empty() {
        fallback
    } else {
        value
    }
}
