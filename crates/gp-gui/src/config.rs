//! Shared config store and read/write view for the GPUI shell.
//!
//! One [`ConfigStore`] entity is created at startup and handed to every window.
//! Settings edits the connection fields of the active profile and Servers makes
//! another saved profile active; saving goes through `Config::save`, the same
//! atomic writer the TUI uses. Home observes the store and pushes each new
//! revision to its worker. Passwords and session material are never stored here.

use std::sync::Arc;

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

/// The field a connection validation error belongs to, so the Settings view can
/// focus and highlight it instead of only printing a footer message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionField {
    Portal,
}

/// A rejected connection draft with the field that caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectionValidationError {
    pub field: ConnectionField,
    pub message: String,
}

impl ConnectionDraft {
    /// Validate the same rules [`ConfigStore::save_connection`] applies, before
    /// touching the file or the in-memory snapshot.
    pub fn validate(&self) -> Result<(), ConnectionValidationError> {
        if normalize_server(&self.portal).is_empty() {
            return Err(ConnectionValidationError {
                field: ConnectionField::Portal,
                message: "Portal cannot be empty. Enter a portal host before saving.".to_string(),
            });
        }
        Ok(())
    }
}

impl ConfigView {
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

    /// Load warning from the last read, if any. Kept on successful saves so a
    /// migration notice stays visible until the next reload.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn profile_display(&self) -> &str {
        self.profile.as_deref().unwrap_or("No profile")
    }
}

/// Persistence seam so the store can be tested without touching the real
/// `config.toml`.
trait ConfigBackend: Send + Sync {
    fn load(&self) -> (Config, Option<String>);
    fn save(&self, config: &Config) -> Result<(), String>;
}

struct DiskConfig;

impl ConfigBackend for DiskConfig {
    fn load(&self) -> (Config, Option<String>) {
        Config::load()
    }

    fn save(&self, config: &Config) -> Result<(), String> {
        config
            .save()
            .map_err(|error| format!("Could not save config: {error}"))
    }
}

/// The single config owner shared by Home and Settings.
///
/// It holds the loaded [`Config`], its load notice and a monotonic revision.
/// The revision changes only when the snapshot changes (after a successful save
/// or a reload), so observers can skip notifications that did not touch config.
pub struct ConfigStore {
    view: ConfigView,
    revision: u64,
    backend: Arc<dyn ConfigBackend>,
}

impl ConfigStore {
    /// Load the same file the TUI loads, including its migration warning.
    pub fn load() -> Self {
        Self::with_backend(Arc::new(DiskConfig))
    }

    fn with_backend(backend: Arc<dyn ConfigBackend>) -> Self {
        let (config, notice) = backend.load();
        Self {
            view: ConfigView::from_owned_config(config, notice),
            revision: 0,
            backend,
        }
    }

