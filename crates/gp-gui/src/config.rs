//! Shared config store and read/write view for the GPUI shell.
//!
//! One [`ConfigStore`] entity is created at startup and handed to every window.
//! Settings edits the connection fields of the active profile, Servers creates,
//! renames, deletes and activates saved profiles; saving goes through
//! `Config::save`, the same atomic writer the TUI uses. Home observes the store
//! and pushes each new revision to its worker. Passwords and session material
//! are never stored here.

use std::sync::Arc;

use gp_tui::client::BackendPreference;
use gp_tui::config::{
    normalize_server, ClientOs, Config, ConnectMode, ConnectionOptions, KnownGateway,
    ManualConnection, OptionError, OptionField,
};
use gp_tui::options::{
    parse_optional_number, split_extra_args, DPD_RANGE, MTU_RANGE, RECONNECT_RANGE,
};
use gp_tui::session::SessionSettings;

/// Refusal shared by [`ConfigStore::delete_profile`] and the Servers window, so
/// the pre-check and the store cannot drift apart.
pub(crate) const LAST_PROFILE_ERROR: &str =
    "At least one server is required; add another server before deleting this one.";

/// Owned snapshot of the active profile, refreshed after every successful
/// save or reload.
#[derive(Debug, Clone)]
pub struct ConfigView {
    /// The full config, kept so the GUI can build an engine from the same
    /// values the TUI would use.
    config: Config,
    pub profile: Option<String>,
    pub no_profile: bool,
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
    pub options: OptionsDraft,
}

/// Per-profile gpclient options as typed in the Settings form. Numbers and the
/// extra arguments stay text until validation so invalid input is kept and
/// highlighted instead of silently dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OptionsDraft {
    pub hip: bool,
    pub hip_script: String,
    pub certificate: String,
    pub ssl_key: String,
    pub ignore_tls_errors: bool,
    pub client_version: String,
    pub mtu: String,
    pub dpd_interval: String,
    pub reconnect_timeout: String,
    pub no_dtls: bool,
    pub extra_args: String,
    pub selected_gateway: String,
}

fn number_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

impl OptionsDraft {
    pub fn from_options(options: &ConnectionOptions) -> Self {
        Self {
            hip: options.hip,
            hip_script: options.hip_script.clone(),
            certificate: options.certificate.clone(),
            ssl_key: options.ssl_key.clone(),
            ignore_tls_errors: options.ignore_tls_errors,
            client_version: options.client_version.clone(),
            mtu: number_text(options.mtu),
            dpd_interval: number_text(options.dpd_interval),
            reconnect_timeout: number_text(options.reconnect_timeout),
            no_dtls: options.no_dtls,
            extra_args: options.extra_args.join(" "),
            selected_gateway: options.selected_gateway.clone(),
        }
    }

    /// Parse the draft onto `base`, keeping fields the form does not edit
    /// (the remembered gateway list).
    pub fn to_options(&self, base: &ConnectionOptions) -> Result<ConnectionOptions, OptionError> {
        let options = ConnectionOptions {
            hip: self.hip,
            hip_script: self.hip_script.trim().to_string(),
            certificate: self.certificate.trim().to_string(),
            ssl_key: self.ssl_key.trim().to_string(),
            ignore_tls_errors: self.ignore_tls_errors,
            client_version: self.client_version.trim().to_string(),
            mtu: parse_optional_number(&self.mtu, MTU_RANGE, OptionField::Mtu, "MTU")?,
            dpd_interval: parse_optional_number(
                &self.dpd_interval,
                DPD_RANGE,
                OptionField::DpdInterval,
                "DPD interval",
            )?,
            reconnect_timeout: parse_optional_number(
                &self.reconnect_timeout,
                RECONNECT_RANGE,
                OptionField::ReconnectTimeout,
                "Reconnect timeout",
            )?,
            no_dtls: self.no_dtls,
            extra_args: split_extra_args(&self.extra_args),
            selected_gateway: self.selected_gateway.trim().to_string(),
            known_gateways: base.known_gateways.clone(),
        };
        options.validate()?;
        Ok(options)
    }
}

/// The field a connection validation error belongs to, so the Settings view can
/// focus and highlight it instead of only printing a footer message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionField {
    Portal,
    Gateway,
    Option(OptionField),
}

impl From<OptionError> for ConnectionValidationError {
    fn from(error: OptionError) -> Self {
        Self {
            field: ConnectionField::Option(error.field),
            message: error.message,
        }
    }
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
        let portal = normalize_server(&self.portal);
        let gateway = normalize_server(&self.gateway);
        match self.mode {
            ConnectMode::Portal if portal.is_empty() => Err(ConnectionValidationError {
                field: ConnectionField::Portal,
                message: "Portal cannot be empty. Enter a portal host before saving.".to_string(),
            }),
            ConnectMode::Gateway if gateway.is_empty() && portal.is_empty() => {
                Err(ConnectionValidationError {
                    field: ConnectionField::Gateway,
                    message: "Gateway cannot be empty. Enter a gateway host before saving."
                        .to_string(),
                })
            }
            _ => {
                self.options.to_options(&ConnectionOptions::default())?;
                Ok(())
            }
        }
    }

    /// [`Self::validate`] plus checks that configured certificate, key and HIP
    /// script files exist. Settings runs this before saving; Home edits only
    /// touch the address and skip the filesystem.
    pub fn validate_with_files(&self) -> Result<(), ConnectionValidationError> {
        self.validate()?;
        self.options
            .to_options(&ConnectionOptions::default())?
            .validate_with_files()?;
        Ok(())
    }
}

