//! Read/write view of the TUI config for the GPUI shell.
//!
//! The Settings window only edits the connection fields of the active profile.
//! Saving goes through `Config::save`, the same atomic writer the TUI uses.
//! Passwords and session material are never stored here.

use gp_tui::client::BackendPreference;
use gp_tui::config::{normalize_server, ClientOs, Config, ConnectMode};

/// Owned snapshot of the active profile, refreshed after every successful
/// save or reload.
#[derive(Debug, Clone)]
pub struct ConfigView {
    /// The full config, kept so the GUI can build an engine from the same
    /// values the TUI would use.
    config: Config,
    pub profile: Option<String>,
    pub portal: String,
    pub gateway: String,
    pub username: String,
    pub backend: String,
    pub notice: Option<String>,
}

/// Connection fields as they appear in the Settings form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectionDraft {
    pub portal: String,
    pub username: String,
    pub gateway: String,
    pub mode: ConnectMode,
    pub client_os: ClientOs,
    pub backend: BackendPreference,
}

impl ConfigView {
    /// Load the same file the TUI loads, including its migration warning.
    pub fn load() -> Self {
        let (config, notice) = Config::load();
        Self::from_owned_config(config, notice)
    }

    fn from_owned_config(config: Config, notice: Option<String>) -> Self {
        let profile = config.active_profile();
        let portal = profile
            .map(|profile| profile.portal.clone())
            .unwrap_or_default();
        let gateway = profile
            .map(|profile| profile.gateway.clone())
            .unwrap_or_default();
        let backend = profile
            .map(|profile| profile.backend.clone())
            .unwrap_or_else(|| "auto".to_string());
        let profile_name = profile.map(|profile| profile.name.clone());
        let username = config.username().to_string();

        Self {
            config,
            profile: profile_name,
            portal,
            gateway,
            username,
            backend,
            notice,
        }
    }

    /// The full config behind this view. Used to build the status engine.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Connection fields of the active profile, ready for the Settings form.
    pub fn connection(&self) -> ConnectionDraft {
        ConnectionDraft {
            portal: self.portal.clone(),
            username: self.username.clone(),
            gateway: self.gateway.clone(),
            mode: self.config.mode(),
            client_os: self.config.client_os(),
            backend: BackendPreference::parse(&self.backend),
        }
    }

    /// Apply `draft` to a copy of the active profile and write it to disk.
    ///
    /// The in-memory snapshot only changes after a successful save, so a
    /// validation or I/O failure leaves both the form state and the file
    /// untouched. `notice` is preserved so the load warning stays visible.
    pub fn save_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        let mut next = self.config.clone();
        apply_connection(&mut next, draft)?;
        next.save()
            .map_err(|error| format!("Could not save config: {error}"))?;

        let notice = self.notice.clone();
        *self = Self::from_owned_config(next, notice);
        Ok(())
    }

    /// Re-read the TUI config, replacing any uncommitted form state.
    pub fn reload(&mut self) {
        *self = Self::load();
    }

    pub fn profile_display(&self) -> &str {
        self.profile.as_deref().unwrap_or("No profile")
    }
}

/// Validate and write one connection draft into `config`.
///
/// This mirrors the TUI's edit rules: portal and gateway are normalized with
/// `Config::normalize_server`, the username is trimmed, and an empty portal is
/// rejected because `Config::connect_target` cannot use it.
fn apply_connection(config: &mut Config, draft: &ConnectionDraft) -> Result<(), String> {
    let portal = normalize_server(&draft.portal);
    if portal.is_empty() {
        return Err("Portal cannot be empty. Enter a portal host before saving.".to_string());
    }

    config.set_portal(portal);
    config.set_gateway(normalize_server(&draft.gateway));
    config.set_username(draft.username.trim().to_string());
    config.set_mode(draft.mode);
    config.set_client_os(draft.client_os);
    config.set_backend(draft.backend.as_str().to_string());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_config() -> Config {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config
    }

    fn view(config: Config) -> ConfigView {
        ConfigView::from_owned_config(config, None)
    }

    fn draft(portal: &str) -> ConnectionDraft {
        ConnectionDraft {
            portal: portal.to_string(),
            username: " alice ".to_string(),
            gateway: " https://gw.example.com/ ".to_string(),
            mode: ConnectMode::Gateway,
            client_os: ClientOs::Windows,
            backend: BackendPreference::Gpclient,
        }
    }

    #[test]
    fn connection_view_reports_the_active_profile() {
        let mut config = profile_config();
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Mac);
        config.set_backend("gpclient".to_string());
        config.set_username("alice".to_string());

        let view = view(config);
        let draft = view.connection();

        assert_eq!(view.profile_display(), "work");
        assert_eq!(draft.portal, "vpn.example.com");
        assert_eq!(draft.username, "alice");
        assert_eq!(draft.gateway, "");
        assert_eq!(draft.mode, ConnectMode::Gateway);
        assert_eq!(draft.client_os, ClientOs::Mac);
        assert_eq!(draft.backend, BackendPreference::Gpclient);
    }

    #[test]
    fn apply_connection_normalizes_and_updates_only_the_active_profile() {
        let mut config = profile_config();
        config
            .add_profile("other".to_string(), "other.example.com".to_string())
            .unwrap();
        assert!(config.select_profile("work"));

        apply_connection(&mut config, &draft(" https://vpn.example.com/ ")).unwrap();

        let work = config.active_profile().unwrap();
        assert_eq!(work.portal, "vpn.example.com");
        assert_eq!(work.username, "alice");
        assert_eq!(work.gateway, "gw.example.com");
        assert_eq!(work.mode, ConnectMode::Gateway);
        assert_eq!(work.client_os, ClientOs::Windows);
        assert_eq!(work.backend, "gpclient");

        let other = config
            .profiles
            .iter()
            .find(|profile| profile.name == "other")
            .unwrap();
        assert_eq!(other.portal, "other.example.com");
        assert_eq!(other.mode, ConnectMode::Portal);
        assert_eq!(other.backend, "auto");
    }

    #[test]
    fn apply_connection_rejects_an_empty_portal_without_writing() {
        let mut config = profile_config();

        for portal in ["", "   ", "https://", "http:///"] {
            let error = apply_connection(&mut config, &draft(portal)).unwrap_err();
            assert!(error.contains("Portal cannot be empty"), "{error}");
            assert_eq!(config.portal(), "vpn.example.com");
            assert_eq!(config.gateway(), "");
            assert_eq!(config.mode(), ConnectMode::Portal);
        }
    }

    #[test]
    fn apply_connection_allows_an_empty_gateway() {
        let mut config = profile_config();
        let mut draft = draft("vpn.example.com");
        draft.gateway = " https:// ".to_string();

        apply_connection(&mut config, &draft).unwrap();

        assert_eq!(config.portal(), "vpn.example.com");
        assert_eq!(config.gateway(), "");
        assert_eq!(config.effective_gateway(None), "vpn.example.com");
    }

    #[test]
    fn invalid_save_does_not_replace_the_snapshot() {
        let mut view = view(profile_config());

        let error = view.save_connection(&draft("https://")).unwrap_err();

        assert!(error.contains("Portal cannot be empty"), "{error}");
        assert_eq!(view.portal, "vpn.example.com");
        assert_eq!(view.profile_display(), "work");
        assert_eq!(view.backend, "auto");
    }
}