    /// Monotonic version of the in-memory config snapshot.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn view(&self) -> &ConfigView {
        &self.view
    }

    /// The full config behind the shared snapshot.
    pub fn config(&self) -> &Config {
        self.view.config()
    }

    pub fn notice(&self) -> Option<&str> {
        self.view.notice()
    }

    pub fn profile_display(&self) -> &str {
        self.view.profile_display()
    }

    /// Connection fields of the active profile, ready for the Settings form.
    pub fn connection(&self) -> ConnectionDraft {
        self.view.connection()
    }

    /// True when `draft` differs from the saved connection fields. Settings uses
    /// this to guard Back and Reload against silently discarding typed values.
    pub fn connection_is_dirty(&self, draft: &ConnectionDraft) -> bool {
        self.connection() != *draft
    }

    /// Apply `draft` to a copy of the active profile and write it to disk.
    ///
    /// The in-memory snapshot and revision only change after a successful save,
    /// so a validation or I/O failure leaves both the form state and the file
    /// untouched. The load notice is preserved so a warning stays visible.
    pub fn save_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        let mut next = self.view.config().clone();
        apply_connection(&mut next, draft)?;
        self.backend.save(&next)?;

        let notice = self.view.notice.clone();
        self.view = ConfigView::from_owned_config(next, notice);
        self.revision += 1;
        Ok(())
    }

    /// Make an already saved profile the active one and persist the choice.
    ///
    /// The name must match a saved profile exactly; an unknown name is rejected
    /// before anything is written. Like [`Self::save_connection`], the snapshot
    /// and revision change only after `Config::save` succeeds, so a failed write
    /// leaves both the file and the in-memory view untouched.
    pub fn select_profile(&mut self, name: &str) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Server name cannot be empty.".to_string());
        }

        let mut next = self.view.config().clone();
        if !next.select_profile(name) {
            return Err(format!("Server '{name}' not found."));
        }
        self.backend.save(&next)?;

        let notice = self.view.notice.clone();
        self.view = ConfigView::from_owned_config(next, notice);
        self.revision += 1;
        Ok(())
    }

    /// Re-read the TUI config from disk, replacing any uncommitted form state.
    pub fn reload(&mut self) {
        let (config, notice) = self.backend.load();
        self.view = ConfigView::from_owned_config(config, notice);
        self.revision += 1;
    }
}