impl ConfigView {
    fn from_owned_config(config: Config, notice: Option<String>) -> Self {
        let profile_name = config.active_profile().map(|profile| profile.name.clone());
        let no_profile = config.is_no_profile();
        let portal = config.portal().to_string();
        let gateway = config.gateway().to_string();
        let username = config.username().to_string();
        let backend = config.backend().to_string();

        Self {
            config,
            profile: profile_name,
            no_profile,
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
            options: OptionsDraft::from_options(&self.config.options()),
        }
    }

    /// Gateways remembered for the current connection.
    pub fn known_gateways(&self) -> Vec<KnownGateway> {
        self.config.options().known_gateways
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
    /// Bumped when Settings clears credentials; Home forwards it to the engine.
    credential_clears: u64,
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
            credential_clears: 0,
            backend,
        }
    }

    pub fn credential_clears(&self) -> u64 {
        self.credential_clears
    }

    /// Ask Home's engine to drop its in-memory cookie too.
    pub fn request_credential_clear(&mut self) {
        self.credential_clears += 1;
    }

    /// Monotonic version of the in-memory config snapshot.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[allow(dead_code)]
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

    pub fn is_no_profile(&self) -> bool {
        self.view.no_profile
    }

    /// Gateways remembered for the current connection.
    pub fn known_gateways(&self) -> Vec<KnownGateway> {
        self.view.known_gateways()
    }

    /// Connection fields of the current connection, ready for the Settings
    /// form.
    pub fn connection(&self) -> ConnectionDraft {
        self.view.connection()
    }

    /// True when `draft` differs from the saved connection fields. Settings uses
    /// this to guard Back and Reload against silently discarding typed values.
    #[allow(dead_code)]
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
        self.commit(next)
    }

    /// Save direct Home edits without modifying any saved profile.
    ///
    /// If a saved profile is currently active, detach first by copying its
    /// connection settings into `manual` and switching to no-profile mode, then
    /// apply the draft to `manual`. The saved profile stays exactly as it was.
    pub fn save_home_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        draft.validate().map_err(|error| error.message)?;
        let mut next = self.view.config().clone();
        detach_to_no_profile(&mut next);
        write_connection(&mut next, draft);
        self.commit(next)
    }

    /// Change the direct Home connection mode without validating the address.
    ///
    /// This lets a fresh No profile switch between Portal and Gateway before a
    /// host is entered. Editing a saved profile detaches to No profile first,
    /// leaving the saved profile untouched.
    pub fn set_home_mode(&mut self, mode: ConnectMode) -> Result<(), String> {
        if self.view.config().mode() == mode {
            return Ok(());
        }
        let mut next = self.view.config().clone();
        detach_to_no_profile(&mut next);
        next.set_mode(mode);
        self.commit(next)
    }

    /// Explicitly switch to no-profile mode, keeping saved profiles intact.
    ///
    /// Seeds `manual` from the active saved profile only when it is absent;
    /// existing custom manual values are preserved. Already being in
    /// no-profile mode is a no-op with no write or revision bump.
    pub fn select_no_profile(&mut self) -> Result<(), String> {
        if self.view.config().is_no_profile() {
            return Ok(());
        }

        let mut next = self.view.config().clone();
        if next.manual.is_none() {
            if let Some(profile) = next.active_profile().cloned() {
                next.manual = Some(ManualConnection::from(&profile));
            }
        }
        next.no_profile = true;
        self.commit(next)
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
        self.commit(next)
    }

    /// Add a profile through the core `Config::add_profile` rules.
    ///
    /// The name is trimmed and must be non-empty and unique; the portal is
    /// optional and normalized like the TUI does. The new profile becomes
    /// active, matching the TUI's Servers page. Nothing is written and the
    /// revision stays unchanged when validation or the save fails.
    pub fn add_profile(&mut self, name: &str, portal: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.add_profile(name.trim().to_string(), normalize_server(portal))
            .map_err(profile_error)?;
        self.commit(next)
    }

    /// Rename a saved profile through the core `Config::rename_profile` rules.
    ///
    /// The new name is trimmed, must be non-empty and unique, and renaming the
    /// active profile updates the active name as well. Nothing is written and
    /// the revision stays unchanged when validation or the save fails.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.rename_profile(old, new).map_err(profile_error)?;
        self.commit(next)
    }

    /// Delete a saved profile, refusing the last remaining one.
    ///
    /// The core `Config::delete_profile` selects the first remaining profile
    /// when the deleted one was active. The in-memory snapshot and revision only
    /// change after a successful write.
    pub fn delete_profile(&mut self, name: &str) -> Result<(), String> {
        if self.view.config().profiles.len() <= 1 {
            return Err(LAST_PROFILE_ERROR.to_string());
        }

        let mut next = self.view.config().clone();
        if !next.delete_profile(name) {
            return Err(format!("Server '{name}' not found."));
        }
        self.commit(next)
    }

    /// Turn the ad-hoc "No profile" connection into a saved profile and make
    /// it active. Nothing changes when the name is invalid or the save fails.
    pub fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        if !self.view.config().is_no_profile() {
            return Err("Only the No profile connection can be saved as a new server.".to_string());
        }
        let mut next = self.view.config().clone();
        next.save_manual_as_profile(name).map_err(profile_error)?;
        self.commit(next)
    }

    /// Remember gateways the backend reported for the current connection.
    /// Writes (and bumps the revision) only when a new gateway was seen.
    pub fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> Result<bool, String> {
        if gateways.is_empty() {
            return Ok(false);
        }
        let mut next = self.view.config().clone();
        if !next.remember_gateways(gateways) {
            return Ok(false);
        }
        self.commit(next)?;
        Ok(true)
    }

    /// Persist the global session recovery preferences (`[session]`). An
    /// unchanged value is a no-op with no write or revision bump.
    pub fn save_session(&mut self, settings: SessionSettings) -> Result<(), String> {
        if self.view.config().session == settings {
            return Ok(());
        }
        let mut next = self.view.config().clone();
        next.session = settings;
        self.commit(next)
    }

    /// Re-read the TUI config from disk, replacing any uncommitted form state.
    pub fn reload(&mut self) {
        let (config, notice) = self.backend.load();
        self.view = ConfigView::from_owned_config(config, notice);
        self.revision += 1;
    }

    /// Persist a fully validated config and only then replace the snapshot.
    ///
    /// Every mutating wrapper goes through here so the revision, load notice and
    /// in-memory view follow the same rule: only a successful write is visible
    /// to observers.
    fn commit(&mut self, next: Config) -> Result<(), String> {
        self.backend.save(&next)?;

        let notice = self.view.notice.clone();
        self.view = ConfigView::from_owned_config(next, notice);
        self.revision += 1;
        Ok(())
    }
}

