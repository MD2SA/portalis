//! Shared config store and read/write view for the GPUI shell.
//!

use std::sync::Arc;

use portalis_vpn::client::BackendPreference;
use portalis_vpn::config::{
    normalize_server, AuthBrowser, AuthMethod, ClientOs, Config, ConnectMode, ConnectionOptions,
    CscMode, KnownGateway, ManualConnection, OptionError, OptionField, Profile,
};
use portalis_vpn::options::{
    parse_optional_number, split_extra_args, DPD_RANGE, MTU_RANGE, RECONNECT_RANGE,
};
use portalis_vpn::session::SessionSettings;

pub(crate) const LAST_PROFILE_ERROR: &str =
    "At least one server is required; add another server before deleting this one.";

/// Owned snapshot of the active profile, refreshed after every successful save or reload.
#[derive(Debug, Clone)]
pub struct ConfigView {
    config: Config,
    pub profile: Option<String>,
    pub no_profile: bool,
    pub portal: String,
    pub gateway: String,
    pub username: String,
    pub backend: String,
    pub notice: Option<String>,
}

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
    pub disable_ipv6: bool,
    pub no_xmlpost: bool,
    pub local_hostname: String,
    pub interface: String,
    pub vpnc_script: String,
    pub csc: CscMode,
    pub verbose: bool,
    pub browser: AuthBrowser,
    pub fix_openssl: bool,
    pub auth_method: AuthMethod,
    pub extra_args: String,
    pub selected_gateway: String,
}

fn number_text(value: Option<u32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn connection_from_profile(profile: &Profile) -> ConnectionDraft {
    ConnectionDraft {
        portal: profile.portal.clone(),
        username: profile.username.clone(),
        gateway: profile.gateway.clone(),
        mode: profile.mode,
        client_os: profile.client_os,
        backend: BackendPreference::parse(&profile.backend),
        options: OptionsDraft::from_options(&profile.options),
    }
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
            disable_ipv6: options.disable_ipv6,
            no_xmlpost: options.no_xmlpost,
            local_hostname: options.local_hostname.clone(),
            interface: options.interface.clone(),
            vpnc_script: options.vpnc_script.clone(),
            csc: options.csc,
            verbose: options.verbose,
            browser: options.browser,
            fix_openssl: options.fix_openssl,
            auth_method: options.auth_method,
            extra_args: options.extra_args.join(" "),
            selected_gateway: options.selected_gateway.clone(),
        }
    }

    /// Parse the draft onto `base`, keeping fields the form does not edit (the remembered gateway list).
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
            disable_ipv6: self.disable_ipv6,
            no_xmlpost: self.no_xmlpost,
            local_hostname: self.local_hostname.trim().to_string(),
            interface: self.interface.trim().to_string(),
            vpnc_script: self.vpnc_script.trim().to_string(),
            csc: self.csc,
            verbose: self.verbose,
            browser: self.browser,
            fix_openssl: self.fix_openssl,
            auth_method: self.auth_method,
            extra_args: split_extra_args(&self.extra_args),
            selected_gateway: self.selected_gateway.trim().to_string(),
            known_gateways: base.known_gateways.clone(),
        };
        options.validate()?;
        Ok(options)
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConnectionValidationError {
    pub field: ConnectionField,
    pub message: String,
}

impl ConnectionDraft {
    /// Validate the same rules [`ConfigStore::save_connection`] applies, before touching the file or the in-memory snapshot.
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

    /// [`Self::validate`] plus checks that configured certificate, key and HIP script files exist.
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

    /// Connection fields of a saved profile, ready for the Settings form.
    pub fn connection_for(&self, name: &str) -> Option<ConnectionDraft> {
        self.config
            .profiles
            .iter()
            .find(|profile| profile.name == name)
            .map(connection_from_profile)
    }

    /// Gateways remembered for the current connection.
    pub fn known_gateways(&self) -> Vec<KnownGateway> {
        self.config.options().known_gateways
    }