/// Validate and write one connection draft into `config`.
///
/// This mirrors the TUI's edit rules: portal and gateway are normalized with
/// `Config::normalize_server`, the username is trimmed, and an empty portal is
/// rejected because `Config::connect_target` cannot use it.
fn apply_connection(config: &mut Config, draft: &ConnectionDraft) -> Result<(), String> {
    draft.validate().map_err(|error| error.message)?;

    config.set_portal(normalize_server(&draft.portal));
    config.set_gateway(normalize_server(&draft.gateway));
    config.set_username(draft.username.trim().to_string());
    config.set_mode(draft.mode);
    config.set_client_os(draft.client_os);
    config.set_backend(draft.backend.as_str().to_string());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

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

    #[derive(Default)]
    struct MemoryState {
        config: Config,
        notice: Option<String>,
        saves: usize,
    }

    #[derive(Clone, Default)]
    struct MemoryBackend(Arc<Mutex<MemoryState>>);

    impl MemoryBackend {
        fn new(config: Config, notice: Option<String>) -> Self {
            Self(Arc::new(Mutex::new(MemoryState {
                config,
                notice,
                saves: 0,
            })))
        }

        fn config(&self) -> Config {
            self.0.lock().unwrap().config.clone()
        }

        fn saves(&self) -> usize {
            self.0.lock().unwrap().saves
        }

        fn set_config(&self, config: Config) {
            self.0.lock().unwrap().config = config;
        }

        fn set_notice(&self, notice: Option<String>) {
            self.0.lock().unwrap().notice = notice;
        }
    }

    impl ConfigBackend for MemoryBackend {
        fn load(&self) -> (Config, Option<String>) {
            let state = self.0.lock().unwrap();
            (state.config.clone(), state.notice.clone())
        }

        fn save(&self, config: &Config) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            state.config = config.clone();
            state.saves += 1;
            Ok(())
        }
    }

    fn store(config: Config) -> (ConfigStore, MemoryBackend) {
        store_with_notice(config, None)
    }

    fn store_with_notice(config: Config, notice: Option<String>) -> (ConfigStore, MemoryBackend) {
        let backend = MemoryBackend::new(config, notice);
        let store = ConfigStore::with_backend(Arc::new(backend.clone()));
        (store, backend)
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
    fn validate_reports_the_offending_field() {
        let error = draft("https://").validate().unwrap_err();
        assert_eq!(error.field, ConnectionField::Portal);
        assert!(error.message.contains("Portal cannot be empty"));

        draft("vpn.example.com").validate().unwrap();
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
    fn save_persists_the_draft_and_bumps_the_revision() {
        let (mut store, backend) = store_with_notice(
            profile_config(),
            Some("migrated legacy settings".to_string()),
        );

        store
            .save_connection(&draft(" https://vpn.example.com/ "))
            .unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(store.connection().username, "alice");
        assert_eq!(store.connection().gateway, "gw.example.com");
        assert_eq!(store.connection().backend, BackendPreference::Gpclient);
        // The load warning stays visible until the next reload.
        assert_eq!(store.notice(), Some("migrated legacy settings"));

        let saved = backend.config();
        let profile = saved.active_profile().unwrap();
        assert_eq!(profile.portal, "vpn.example.com");
        assert_eq!(profile.gateway, "gw.example.com");
        assert_eq!(profile.username, "alice");
        assert_eq!(profile.mode, ConnectMode::Gateway);
        assert_eq!(profile.client_os, ClientOs::Windows);
        assert_eq!(profile.backend, "gpclient");
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn invalid_save_keeps_the_snapshot_and_revision() {
        let (mut store, backend) = store(profile_config());

        let error = store.save_connection(&draft("https://")).unwrap_err();

        assert!(error.contains("Portal cannot be empty"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().backend, BackendPreference::Auto);
        assert_eq!(backend.saves(), 0);
    }

    #[test]
    fn dirty_state_tracks_the_saved_connection_fields() {
        let (mut store, _backend) = store(profile_config());
        let saved = store.connection();
        assert!(!store.connection_is_dirty(&saved));

        let mut edited = saved.clone();
        edited.portal = "other.example.com".to_string();
        assert!(store.connection_is_dirty(&edited));

        let mut mode_only = saved.clone();
        mode_only.mode = ConnectMode::Gateway;
        assert!(store.connection_is_dirty(&mode_only));

        store.save_connection(&edited).unwrap();
        let normalized = store.connection();
        assert!(!store.connection_is_dirty(&normalized));
        assert!(!store.connection_is_dirty(&edited));
    }

    #[test]
    fn select_profile_activates_and_persists_a_saved_profile() {
        let mut config = profile_config();
        config
            .add_profile("other".to_string(), "other.example.com".to_string())
            .unwrap();
        assert_eq!(config.active, "other");
        let (mut store, backend) = store(config);

        store.select_profile("work").unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(backend.config().active, "work");
        assert_eq!(backend.saves(), 1);
        let active = backend.config().active_profile().cloned().unwrap();
        assert_eq!(active.portal, "vpn.example.com");
    }

    #[test]
    fn select_profile_rejects_an_unknown_name_without_writing() {
        let (mut store, backend) = store(profile_config());

        let error = store.select_profile("missing").unwrap_err();

        assert!(error.contains("not found"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().active, "work");
    }

    #[test]
    fn select_profile_bumps_the_revision_on_every_successful_switch() {
        let mut config = profile_config();
        config
            .add_profile("other".to_string(), "other.example.com".to_string())
            .unwrap();
        let (mut store, backend) = store(config);

        store.select_profile("work").unwrap();
        assert_eq!(store.revision(), 1);
        store.select_profile("other").unwrap();

        assert_eq!(store.revision(), 2);
        assert_eq!(store.profile_display(), "other");
        assert_eq!(store.connection().portal, "other.example.com");
        assert_eq!(backend.config().active, "other");
        assert_eq!(backend.saves(), 2);
    }

    #[test]
    fn reload_replaces_the_snapshot_and_bumps_the_revision() {
        let (mut store, backend) = store(profile_config());
        let mut external = profile_config();
        external.set_portal("new.example.com".to_string());
        external.set_backend("gpclient".to_string());
        backend.set_config(external);
        backend.set_notice(Some("reloaded from disk".to_string()));

        store.reload();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.connection().portal, "new.example.com");
        assert_eq!(store.connection().backend, BackendPreference::Gpclient);
        assert_eq!(store.notice(), Some("reloaded from disk"));

        backend.set_notice(None);
        store.reload();

        assert_eq!(store.revision(), 2);
        assert_eq!(store.notice(), None);
    }
}