/// Validate and write one connection draft into `config`.
///
/// This mirrors the TUI's edit rules: portal and gateway are normalized with
/// `Config::normalize_server`, the username is trimmed, and an empty portal is
/// rejected because `Config::connect_target` cannot use it.
fn apply_connection(config: &mut Config, draft: &ConnectionDraft) -> Result<(), String> {
    draft.validate().map_err(|error| error.message)?;
    write_connection(config, draft);
    Ok(())
}

/// Copy the currently active saved profile into the No profile slot before a
/// Home edit, so the saved profile itself stays unchanged.
fn detach_to_no_profile(config: &mut Config) {
    if let Some(profile) = config.active_profile().cloned() {
        config.manual = Some(ManualConnection::from(&profile));
        config.no_profile = true;
    }
}

fn write_connection(config: &mut Config, draft: &ConnectionDraft) {
    config.set_portal(normalize_server(&draft.portal));
    config.set_gateway(normalize_server(&draft.gateway));
    config.set_username(draft.username.trim().to_string());
    config.set_mode(draft.mode);
    config.set_client_os(draft.client_os);
    config.set_backend(draft.backend.as_str().to_string());
    // `validate` already parsed the options; a failure here cannot happen for
    // a validated draft, so keep the stored options in that case.
    if let Ok(options) = draft.options.to_options(&config.options()) {
        config.set_options(options);
    }
}