    /// Load warning from the last read, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    #[allow(dead_code)]
    pub fn profile_display(&self) -> &str {
        self.profile.as_deref().unwrap_or("No profile")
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
pub struct GatewaySelection {
    profile: Option<String>,
    portal: String,
    mode: ConnectMode,
    gateway: String,
}

/// The gateway to reconnect to now, or `None` when the new choice is only a preference for the next connect.
pub fn gateway_to_switch_to(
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

/// The single config owner shared by Home and Settings.
pub struct ConfigStore {
    view: ConfigView,
    revision: u64,
    // Home forwards it to the engine.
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

    pub fn gateway_selection(&self) -> GatewaySelection {
        GatewaySelection {
            profile: self.view.profile.clone(),
            portal: self.view.portal.clone(),
            mode: self.view.config().mode(),
            gateway: self.view.config().options().selected_gateway,
        }
    }

    /// Monotonic version of the in-memory config snapshot.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[cfg(test)]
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

    #[allow(dead_code)]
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

    /// Connection fields of the current connection, ready for the Settings form.
    pub fn connection(&self) -> ConnectionDraft {
        self.view.connection()
    }

    /// Connection fields of a named saved profile, whether or not it is active.
    pub fn connection_for(&self, name: &str) -> Option<ConnectionDraft> {
        self.view.connection_for(name)
    }

    /// True when `draft` differs from the saved connection fields.
    #[cfg(test)]
    pub fn connection_is_dirty(&self, draft: &ConnectionDraft) -> bool {
        self.connection() != *draft
    }

    // Snapshot and revision change only after a successful save, so a failure leaves form and file
    // untouched.
    /// Apply `draft` to a copy of the active profile and write it to disk.
    #[allow(dead_code)]
    pub fn save_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        let mut next = self.view.config().clone();
        apply_connection(&mut next, draft)?;
        self.commit(next)
    }

    /// Apply `draft` to the saved profile `name` and write it to disk.
    pub fn save_connection_for(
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

    /// Save direct Home edits without modifying any saved profile.
    pub fn save_home_connection(&mut self, draft: &ConnectionDraft) -> Result<(), String> {
        draft.validate().map_err(|error| error.message)?;
        let mut next = self.view.config().clone();
        detach_to_no_profile(&mut next);
        write_connection(&mut next, draft);
        self.commit(next)
    }

    /// Change the direct Home connection mode without validating the address.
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
    pub fn add_profile(&mut self, name: &str, portal: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.add_profile(name.trim().to_string(), normalize_server(portal))
            .map_err(profile_error)?;
        self.commit(next)
    }

    /// Rename a saved profile through the core `Config::rename_profile` rules.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let mut next = self.view.config().clone();
        next.rename_profile(old, new).map_err(profile_error)?;
        self.commit(next)
    }

    /// Delete a saved profile, refusing the last remaining one.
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

    /// Turn the ad-hoc "No profile" connection into a saved profile and make it active.
    pub fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        if !self.view.config().is_no_profile() {
            return Err("Only the No profile connection can be saved as a new server.".to_string());
        }
        let mut next = self.view.config().clone();
        next.save_manual_as_profile(name).map_err(profile_error)?;
        self.commit(next)
    }

    /// Remember gateways the backend reported for the current connection.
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

    /// Persist the global session recovery preferences (`[session]`).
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

    fn commit(&mut self, next: Config) -> Result<(), String> {
        self.backend.save(&next)?;

        let notice = self.view.notice.clone();
        self.view = ConfigView::from_owned_config(next, notice);
        self.revision += 1;
        Ok(())
    }
}

// An empty portal is rejected because `Config::connect_target` cannot use it.
#[allow(dead_code)]
fn apply_connection(config: &mut Config, draft: &ConnectionDraft) -> Result<(), String> {
    draft.validate().map_err(|error| error.message)?;
    write_connection(config, draft);
    Ok(())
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

// Core messages are lowercase because the TUI composes them; capitalize and add a period for the
// standalone form.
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
