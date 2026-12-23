use std::sync::Arc;

use portalis_core::backend_api::BackendPreference;
use portalis_core::config::{
    normalize_server, Config, ConnectMode, KnownGateway, ManualConnection, Profile,
};
#[cfg(test)]
use portalis_core::config::{AuthBrowser, AuthMethod, ClientOs, CscMode, OptionField};
use portalis_core::organisations::Organisation;
use portalis_core::session::SessionSettings;

mod drafts;
use drafts::connection_from_profile;
pub(crate) use drafts::{ConnectionDraft, ConnectionField, OptionsDraft};

pub(crate) const LAST_SERVER_ERROR: &str = "Add another server before deleting the last one.";

#[derive(Debug, Clone)]
struct ConfigView {
    config: Config,
    profile: Option<String>,
    no_profile: bool,
    portal: String,
    gateway: String,
    username: String,
    backend: String,
    notice: Option<String>,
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

    fn config(&self) -> &Config {
        &self.config
    }

    fn connection(&self) -> ConnectionDraft {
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

    fn connection_for(&self, name: &str) -> Option<ConnectionDraft> {
        self.config
            .profiles
            .iter()
            .find(|profile| profile.name == name)
            .map(connection_from_profile)
    }

    fn known_gateways(&self) -> Vec<KnownGateway> {
        self.config.options().known_gateways
    }

    fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
}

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

/// The gateway preference of the active connection, as Home last applied it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GatewaySelection {
    profile: Option<String>,
    portal: String,
    mode: ConnectMode,
    gateway: String,
}

/// The gateway to reconnect to now, or `None` when the new choice is only a preference for the next connect.
pub(crate) fn gateway_to_switch_to(
    previous: &GatewaySelection,
    next: &GatewaySelection,
    live: &str,
    can_switch: bool,
) -> Option<String> {
    let host = normalize_server(&next.gateway);
    let same_connection = previous.profile == next.profile
        && previous.mode == next.mode
        && normalize_server(&previous.portal).eq_ignore_ascii_case(&normalize_server(&next.portal));
    let changed = !normalize_server(&previous.gateway).eq_ignore_ascii_case(&host);
    let already_live = normalize_server(live).eq_ignore_ascii_case(&host);
    (can_switch && same_connection && changed && !host.is_empty() && !already_live).then_some(host)
}

pub(crate) struct ConfigStore {
    view: ConfigView,
    revision: u64,
    // Home forwards it to the engine.
    credential_clears: u64,
    backend: Arc<dyn ConfigBackend>,
}