/// Present a core profile validation error as a sentence in the GUI.
///
/// The core keeps its messages lowercase because the TUI composes them into
/// notices; the desktop form shows them standalone, so capitalize the first
/// character and add a final period without changing the meaning.
fn profile_error(error: String) -> String {
    let trimmed = error.trim();
    if trimmed.is_empty() {
        return "Could not update the server.".to_string();
    }

    let mut chars = trimmed.chars();
    let first = chars.next().expect("checked non-empty message");
    let mut message: String = first.to_uppercase().collect();
    message.push_str(chars.as_str());
    if !message.ends_with('.') {
        message.push('.');
    }
    message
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
            options: OptionsDraft::default(),
        }
    }

    #[derive(Default)]
    struct MemoryState {
        config: Config,
        notice: Option<String>,
        saves: usize,
        fail_saves: bool,
    }

    #[derive(Clone, Default)]
    struct MemoryBackend(Arc<Mutex<MemoryState>>);

    impl MemoryBackend {
        fn new(config: Config, notice: Option<String>) -> Self {
            Self(Arc::new(Mutex::new(MemoryState {
                config,
                notice,
                saves: 0,
                fail_saves: false,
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

        fn set_fail_saves(&self, fail: bool) {
            self.0.lock().unwrap().fail_saves = fail;
        }
    }

    impl ConfigBackend for MemoryBackend {
        fn load(&self) -> (Config, Option<String>) {
            let state = self.0.lock().unwrap();
            (state.config.clone(), state.notice.clone())
        }

        fn save(&self, config: &Config) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            if state.fail_saves {
                return Err("Could not save config: disk is full".to_string());
            }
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
    fn save_session_persists_only_real_changes() {
        let (mut store, backend) = store(profile_config());
        store.save_session(SessionSettings::default()).unwrap();
        assert_eq!(backend.saves(), 0);
        assert_eq!(store.revision(), 0);

        let enabled = SessionSettings {
            auto_reconnect: true,
            reconnect_on_network_change: true,
        };
        store.save_session(enabled).unwrap();
        assert_eq!(backend.saves(), 1);
        assert_eq!(store.revision(), 1);
        assert_eq!(store.config().session, enabled);
        assert_eq!(backend.config().session, enabled);

        backend.set_fail_saves(true);
        assert!(store.save_session(SessionSettings::default()).is_err());
        assert_eq!(store.config().session, enabled);
        assert_eq!(store.revision(), 1);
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
            let mut draft = draft(portal);
            draft.mode = ConnectMode::Portal;
            let error = apply_connection(&mut config, &draft).unwrap_err();
            assert!(error.contains("Portal cannot be empty"), "{error}");
            assert_eq!(config.portal(), "vpn.example.com");
            assert_eq!(config.gateway(), "");
            assert_eq!(config.mode(), ConnectMode::Portal);
        }
    }

    #[test]
    fn validate_reports_the_offending_field() {
        let mut portal_empty = draft("https://");
        portal_empty.mode = ConnectMode::Portal;
        let error = portal_empty.validate().unwrap_err();
        assert_eq!(error.field, ConnectionField::Portal);
        assert!(error.message.contains("Portal cannot be empty"));

        let mut gateway_empty = draft("https://");
        gateway_empty.gateway = "https://".to_string();
        let error = gateway_empty.validate().unwrap_err();
        assert_eq!(error.field, ConnectionField::Gateway);
        assert!(error.message.contains("Gateway cannot be empty"));

        draft("vpn.example.com").validate().unwrap();

        // Gateway-only No profile is valid when the gateway address is set.
        let mut gateway_only = draft("");
        gateway_only.mode = ConnectMode::Gateway;
        gateway_only.gateway = "gw.example.com".to_string();
        gateway_only.validate().unwrap();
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
    fn profile_options_save_through_the_draft_and_keep_known_gateways() {
        let mut config = profile_config();
        let gateway = KnownGateway {
            name: "East".to_string(),
            address: "gw1.example.com".to_string(),
        };
        config.remember_gateways(std::slice::from_ref(&gateway));
        let (mut store, backend) = store(config);

        let mut next = draft("vpn.example.com");
        next.options = OptionsDraft {
            hip: true,
            ignore_tls_errors: true,
            client_version: " 6.2.4-49 ".to_string(),
            mtu: "1400".to_string(),
            dpd_interval: "".to_string(),
            reconnect_timeout: "60".to_string(),
            no_dtls: true,
            extra_args: " --disable-ipv6   -v ".to_string(),
            selected_gateway: "gw1.example.com".to_string(),
            ..OptionsDraft::default()
        };
        store.save_connection(&next).unwrap();

        let saved = backend.config().options();
        assert!(saved.hip && saved.ignore_tls_errors && saved.no_dtls);
        assert_eq!(saved.client_version, "6.2.4-49");
        assert_eq!(saved.mtu, Some(1400));
        assert_eq!(saved.dpd_interval, None);
        assert_eq!(saved.reconnect_timeout, Some(60));
        assert_eq!(saved.extra_args, vec!["--disable-ipv6", "-v"]);
        assert_eq!(saved.selected_gateway, "gw1.example.com");
        assert_eq!(saved.known_gateways, vec![gateway]);

        // The reloaded draft is normalized, so the form is clean after a save.
        let reloaded = store.connection();
        assert_eq!(reloaded.options.extra_args, "--disable-ipv6 -v");
        assert_eq!(reloaded.options.mtu, "1400");
        assert!(!store.connection_is_dirty(&reloaded));
    }

    #[test]
    fn invalid_options_are_rejected_with_their_field_and_nothing_is_written() {
        let (mut store, backend) = store(profile_config());
        for (options, field) in [
            (
                OptionsDraft {
                    mtu: "big".to_string(),
                    ..OptionsDraft::default()
                },
                OptionField::Mtu,
            ),
            (
                OptionsDraft {
                    reconnect_timeout: "0".to_string(),
                    ..OptionsDraft::default()
                },
                OptionField::ReconnectTimeout,
            ),
            (
                OptionsDraft {
                    extra_args: "--no-dtls evil.example".to_string(),
                    ..OptionsDraft::default()
                },
                OptionField::ExtraArgs,
            ),
            (
                OptionsDraft {
                    certificate: "cert.pem".to_string(),
                    ..OptionsDraft::default()
                },
                OptionField::Certificate,
            ),
        ] {
            let mut next = draft("vpn.example.com");
            next.options = options;
            let error = next.validate().unwrap_err();
            assert_eq!(error.field, ConnectionField::Option(field));
            assert!(store.save_connection(&next).is_err());
        }
        assert_eq!(backend.saves(), 0);
        assert_eq!(store.revision(), 0);

        // File checks only run for the Settings save path.
        let mut next = draft("vpn.example.com");
        next.options.certificate = "/nonexistent/gp-tui/cert.pem".to_string();
        assert!(next.validate().is_ok());
        assert_eq!(
            next.validate_with_files().unwrap_err().field,
            ConnectionField::Option(OptionField::Certificate)
        );
    }

    #[test]
    fn save_manual_as_profile_creates_and_activates_a_profile() {
        let (mut store, backend) = store(Config::default());
        let mut manual = draft("vpn.example.com");
        manual.mode = ConnectMode::Portal;
        manual.options.no_dtls = true;
        store.save_connection(&manual).unwrap();
        assert!(store.is_no_profile());

        store.save_manual_as_profile("office").unwrap();
        assert!(!store.is_no_profile());
        assert_eq!(store.profile_display(), "office");
        let saved = backend.config();
        let profile = saved.active_profile().unwrap();
        assert_eq!(profile.portal, "vpn.example.com");
        assert!(profile.options.no_dtls);

        let revision = store.revision();
        assert!(store.save_manual_as_profile("other").is_err());
        assert_eq!(store.revision(), revision);
    }

    #[test]
    fn remember_gateways_writes_only_new_gateways() {
        let (mut store, backend) = store(profile_config());
        let gateways = vec![KnownGateway {
            name: "East".to_string(),
            address: "gw1.example.com".to_string(),
        }];
        assert_eq!(store.remember_gateways(&[]), Ok(false));
        assert_eq!(store.remember_gateways(&gateways), Ok(true));
        assert_eq!(store.remember_gateways(&gateways), Ok(false));
        assert_eq!(backend.saves(), 1);
        assert_eq!(store.known_gateways(), gateways);
    }

    #[test]
    fn invalid_save_keeps_the_snapshot_and_revision() {
        let (mut store, backend) = store(profile_config());
        let mut invalid = draft("https://");
        invalid.mode = ConnectMode::Portal;

        let error = store.save_connection(&invalid).unwrap_err();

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
    fn add_profile_normalizes_persists_and_activates_the_new_profile() {
        let (mut store, backend) = store(profile_config());

        store
            .add_profile(" lab ", " https://lab.example.com/ ")
            .unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.profile_display(), "lab");
        assert_eq!(store.connection().portal, "lab.example.com");
        assert_eq!(store.connection().backend, BackendPreference::Auto);

        let saved = backend.config();
        assert_eq!(saved.active, "lab");
        assert_eq!(saved.profiles.len(), 2);
        let added = saved.active_profile().unwrap();
        assert_eq!(added.name, "lab");
        assert_eq!(added.portal, "lab.example.com");
        assert_eq!(added.mode, ConnectMode::Portal);
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn add_profile_allows_an_empty_portal() {
        let (mut store, backend) = store(profile_config());

        store.add_profile("new", "").unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.profile_display(), "new");
        assert_eq!(store.connection().portal, "");
        assert_eq!(backend.config().active_profile().unwrap().portal, "");
    }

    #[test]
    fn add_profile_rejects_invalid_names_without_writing() {
        let (mut store, backend) = store(profile_config());

        for name in ["", "   "] {
            let error = store.add_profile(name, "vpn.example.com").unwrap_err();
            assert!(error.contains("Server name cannot be empty"), "{error}");
        }

        let error = store.add_profile(" work ", "vpn.example.com").unwrap_err();
        assert!(error.contains("already exists"), "{error}");

        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 1);
    }

    #[test]
    fn rename_profile_updates_the_active_name_and_persists_it() {
        let (mut store, backend) = store(profile_config());

        store.rename_profile("work", " office ").unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.profile_display(), "office");
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(backend.config().active, "office");
        assert_eq!(backend.config().profiles[0].name, "office");
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn rename_profile_rejects_invalid_names_without_writing() {
        let (mut store, backend) = store(profile_config());

        let error = store.rename_profile("work", "  ").unwrap_err();
        assert!(error.contains("Server name cannot be empty"), "{error}");

        let error = store.rename_profile("missing", "other").unwrap_err();
        assert!(error.contains("not found"), "{error}");

        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 1);
    }

    #[test]
    fn rename_profile_rejects_a_duplicate_name_without_writing() {
        let mut config = profile_config();
        config
            .add_profile("other".to_string(), "other.example.com".to_string())
            .unwrap();
        let (mut store, backend) = store(config);

        let error = store.rename_profile("work", "other").unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "other");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 2);
    }

    #[test]
    fn delete_profile_refuses_the_last_profile_without_writing() {
        let (mut store, backend) = store(profile_config());

        let error = store.delete_profile("work").unwrap_err();

        assert_eq!(error, LAST_PROFILE_ERROR);
        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 1);
    }

    #[test]
    fn delete_profile_removes_a_profile_and_selects_the_first_remaining() {
        let mut config = profile_config();
        config
            .add_profile("home".to_string(), "home.example.com".to_string())
            .unwrap();
        let (mut store, backend) = store(config);
        assert_eq!(store.profile_display(), "home");

        store.delete_profile("home").unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert_eq!(backend.config().active, "work");
        assert_eq!(backend.config().profiles.len(), 1);
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn delete_profile_rejects_an_unknown_name_without_writing() {
        let mut config = profile_config();
        config
            .add_profile("home".to_string(), "home.example.com".to_string())
            .unwrap();
        let (mut store, backend) = store(config);

        let error = store.delete_profile("missing").unwrap_err();

        assert!(error.contains("not found"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "home");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 2);
    }

    #[test]
    fn failed_profile_writes_keep_the_snapshot_and_revision() {
        let mut config = profile_config();
        config
            .add_profile("home".to_string(), "home.example.com".to_string())
            .unwrap();
        let (mut store, backend) = store(config);
        backend.set_fail_saves(true);

        for error in [
            store.add_profile("lab", "lab.example.com").unwrap_err(),
            store.rename_profile("work", "office").unwrap_err(),
            store.delete_profile("home").unwrap_err(),
        ] {
            assert!(error.contains("Could not save config"), "{error}");
        }

        assert_eq!(store.revision(), 0);
        assert_eq!(store.profile_display(), "home");
        assert_eq!(store.connection().portal, "home.example.com");
        assert_eq!(backend.saves(), 0);
        assert_eq!(backend.config().profiles.len(), 2);
        assert_eq!(backend.config().active, "home");
    }

    #[test]
    fn profile_errors_are_presented_as_sentences() {
        assert_eq!(
            profile_error("server name cannot be empty".to_string()),
            "Server name cannot be empty."
        );
        assert_eq!(
            profile_error("server 'work' already exists".to_string()),
            "Server 'work' already exists."
        );
        assert_eq!(
            profile_error("already punctuated.".to_string()),
            "Already punctuated."
        );
    }

    fn assert_profile_eq(actual: &gp_tui::config::Profile, expected: &gp_tui::config::Profile) {
        assert_eq!(actual.name, expected.name);
        assert_eq!(actual.portal, expected.portal);
        assert_eq!(actual.gateway, expected.gateway);
        assert_eq!(actual.mode, expected.mode);
        assert_eq!(actual.client_os, expected.client_os);
        assert_eq!(actual.username, expected.username);
        assert_eq!(actual.backend, expected.backend);
    }

    #[test]
    fn connection_view_reports_the_ad_hoc_connection_in_no_profile_mode() {
        let mut config = Config::default();
        config.set_portal("manual.example.com".to_string());
        config.set_gateway("manual-gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.set_username("alice".to_string());
        config.set_backend("gpclient".to_string());

        let view = view(config);
        let draft = view.connection();

        assert!(view.no_profile);
        assert!(view.profile.is_none());
        assert_eq!(view.profile_display(), "No profile");
        assert_eq!(draft.portal, "manual.example.com");
        assert_eq!(draft.username, "alice");
        assert_eq!(draft.gateway, "manual-gw.example.com");
        assert_eq!(draft.mode, ConnectMode::Gateway);
        assert_eq!(draft.client_os, ClientOs::Windows);
        assert_eq!(draft.backend, BackendPreference::Gpclient);
    }

    #[test]
    fn apply_connection_in_no_profile_mode_updates_manual_without_creating_profiles() {
        let mut config = Config::default();

        apply_connection(&mut config, &draft(" https://vpn.example.com/ ")).unwrap();

        assert!(config.is_no_profile());
        assert!(config.no_profile);
        assert!(config.profiles.is_empty());
        let manual = config.manual.as_ref().expect("manual connection created");
        assert_eq!(manual.portal, "vpn.example.com");
        assert_eq!(manual.gateway, "gw.example.com");
        assert_eq!(manual.username, "alice");
        assert_eq!(manual.mode, ConnectMode::Gateway);
        assert_eq!(manual.client_os, ClientOs::Windows);
        assert_eq!(manual.backend, "gpclient");
        assert_eq!(config.portal(), "vpn.example.com");
    }

    #[test]
    fn save_home_connection_detaches_from_the_active_profile_and_preserves_it() {
        let mut config = profile_config();
        config.set_gateway("old-gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Mac);
        config.set_username("old-user".to_string());
        config.set_backend("official".to_string());
        let profile_before = config.profiles[0].clone();
        let (mut store, backend) =
            store_with_notice(config, Some("migrated legacy settings".to_string()));

        let edit = ConnectionDraft {
            portal: " https://new.example.com/ ".to_string(),
            username: " new-user ".to_string(),
            gateway: " https://new-gw.example.com/ ".to_string(),
            mode: ConnectMode::Portal,
            client_os: ClientOs::Linux,
            backend: BackendPreference::Auto,
            options: Default::default(),
        };
        store.save_home_connection(&edit).unwrap();

        assert_eq!(store.revision(), 1);
        assert!(store.is_no_profile());
        assert_eq!(store.profile_display(), "No profile");
        assert!(store.view().no_profile);
        assert!(store.view().profile.is_none());
        assert_eq!(store.notice(), Some("migrated legacy settings"));
        let connection = store.connection();
        assert_eq!(connection.portal, "new.example.com");
        assert_eq!(connection.gateway, "new-gw.example.com");
        assert_eq!(connection.username, "new-user");
        assert_eq!(connection.mode, ConnectMode::Portal);
        assert_eq!(connection.client_os, ClientOs::Linux);
        assert_eq!(connection.backend, BackendPreference::Auto);

        let saved = backend.config();
        assert!(saved.no_profile);
        assert!(saved.is_no_profile());
        assert!(saved.active_profile().is_none());
        assert_eq!(saved.profiles.len(), 1);
        assert_profile_eq(&saved.profiles[0], &profile_before);
        let manual = saved.manual.expect("manual connection persisted");
        assert_eq!(manual.portal, "new.example.com");
        assert_eq!(manual.gateway, "new-gw.example.com");
        assert_eq!(manual.username, "new-user");
        assert_eq!(manual.mode, ConnectMode::Portal);
        assert_eq!(manual.client_os, ClientOs::Linux);
        assert_eq!(manual.backend, "auto");
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn subsequent_home_edits_update_manual_without_touching_saved_profiles() {
        let (mut store, backend) = store(profile_config());
        let profile_before = backend.config().profiles[0].clone();

        store
            .save_home_connection(&draft("first.example.com"))
            .unwrap();
        let mut second = ConnectionDraft {
            portal: " second.example.com ".to_string(),
            username: " bob ".to_string(),
            gateway: String::new(),
            mode: ConnectMode::Portal,
            client_os: ClientOs::Mac,
            backend: BackendPreference::Official,
            options: Default::default(),
        };
        store.save_home_connection(&second).unwrap();

        second.portal = "second.example.com".to_string();
        second.username = "bob".to_string();
        assert_eq!(store.revision(), 2);
        assert!(store.is_no_profile());
        assert_eq!(store.profile_display(), "No profile");
        assert_eq!(store.connection(), second);

        let saved = backend.config();
        assert_eq!(saved.profiles.len(), 1);
        assert_profile_eq(&saved.profiles[0], &profile_before);
        assert!(saved.no_profile);
        let manual = saved.manual.expect("manual connection persisted");
        assert_eq!(manual.portal, "second.example.com");
        assert_eq!(manual.username, "bob");
        assert_eq!(manual.gateway, "");
        assert_eq!(manual.mode, ConnectMode::Portal);
        assert_eq!(manual.client_os, ClientOs::Mac);
        assert_eq!(manual.backend, "official");
        assert_eq!(backend.saves(), 2);
    }

    #[test]
    fn select_no_profile_seeds_manual_only_when_absent_and_is_idempotent() {
        let mut config = profile_config();
        config.set_gateway("gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Mac);
        config.set_username("old-user".to_string());
        config.set_backend("gpclient".to_string());
        let profile_before = config.profiles[0].clone();
        let (mut store, backend) = store(config);

        store.select_no_profile().unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(backend.saves(), 1);
        assert!(store.is_no_profile());
        assert_eq!(store.profile_display(), "No profile");
        let connection = store.connection();
        assert_eq!(connection.portal, "vpn.example.com");
        assert_eq!(connection.gateway, "gw.example.com");
        assert_eq!(connection.username, "old-user");
        assert_eq!(connection.mode, ConnectMode::Gateway);
        assert_eq!(connection.client_os, ClientOs::Mac);
        assert_eq!(connection.backend, BackendPreference::Gpclient);

        let saved = backend.config();
        assert!(saved.no_profile);
        assert!(saved.active_profile().is_none());
        assert_eq!(saved.profiles.len(), 1);
        assert_profile_eq(&saved.profiles[0], &profile_before);
        assert_eq!(saved.manual, Some(ManualConnection::from(&profile_before)));

        store.select_no_profile().unwrap();
        assert_eq!(store.revision(), 1);
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn select_no_profile_preserves_existing_manual_values() {
        let mut config = profile_config();
        let profile_before = config.profiles[0].clone();
        let custom = ManualConnection {
            portal: "manual.example.com".to_string(),
            gateway: "manual-gw.example.com".to_string(),
            mode: ConnectMode::Gateway,
            client_os: ClientOs::Windows,
            username: "manual-user".to_string(),
            backend: "gpclient".to_string(),
            ..ManualConnection::default()
        };
        config.manual = Some(custom.clone());
        let (mut store, backend) = store(config);

        store.select_no_profile().unwrap();

        assert_eq!(store.revision(), 1);
        assert_eq!(backend.saves(), 1);
        assert!(store.is_no_profile());
        let connection = store.connection();
        assert_eq!(connection.portal, "manual.example.com");
        assert_eq!(connection.gateway, "manual-gw.example.com");
        assert_eq!(connection.username, "manual-user");
        assert_eq!(connection.mode, ConnectMode::Gateway);
        assert_eq!(connection.client_os, ClientOs::Windows);
        assert_eq!(connection.backend, BackendPreference::Gpclient);
        let saved = backend.config();
        assert_eq!(saved.manual, Some(custom));
        assert_profile_eq(&saved.profiles[0], &profile_before);
    }

    #[test]
    fn selecting_a_saved_profile_restores_it_and_no_profile_restores_manual() {
        let mut config = profile_config();
        config.set_gateway("work-gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Mac);
        config.set_username("work-user".to_string());
        config.set_backend("official".to_string());
        let profile_before = config.profiles[0].clone();
        let (mut store, backend) = store(config);

        let edit = ConnectionDraft {
            portal: "manual.example.com".to_string(),
            username: "manual-user".to_string(),
            gateway: String::new(),
            mode: ConnectMode::Portal,
            client_os: ClientOs::Linux,
            backend: BackendPreference::Gpclient,
            options: Default::default(),
        };
        store.save_home_connection(&edit).unwrap();
        assert_eq!(store.revision(), 1);
        assert!(store.is_no_profile());

        store.select_profile("work").unwrap();
        assert_eq!(store.revision(), 2);
        assert!(!store.is_no_profile());
        assert_eq!(store.profile_display(), "work");
        let profile_connection = store.connection();
        assert_eq!(profile_connection.portal, "vpn.example.com");
        assert_eq!(profile_connection.gateway, "work-gw.example.com");
        assert_eq!(profile_connection.username, "work-user");
        assert_eq!(profile_connection.mode, ConnectMode::Gateway);
        assert_eq!(profile_connection.client_os, ClientOs::Mac);
        assert_eq!(profile_connection.backend, BackendPreference::Official);
        let saved = backend.config();
        assert!(!saved.no_profile);
        assert_eq!(saved.active, "work");
        assert_profile_eq(&saved.profiles[0], &profile_before);
        let manual = saved.manual.clone().expect("manual values preserved");
        assert_eq!(manual.portal, "manual.example.com");
        assert_eq!(manual.username, "manual-user");

        store.select_no_profile().unwrap();
        assert_eq!(store.revision(), 3);
        assert!(store.is_no_profile());
        assert_eq!(store.profile_display(), "No profile");
        let manual_connection = store.connection();
        assert_eq!(manual_connection.portal, "manual.example.com");
        assert_eq!(manual_connection.gateway, "");
        assert_eq!(manual_connection.username, "manual-user");
        assert_eq!(manual_connection.mode, ConnectMode::Portal);
        assert_eq!(manual_connection.client_os, ClientOs::Linux);
        assert_eq!(manual_connection.backend, BackendPreference::Gpclient);
        let saved = backend.config();
        assert!(saved.no_profile);
        assert_eq!(saved.manual, Some(manual));
        assert_profile_eq(&saved.profiles[0], &profile_before);
    }

    #[test]
    fn save_connection_edits_manual_in_no_profile_mode() {
        let (mut store, backend) = store(Config::default());

        store
            .save_connection(&draft(" https://manual.example.com/ "))
            .unwrap();

        assert_eq!(store.revision(), 1);
        assert!(store.is_no_profile());
        assert_eq!(store.profile_display(), "No profile");
        let connection = store.connection();
        assert_eq!(connection.portal, "manual.example.com");
        assert_eq!(connection.gateway, "gw.example.com");
        assert_eq!(connection.username, "alice");
        assert_eq!(connection.mode, ConnectMode::Gateway);
        assert_eq!(connection.client_os, ClientOs::Windows);
        assert_eq!(connection.backend, BackendPreference::Gpclient);

        let saved = backend.config();
        assert!(saved.no_profile);
        assert!(saved.profiles.is_empty());
        let manual = saved.manual.expect("manual connection persisted");
        assert_eq!(manual.portal, "manual.example.com");
        assert_eq!(manual.gateway, "gw.example.com");
        assert_eq!(manual.username, "alice");
        assert_eq!(manual.mode, ConnectMode::Gateway);
        assert_eq!(manual.client_os, ClientOs::Windows);
        assert_eq!(manual.backend, "gpclient");
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn no_profile_validation_and_failed_saves_leave_state_untouched() {
        let (mut store, backend) = store(Config::default());
        store
            .save_connection(&draft("initial.example.com"))
            .unwrap();
        let connection_before = store.connection();
        let config_before = backend.config();

        let mut invalid_portal = draft("https://");
        invalid_portal.mode = ConnectMode::Portal;
        let error = store.save_connection(&invalid_portal).unwrap_err();
        assert!(error.contains("Portal cannot be empty"), "{error}");
        assert_eq!(store.revision(), 1);
        assert_eq!(backend.saves(), 1);
        assert_eq!(store.connection(), connection_before);
        assert_eq!(backend.config().manual, config_before.manual);
        assert!(store.is_no_profile());

        backend.set_fail_saves(true);
        let error = store
            .save_connection(&draft("changed.example.com"))
            .unwrap_err();
        assert!(error.contains("Could not save config"), "{error}");
        assert_eq!(store.revision(), 1);
        assert_eq!(backend.saves(), 1);
        assert_eq!(store.connection(), connection_before);
        assert_eq!(backend.config().manual, config_before.manual);
        assert!(store.is_no_profile());
    }

    #[test]
    fn home_connection_validation_and_failed_saves_keep_the_saved_profile() {
        let (mut store, backend) = store(profile_config());
        let config_before = backend.config();

        let mut invalid = draft("https://");
        invalid.gateway = "https://".to_string();
        let error = store.save_home_connection(&invalid).unwrap_err();
        assert!(error.contains("Gateway cannot be empty"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(backend.saves(), 0);
        assert!(!store.is_no_profile());
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");

        backend.set_fail_saves(true);
        let error = store
            .save_home_connection(&draft("changed.example.com"))
            .unwrap_err();
        assert!(error.contains("Could not save config"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(backend.saves(), 0);
        assert!(!store.is_no_profile());
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");
        let config_after = backend.config();
        assert!(!config_after.no_profile);
        assert!(config_after.manual.is_none());
        assert_eq!(config_after.manual, config_before.manual);
        assert_eq!(config_after.profiles.len(), 1);
        assert_profile_eq(&config_after.profiles[0], &config_before.profiles[0]);
    }

    #[test]
    fn failed_select_no_profile_leaves_the_active_profile_untouched() {
        let (mut store, backend) = store(profile_config());
        backend.set_fail_saves(true);

        let error = store.select_no_profile().unwrap_err();

        assert!(error.contains("Could not save config"), "{error}");
        assert_eq!(store.revision(), 0);
        assert_eq!(backend.saves(), 0);
        assert!(!store.is_no_profile());
        assert_eq!(store.profile_display(), "work");
        assert_eq!(store.connection().portal, "vpn.example.com");
        assert!(!backend.config().no_profile);
        assert!(backend.config().manual.is_none());
    }

    #[test]
    fn no_profile_manual_survives_reloading_from_the_backend() {
        let backend = MemoryBackend::new(Config::default(), None);
        let mut store = ConfigStore::with_backend(Arc::new(backend.clone()));

        store
            .save_home_connection(&draft("manual.example.com"))
            .unwrap();
        let expected = store.connection();

        let reloaded = ConfigStore::with_backend(Arc::new(backend.clone()));
        assert!(reloaded.is_no_profile());
        assert_eq!(reloaded.profile_display(), "No profile");
        assert_eq!(reloaded.connection(), expected);
        assert!(backend.config().no_profile);
        assert!(backend.config().profiles.is_empty());
        assert_eq!(backend.saves(), 1);
    }

    #[test]
    fn set_home_mode_detaches_a_saved_profile_without_validation() {
        let mut config = profile_config();
        config.set_mode(ConnectMode::Portal);
        let profile_before = config.profiles[0].clone();
        let (mut store, backend) = store(config);

        store.set_home_mode(ConnectMode::Gateway).unwrap();

        assert_eq!(store.revision(), 1);
        assert!(store.is_no_profile());
        assert_eq!(store.connection().mode, ConnectMode::Gateway);
        let saved = backend.config();
        assert!(saved.no_profile);
        assert_profile_eq(&saved.profiles[0], &profile_before);
        assert_eq!(saved.manual.unwrap().mode, ConnectMode::Gateway);

        // Selecting the already-current mode is a no-op and does not detach.
        let (mut store, backend) = store_with_notice(profile_config(), None);
        store.set_home_mode(ConnectMode::Portal).unwrap();
        assert_eq!(store.revision(), 0);
        assert!(!store.is_no_profile());
        assert_eq!(backend.saves(), 0);
    }

    #[test]
    fn settings_can_save_a_gateway_only_connection_without_a_portal() {
        let (mut store, backend) = store(Config::default());
        let mut draft = ConnectionDraft {
            portal: String::new(),
            username: "alice".to_string(),
            gateway: " https://gw.example.com/ ".to_string(),
            mode: ConnectMode::Gateway,
            client_os: ClientOs::Windows,
            backend: BackendPreference::Gpclient,
            options: Default::default(),
        };

        store.save_connection(&draft).unwrap();
        assert_eq!(store.connection().gateway, "gw.example.com");
        assert_eq!(store.connection().username, "alice");
        assert_eq!(backend.saves(), 1);

        draft.username = "bob".to_string();
        store.save_connection(&draft).unwrap();
        assert_eq!(store.connection().username, "bob");
        assert_eq!(store.connection().gateway, "gw.example.com");
        assert_eq!(backend.saves(), 2);
    }

    #[test]
    fn fresh_gateway_connection_can_switch_mode_and_enter_gateway_only_address() {
        let (mut store, backend) = store(Config::default());

        store.set_home_mode(ConnectMode::Gateway).unwrap();
        assert!(store.is_no_profile());
        assert_eq!(store.connection().mode, ConnectMode::Gateway);
        assert!(store.connection().portal.is_empty());

        let mut entry = store.connection();
        entry.gateway = " https://gw.example.com/ ".to_string();
        store.save_home_connection(&entry).unwrap();

        assert_eq!(store.connection().gateway, "gw.example.com");
        assert!(store.connection().portal.is_empty());
        assert_eq!(backend.config().manual.unwrap().gateway, "gw.example.com");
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