impl ConfigStore {
    pub(crate) fn load() -> Self {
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

    pub(crate) fn credential_clears(&self) -> u64 {
        self.credential_clears
    }

    pub(crate) fn request_credential_clear(&mut self) {
        self.credential_clears += 1;
    }

    pub(crate) fn gateway_selection(&self) -> GatewaySelection {
        GatewaySelection {
            profile: self.view.profile.clone(),
            portal: self.view.portal.clone(),
            mode: self.view.config().mode(),
            gateway: self.view.config().options().selected_gateway,
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn config(&self) -> &Config {
        self.view.config()
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.view.notice()
    }

    pub(crate) fn is_no_profile(&self) -> bool {
        self.view.no_profile
    }

    pub(crate) fn known_gateways(&self) -> Vec<KnownGateway> {
        self.view.known_gateways()
    }

    pub(crate) fn connection(&self) -> ConnectionDraft {
        self.view.connection()
    }

    pub(crate) fn connection_for(&self, name: &str) -> Option<ConnectionDraft> {
        self.view.connection_for(name)
    }

    pub(crate) fn save_connection_for(
        &mut self,
        name: &str,
        draft: &ConnectionDraft,
    ) -> Result<(), String> {
        let mut next = self.view.config().clone();
        let Some(profile) = next
            .profiles
            .iter_mut()
            .find(|profile| profile.name == name)
        else {
            return Err(format!("Server '{name}' not found."));
        };
        draft.validate().map_err(|error| error.message)?;
        write_profile_connection(profile, draft);
        self.commit(next)
    }

    pub(crate) fn save_home_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        draft.validate().map_err(|error| error.message)?;
        let mut next = self.view.config().clone();
        detach_to_no_profile(&mut next);
        write_connection(&mut next, draft);
        self.commit(next)
    }

    pub(crate) fn set_home_backend(&mut self, backend: BackendPreference) -> Result<(), String> {
        if BackendPreference::parse(self.view.config().backend()) == backend {
            return Ok(());
        }
        let mut next = self.view.config().clone();
        next.set_backend(backend.as_str().to_string());
        self.commit(next)
    }

    pub(crate) fn set_home_mode(&mut self, mode: ConnectMode) -> Result<(), String> {
        if self.view.config().mode() == mode {
            return Ok(());
        }
        let mut next = self.view.config().clone();
        detach_to_no_profile(&mut next);
        next.set_mode(mode);
        self.commit(next)
    }

    pub(crate) fn select_no_profile(&mut self) -> Result<(), String> {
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

    pub(crate) fn select_profile(&mut self, name: &str) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Server name cannot be empty.".to_string());
        }

        let mut next = self.view.config().clone();
        if !next.select_profile(name) {
            return Err(format!("Server '{name}' not found."));
        }
        self.commit(next)
    }

    pub(crate) fn add_profile(&mut self, name: &str, portal: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.add_profile(name.trim().to_string(), normalize_server(portal))
            .map_err(profile_error)?;
        self.commit(next)
    }

    pub(crate) fn add_organisation_profile(
        &mut self,
        name: &str,
        organisation: &Organisation,
    ) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.add_profile(name.trim().to_string(), String::new())
            .map_err(profile_error)?;
        let profile = next.ensure_profile();
        organisation.apply_to_profile(profile);
        self.commit(next)
    }

    pub(crate) fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.rename_profile(old, new).map_err(profile_error)?;
        self.commit(next)
    }

    pub(crate) fn delete_profile(&mut self, name: &str) -> Result<(), String> {
        if self.view.config().profiles.len() <= 1 {
            return Err(LAST_SERVER_ERROR.to_string());
        }

        let mut next = self.view.config().clone();
        if !next.delete_profile(name) {
            return Err(format!("Server '{name}' not found."));
        }
        self.commit(next)
    }

    pub(crate) fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        if !self.view.config().is_no_profile() {
            return Err("Only the No profile connection can be saved as a new server.".to_string());
        }
        let mut next = self.view.config().clone();
        next.save_manual_as_profile(name).map_err(profile_error)?;
        self.commit(next)
    }

    pub(crate) fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> Result<bool, String> {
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

    pub(crate) fn save_session(&mut self, settings: SessionSettings) -> Result<(), String> {
        if self.view.config().session == settings {
            return Ok(());
        }
        let mut next = self.view.config().clone();
        next.session = settings;
        self.commit(next)
    }

    pub(crate) fn reload(&mut self) {
        let (config, notice) = self.backend.load();
        self.view = ConfigView::from_owned_config(config, notice);
        self.revision += 1;
    }

    // Snapshot and revision change only after a successful save, so a failure leaves form and file
    // untouched.
    fn commit(&mut self, next: Config) -> Result<(), String> {
        self.backend.save(&next)?;

        let notice = self.view.notice.clone();
        self.view = ConfigView::from_owned_config(next, notice);
        self.revision += 1;
        Ok(())
    }
}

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

fn write_profile_connection(profile: &mut Profile, draft: &ConnectionDraft) {
    let options = draft.options.to_options(&profile.options);
    profile.portal = normalize_server(&draft.portal);
    profile.gateway = normalize_server(&draft.gateway);
    profile.username = draft.username.trim().to_string();
    profile.mode = draft.mode;
    profile.client_os = draft.client_os;
    profile.backend = draft.backend.as_str().to_string();
    // `validate` already parsed the options; keep the stored ones on failure.
    if let Ok(options) = options {
        profile.options = options;
    }
}

// Core messages are lowercase; capitalize and add a period for the standalone form.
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
mod tests;
