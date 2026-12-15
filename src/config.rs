//! Profiles and the on-disk config file.

use crate::session::SessionSettings;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::options::{ConnectionOptions, KnownGateway, OptionError, OptionField};

const NEW_FILE_MODE: u32 = 0o600;
const MAX_SYMLINK_DEPTH: usize = 32;
const TEMP_ATTEMPTS: u64 = 64;

fn default_backend() -> String {
    "auto".to_string()
}

/// Accept the same host forms in the TUI and on the command line.
pub fn normalize_server(value: &str) -> String {
    value
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectMode {
    /// Authenticate at the portal, then let gpclient discover gateways.
    #[default]
    Portal,
    /// Authenticate directly at the gateway (one SAML login on servers that
    /// reject the portal cookie at the gateway).
    Gateway,
}

impl ConnectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Portal => "portal",
            Self::Gateway => "gateway",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Portal => "portal → gateway",
            Self::Gateway => "gateway only",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Portal => Self::Gateway,
            Self::Gateway => Self::Portal,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientOs {
    #[default]
    Linux,
    Windows,
    Mac,
}

impl ClientOs {
    /// Value expected by `gpauth --os` and `gpclient connect --os`.
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Windows => "Windows",
            Self::Mac => "Mac",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Linux => Self::Windows,
            Self::Windows => Self::Mac,
            Self::Mac => Self::Linux,
        }
    }
}

/// The resolved target for one free-backend connection. Kept separate from
/// `Profile` so a CLI override cannot be mistaken for a saved config change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectTarget {
    pub mode: ConnectMode,
    pub host: String,
    pub username: String,
    pub client_os: ClientOs,
    /// Per-profile gpclient/gpauth options.
    pub options: ConnectionOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub portal: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub mode: ConnectMode,
    #[serde(default)]
    pub client_os: ClientOs,
    #[serde(default)]
    pub username: String,
    #[serde(default = "default_backend")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "ConnectionOptions::is_default")]
    pub options: ConnectionOptions,
}

impl Profile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            portal: String::new(),
            gateway: String::new(),
            mode: ConnectMode::default(),
            client_os: ClientOs::default(),
            username: String::new(),
            backend: default_backend(),
            options: ConnectionOptions::default(),
        }
    }
}

/// Ad-hoc connection settings used when no saved profile is active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualConnection {
    #[serde(default)]
    pub portal: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub mode: ConnectMode,
    #[serde(default)]
    pub client_os: ClientOs,
    #[serde(default)]
    pub username: String,
    #[serde(default = "default_backend")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "ConnectionOptions::is_default")]
    pub options: ConnectionOptions,
}

impl Default for ManualConnection {
    fn default() -> Self {
        Self {
            portal: String::new(),
            gateway: String::new(),
            mode: ConnectMode::default(),
            client_os: ClientOs::default(),
            username: String::new(),
            backend: default_backend(),
            options: ConnectionOptions::default(),
        }
    }
}

impl From<&Profile> for ManualConnection {
    fn from(profile: &Profile) -> Self {
        Self {
            portal: profile.portal.clone(),
            gateway: profile.gateway.clone(),
            mode: profile.mode,
            client_os: profile.client_os,
            username: profile.username.clone(),
            backend: profile.backend.clone(),
            options: profile.options.clone(),
        }
    }
}

impl ManualConnection {
    /// Copy these connection settings onto `profile`, keeping its name.
    pub fn apply_to(&self, profile: &mut Profile) {
        profile.portal = self.portal.clone();
        profile.gateway = self.gateway.clone();
        profile.mode = self.mode;
        profile.client_os = self.client_os;
        profile.username = self.username.clone();
        profile.backend = self.backend.clone();
        profile.options = self.options.clone();
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_profile: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<ManualConnection>,
    /// Global session recovery preferences (`[session]` table).
    #[serde(default, skip_serializing_if = "SessionSettings::is_default")]
    pub session: SessionSettings,
    #[serde(default, rename = "portal", skip_serializing_if = "String::is_empty")]
    legacy_portal: String,
    #[serde(default, rename = "username", skip_serializing_if = "String::is_empty")]
    legacy_username: String,
    #[serde(default, rename = "backend", skip_serializing_if = "String::is_empty")]
    legacy_backend: String,
    /// Path this config was loaded from, so saves go back to the same file.
    #[serde(skip)]
    source: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            active: String::new(),
            profiles: Vec::new(),
            no_profile: true,
            manual: None,
            session: SessionSettings::default(),
            legacy_portal: String::new(),
            legacy_username: String::new(),
            legacy_backend: String::new(),
            source: None,
        }
    }
}

#[derive(Debug, Default)]
struct Migration {
    changed: bool,
    legacy_migrated: bool,
    legacy_discarded: Vec<&'static str>,
    dropped_profiles: usize,
    duplicate_profiles: usize,
    lost_profiles: bool,
}

impl Migration {
    fn describe(&self) -> String {
        let mut notes = Vec::new();
        if self.legacy_migrated {
            notes.push("migrated legacy settings to server 'default'".to_string());
        }
        if !self.legacy_discarded.is_empty() {
            notes.push(format!(
                "ignored legacy {} because servers are defined",
                self.legacy_discarded.join("/")
            ));
        }
        if self.dropped_profiles > 0 {
            notes.push(format!(
                "removed {} server(s) with an empty name",
                self.dropped_profiles
            ));
        }
        if self.duplicate_profiles > 0 {
            notes.push(format!(
                "removed {} duplicate server(s)",
                self.duplicate_profiles
            ));
        }
        if self.lost_profiles {
            notes.push("no usable servers remained".to_string());
        }
        if notes.is_empty() {
            "normalized config".to_string()
        } else {
            notes.join("; ")
        }
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("gp-tui").join("config.toml"))
    }

    pub fn load() -> (Self, Option<String>) {
        let Some(path) = Self::path() else {
            return (
                Self::default(),
                Some("cannot determine config directory; using defaults".to_string()),
            );
        };
        Self::load_from(&path)
    }

    pub(crate) fn load_from(path: &Path) -> (Self, Option<String>) {
        let path = Self::resolve_destination(path);
        let contents = match std::fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Self::with_source(&path), None);
            }
            Err(error) => {
                return (
                    Self::with_source(&path),
                    Some(format!(
                        "could not read {}: {error}; using defaults",
                        path.display()
                    )),
                );
            }
        };

        match toml::from_str::<Self>(&contents) {
            Ok(mut config) => {
                config.source = Some(path.clone());
                let migration = config.migrate();
                if !migration.changed {
                    return (config, None);
                }
                let save_note = match Self::backup(&path, contents.as_bytes()) {
                    Ok(backup) => match config.save_to(&path) {
                        Ok(()) => format!(
                            "backup saved to {}; normalized config saved",
                            backup.display()
                        ),
                        Err(error) => format!(
                            "backup saved to {}; could not save normalized config: {error}",
                            backup.display()
                        ),
                    },
                    // Never replace the user's config when we could not first
                    // preserve its original contents.
                    Err(error) => {
                        format!("could not back up the file: {error}; normalized config not saved")
                    }
                };
                (
                    config,
                    Some(format!(
                        "{} ({}); {}",
                        migration.describe(),
                        path.display(),
                        save_note
                    )),
                )
            }
            Err(error) => {
                let backup_note = match Self::backup(&path, contents.as_bytes()) {
                    Ok(backup) => format!("backup saved to {}", backup.display()),
                    Err(error) => format!("could not back up the file: {error}"),
                };
                (
                    Self::with_source(&path),
                    Some(format!(
                        "could not parse {}: {error}; using defaults ({backup_note})",
                        path.display()
                    )),
                )
            }
        }
    }

    fn with_source(path: &Path) -> Self {
        Self {
            source: Some(path.to_path_buf()),
            ..Self::default()
        }
    }

    /// Follow symlinks so saving updates the link target rather than replacing
    /// the link itself (stow/dotfiles setups). If a symlink target is missing we
    /// still return it, which lets the first save create the target.
    fn resolve_destination(path: &Path) -> PathBuf {
        let mut current = path.to_path_buf();
        for _ in 0..MAX_SYMLINK_DEPTH {
            let metadata = match std::fs::symlink_metadata(&current) {
                Ok(metadata) => metadata,
                Err(_) => break,
            };
            if !metadata.file_type().is_symlink() {
                break;
            }
            let target = match std::fs::read_link(&current) {
                Ok(target) => target,
                Err(_) => break,
            };
            current = if target.is_absolute() {
                target
            } else {
                match current.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent.join(target),
                    _ => target,
                }
            };
        }
        current
    }

    fn backup(path: &Path, contents: &[u8]) -> Result<PathBuf> {
        let backup = path.with_extension("toml.bak");
        Self::write_atomic(&backup, contents)?;
        Ok(backup)
    }

    pub fn save(&self) -> Result<()> {
        let path = self
            .source
            .clone()
            .or_else(Self::path)
            .context("cannot determine config directory")?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        let destination = Self::resolve_destination(path);
        let mut config = self.clone();
        config.migrate();
        let contents = toml::to_string_pretty(&config)?;
        Self::write_atomic(&destination, contents.as_bytes())
    }

    /// Replace `path` atomically without ever exposing partially written
    /// contents. The temporary file is created with `create_new` in the same
    /// directory, starts owner-only, and is removed on any failure.
    fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;

        let mode = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => metadata.permissions().mode() & 0o7777,
            Ok(_) => bail!("{} is not a regular file", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => NEW_FILE_MODE,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("reading metadata for {}", path.display()))
            }
        };

        let (temp, mut file) = Self::create_temp_file(directory, path)?;
        let written = (|| -> std::io::Result<()> {
            file.write_all(contents)?;
            file.sync_all()?;
            Ok(())
        })();
        let result = written.and_then(|()| std::fs::rename(&temp, path));
        if let Err(error) = result {
            drop(file);
            let _ = std::fs::remove_file(&temp);
            return Err(error).with_context(|| format!("writing {}", path.display()));
        }

        // Apply the preserved mode through the open handle only after the
        // complete contents are in place, so the temporary file itself is
        // never world-readable.
        file.set_permissions(Permissions::from_mode(mode))
            .with_context(|| format!("setting permissions on {}", path.display()))?;
        Ok(())
    }

    fn create_temp_file(directory: &Path, path: &Path) -> Result<(PathBuf, File)> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let stem = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.toml");
        for _ in 0..TEMP_ATTEMPTS {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let candidate = directory.join(format!(
                ".{stem}.{}.{counter}.{nanos}.tmp",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(NEW_FILE_MODE)
                .open(&candidate)
            {
                Ok(file) => return Ok((candidate, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("creating a temporary config next to {}", path.display())
                    })
                }
            }
        }
        bail!(
            "could not create a unique temporary config next to {}",
            path.display()
        )
    }

    fn legacy_fields(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if !self.legacy_portal.is_empty() {
            fields.push("portal");
        }
        if !self.legacy_username.is_empty() {
            fields.push("username");
        }
        if !self.legacy_backend.is_empty() {
            fields.push("backend");
        }
        fields
    }

    fn migrate(&mut self) -> Migration {
        let mut report = Migration::default();
        let had_profiles = !self.profiles.is_empty();
        let legacy_fields = self.legacy_fields();

        if self.profiles.is_empty() && !legacy_fields.is_empty() {
            let backend = if self.legacy_backend.is_empty() {
                default_backend()
            } else {
                self.legacy_backend.clone()
            };
            self.profiles.push(Profile {
                name: "default".to_string(),
                portal: self.legacy_portal.clone(),
                gateway: String::new(),
                mode: ConnectMode::default(),
                client_os: ClientOs::default(),
                username: self.legacy_username.clone(),
                backend,
                options: ConnectionOptions::default(),
            });
            self.active = "default".to_string();
            self.no_profile = false;
            report.legacy_migrated = true;
            report.changed = true;
        } else if !self.profiles.is_empty() && !legacy_fields.is_empty() {
            report.legacy_discarded = legacy_fields;
            report.changed = true;
        }

        for profile in &mut self.profiles {
            let trimmed = profile.name.trim();
            if trimmed != profile.name {
                profile.name = trimmed.to_string();
                report.changed = true;
            }
        }

        let before = self.profiles.len();
        self.profiles.retain(|profile| !profile.name.is_empty());
        report.dropped_profiles = before - self.profiles.len();
        if report.dropped_profiles > 0 {
            report.changed = true;
        }
        if had_profiles && self.profiles.is_empty() {
            report.lost_profiles = true;
        }

        let before = self.profiles.len();
        let mut seen = HashSet::new();
        self.profiles
            .retain(|profile| seen.insert(profile.name.clone()));
        report.duplicate_profiles = before - self.profiles.len();
        if report.duplicate_profiles > 0 {
            report.changed = true;
        }

        if self.profiles.is_empty() {
            if !self.active.is_empty() {
                self.active.clear();
                report.changed = true;
            }
            if !self.no_profile {
                self.no_profile = true;
            }
        } else if !self
            .profiles
            .iter()
            .any(|profile| profile.name == self.active)
        {
            self.active = self.profiles[0].name.clone();
            report.changed = true;
        }

        self.legacy_portal.clear();
        self.legacy_username.clear();
        self.legacy_backend.clear();
        report
    }

    /// The active saved profile, if profiles are in use and it exists.
    pub fn active_profile(&self) -> Option<&Profile> {
        if self.no_profile {
            return None;
        }
        self.profiles
            .iter()
            .find(|profile| profile.name == self.active)
    }

    /// True when connection settings come from the ad-hoc manual connection
    /// rather than a saved profile. Fresh, legacy-empty and corrupt configs all
    /// behave as no-profile.
    pub fn is_no_profile(&self) -> bool {
        self.no_profile || self.active_profile().is_none()
    }

    fn manual_mut(&mut self) -> &mut ManualConnection {
        self.no_profile = true;
        self.manual.get_or_insert_with(ManualConnection::default)
    }

    pub fn ensure_profile(&mut self) -> &mut Profile {
        self.no_profile = false;
        if self.active_profile().is_none() {
            if self.profiles.is_empty() {
                self.profiles.push(Profile::new("default"));
                self.active = "default".to_string();
            } else {
                self.active = self.profiles[0].name.clone();
            }
        }
        let active = self.active.clone();
        self.profiles
            .iter_mut()
            .find(|profile| profile.name == active)
            .expect("active profile must exist")
    }

    pub fn portal(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.portal.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.portal.as_str())
                .unwrap_or("")
        }
    }

    pub fn username(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.username.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.username.as_str())
                .unwrap_or("")
        }
    }

    pub fn backend(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.backend.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.backend.as_str())
                .filter(|backend| !backend.is_empty())
                .unwrap_or("auto")
        }
    }

    pub fn mode(&self) -> ConnectMode {
        if let Some(profile) = self.active_profile() {
            profile.mode
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.mode)
                .unwrap_or_default()
        }
    }

    pub fn gateway(&self) -> &str {
        if let Some(profile) = self.active_profile() {
            profile.gateway.as_str()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.gateway.as_str())
                .unwrap_or("")
        }
    }

    pub fn client_os(&self) -> ClientOs {
        if let Some(profile) = self.active_profile() {
            profile.client_os
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.client_os)
                .unwrap_or_default()
        }
    }

    /// Per-profile options of the active profile or the ad-hoc connection.
    pub fn options(&self) -> ConnectionOptions {
        if let Some(profile) = self.active_profile() {
            profile.options.clone()
        } else {
            self.manual
                .as_ref()
                .map(|manual| manual.options.clone())
                .unwrap_or_default()
        }
    }

    pub fn set_options(&mut self, options: ConnectionOptions) {
        if self.is_no_profile() {
            self.manual_mut().options = options;
        } else {
            self.ensure_profile().options = options;
        }
    }

    /// Remember gateways reported by the backend on the current connection.
    /// Returns whether the config changed.
    pub fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> bool {
        let mut options = self.options();
        if !options.remember_gateways(gateways) {
            return false;
        }
        self.set_options(options);
        true
    }

    /// Turn the ad-hoc "No profile" connection into a new saved profile and
    /// activate it. The manual settings stay in place for later use.
    pub fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        let manual = self.manual.clone().unwrap_or_default();
        self.add_profile(name.to_string(), String::new())?;
        let profile = self.ensure_profile();
        manual.apply_to(profile);
        Ok(())
    }

    /// A free profile name for "Save as profile": the ad-hoc connection's
    /// host when set, otherwise `server-N`.
    pub fn suggested_profile_name(&self) -> String {
        let host = self
            .manual
            .as_ref()
            .map(|manual| {
                let gateway = normalize_server(&manual.gateway);
                if manual.mode == ConnectMode::Gateway && !gateway.is_empty() {
                    gateway
                } else {
                    normalize_server(&manual.portal)
                }
            })
            .unwrap_or_default();
        if host.is_empty() {
            return self.unique_profile_name();
        }
        let taken = |name: &str| self.profiles.iter().any(|profile| profile.name == name);
        if !taken(&host) {
            return host;
        }
        (2..)
            .map(|index| format!("{host}-{index}"))
            .find(|name| !taken(name))
            .expect("an unused suffix exists")
    }

    pub fn effective_mode(&self, override_mode: Option<ConnectMode>) -> ConnectMode {
        override_mode.unwrap_or_else(|| self.mode())
    }

    /// Gateway to use in direct mode. An empty gateway means "use the portal
    /// host", which is the common case for single-host deployments.
    pub fn effective_gateway(&self, override_gateway: Option<&str>) -> String {
        if let Some(host) = override_gateway {
            let host = normalize_server(host);
            if !host.is_empty() {
                return host;
            }
        }
        let gateway = normalize_server(self.gateway());
        if !gateway.is_empty() {
            return gateway;
        }
        normalize_server(self.portal())
    }

    /// Resolve everything the free backend needs for one connect attempt.
    pub fn connect_target(
        &self,
        mode: ConnectMode,
        gateway_override: Option<&str>,
    ) -> Result<ConnectTarget, String> {
        let host = match mode {
            ConnectMode::Portal => normalize_server(self.portal()),
            ConnectMode::Gateway => self.effective_gateway(gateway_override),
        };
        if host.is_empty() {
            return Err(match mode {
                ConnectMode::Portal => "portal is empty; press 'p' to configure it".to_string(),
                ConnectMode::Gateway => {
                    "gateway is empty; press 'g' to configure it or pass --gateway".to_string()
                }
            });
        }
        let options = self.options();
        options
            .validate()
            .map_err(|error| format!("invalid connection option: {error}"))?;
        Ok(ConnectTarget {
            mode,
            host,
            username: self.username().to_string(),
            client_os: self.client_os(),
            options,
        })
    }

    pub fn set_portal(&mut self, portal: String) {
        if self.is_no_profile() {
            self.manual_mut().portal = portal;
        } else {
            self.ensure_profile().portal = portal;
        }
    }

    pub fn set_gateway(&mut self, gateway: String) {
        if self.is_no_profile() {
            self.manual_mut().gateway = gateway;
        } else {
            self.ensure_profile().gateway = gateway;
        }
    }

    pub fn set_mode(&mut self, mode: ConnectMode) {
        if self.is_no_profile() {
            self.manual_mut().mode = mode;
        } else {
            self.ensure_profile().mode = mode;
        }
    }

    pub fn set_client_os(&mut self, client_os: ClientOs) {
        if self.is_no_profile() {
            self.manual_mut().client_os = client_os;
        } else {
            self.ensure_profile().client_os = client_os;
        }
    }

    pub fn set_username(&mut self, username: String) {
        if self.is_no_profile() {
            self.manual_mut().username = username;
        } else {
            self.ensure_profile().username = username;
        }
    }

    pub fn set_backend(&mut self, backend: String) {
        if self.is_no_profile() {
            self.manual_mut().backend = backend;
        } else {
            self.ensure_profile().backend = backend;
        }
    }

    pub fn select_profile(&mut self, name: &str) -> bool {
        if self.profiles.iter().any(|profile| profile.name == name) {
            self.no_profile = false;
            self.active = name.to_string();
            true
        } else {
            false
        }
    }

    pub fn unique_profile_name(&self) -> String {
        let mut index = 1;
        loop {
            let name = format!("server-{index}");
            if !self.profiles.iter().any(|profile| profile.name == name) {
                return name;
            }
            index += 1;
        }
    }

    pub fn add_profile(&mut self, name: String, portal: String) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("server name cannot be empty".to_string());
        }
        if self.profiles.iter().any(|profile| profile.name == name) {
            return Err(format!("server '{name}' already exists"));
        }
        self.profiles.push(Profile {
            name: name.clone(),
            portal,
            gateway: String::new(),
            mode: ConnectMode::default(),
            client_os: ClientOs::default(),
            username: String::new(),
            backend: default_backend(),
            options: ConnectionOptions::default(),
        });
        self.active = name;
        self.no_profile = false;
        Ok(())
    }

    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("server name cannot be empty".to_string());
        }
        if new != old && self.profiles.iter().any(|profile| profile.name == new) {
            return Err(format!("server '{new}' already exists"));
        }
        let Some(profile) = self.profiles.iter_mut().find(|profile| profile.name == old) else {
            return Err(format!("server '{old}' not found"));
        };
        profile.name = new.to_string();
        if self.active == old {
            self.active = new.to_string();
        }
        Ok(())
    }

    pub fn delete_profile(&mut self, name: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|profile| profile.name != name);
        if self.profiles.len() == before {
            return false;
        }
        if self.active == name {
            self.active = self
                .profiles
                .first()
                .map(|profile| profile.name.clone())
                .unwrap_or_default();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(label: &str) -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        format!("gp-tui-config-{}-{n}-{label}", std::process::id())
    }

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!("{}.toml", unique("file")))
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(unique(label));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup_dir(dir: &Path) {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn backup_path(path: &Path) -> PathBuf {
        path.with_extension("toml.bak")
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn temp_leftovers(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .collect()
    }

    #[test]
    fn missing_config_is_silent() {
        let path = temp_path();
        let (config, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert!(config.profiles.is_empty());
        assert_eq!(config.source.as_deref(), Some(path.as_path()));
    }

    #[test]
    fn save_is_atomic_and_roundtrips() {
        let path = temp_path();
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.set_username("user".to_string());

        config.save_to(&path).unwrap();
        assert!(!path.with_extension("toml.tmp").exists());

        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.active, "work");
        assert_eq!(loaded.portal(), "vpn.example.com");
        assert_eq!(loaded.username(), "user");
        assert!(!backup_path(&path).exists());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn corrupt_config_warns_and_keeps_a_backup() {
        let path = temp_path();
        let contents = "this is not valid toml = [";
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("corrupt config should warn");
        assert!(config.profiles.is_empty());
        assert!(warning.contains("could not parse"));

        let backup = backup_path(&path);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), contents);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&backup);
    }

    #[test]
    fn unknown_fields_are_rejected_and_backed_up() {
        let path = temp_path();
        let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
protal = "typo.example.com"
"#;
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("unknown fields should warn");
        assert!(warning.contains("could not parse"));
        assert!(warning.contains("unknown field"));
        assert!(warning.contains("protal"));
        assert!(config.profiles.is_empty());
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn unknown_top_level_fields_are_rejected_and_backed_up() {
        let path = temp_path();
        let contents = "protal = \"vpn.example.com\"\n";
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("unknown fields should warn");
        assert!(warning.contains("unknown field"));
        assert!(warning.contains("protal"));
        assert!(config.profiles.is_empty());
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn old_config_migrates_to_default_profile_and_keeps_a_backup() {
        let path = temp_path();
        let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        assert_eq!(config.active, "default");
        assert_eq!(config.portal(), "vpn.example.com");
        assert_eq!(config.username(), "user");
        assert_eq!(config.backend(), "auto");
        let warning = warning.expect("migration should be reported");
        assert!(warning.contains("migrated legacy settings"));
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn migration_is_persisted_once() {
        let path = temp_path();
        let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
        std::fs::write(&path, contents).unwrap();

        let (_, warning) = Config::load_from(&path);
        let warning = warning.expect("migration should be reported");
        assert!(warning.contains("normalized config saved"));
        let normalized = std::fs::read_to_string(&path).unwrap();
        assert!(normalized.contains("[[profiles]]"));
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let (_, second_warning) = Config::load_from(&path);
        assert!(second_warning.is_none());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn migration_is_idempotent() {
        let mut config: Config =
            toml::from_str("portal = \"vpn.example.com\"\nusername = \"user\"\n").unwrap();
        assert!(config.migrate().changed);
        assert!(!config.migrate().changed);
        assert_eq!(config.active, "default");
        assert_eq!(config.portal(), "vpn.example.com");
    }

    #[test]
    fn legacy_fields_are_reported_when_profiles_exist() {
        let path = temp_path();
        let contents = r#"
active = "work"
portal = "old.example.com"
username = "old-user"
backend = "official"

[[profiles]]
name = "work"
portal = "vpn.example.com"
"#;
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("discarded legacy fields should warn");
        assert!(warning.contains("ignored legacy"));
        assert!(warning.contains("portal"));
        assert!(warning.contains("username"));
        assert!(warning.contains("backend"));
        assert_eq!(config.active, "work");
        assert_eq!(config.portal(), "vpn.example.com");
        assert!(config.legacy_portal.is_empty());
        assert!(config.legacy_username.is_empty());
        assert!(config.legacy_backend.is_empty());
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn duplicate_profile_names_are_deduplicated_during_migration() {
        let path = temp_path();
        let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "first.example.com"

[[profiles]]
name = "work"
portal = "second.example.com"
"#;
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("duplicate profiles should warn");
        assert!(warning.contains("duplicate"));
        assert_eq!(config.profiles.len(), 1);
        assert_eq!(config.portal(), "first.example.com");
        assert_eq!(config.active, "work");
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn empty_profile_names_are_dropped_and_reported() {
        let path = temp_path();
        let contents = r#"
active = "broken"

[[profiles]]
name = "  "
portal = "vpn.example.com"
"#;
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("unusable profiles should warn");
        assert!(warning.contains("empty name"));
        assert!(warning.contains("no usable servers"));
        assert!(config.profiles.is_empty());
        assert!(config.active.is_empty());
        assert_eq!(
            std::fs::read_to_string(backup_path(&path)).unwrap(),
            contents
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn profile_names_are_trimmed_during_migration() {
        let path = temp_path();
        let contents = r#"
active = "work"

[[profiles]]
name = " work "
portal = "vpn.example.com"
"#;
        std::fs::write(&path, contents).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("normalized profiles should warn");
        assert!(warning.contains("normalized config"));
        assert_eq!(config.profiles[0].name, "work");
        assert_eq!(config.active, "work");
        assert!(backup_path(&path).exists());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(backup_path(&path));
    }

    #[test]
    fn default_config_has_no_profile() {
        let config = Config::default();
        assert!(config.active_profile().is_none());
        assert!(config.portal().is_empty());
    }

    #[test]
    fn add_select_rename_delete_profile() {
        let mut config = Config::default();
        config
            .add_profile("iscte".to_string(), "vpn.iscte-iul.pt".to_string())
            .unwrap();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        assert_eq!(config.active, "work");
        assert!(config.select_profile("iscte"));
        assert_eq!(config.portal(), "vpn.iscte-iul.pt");
        config.rename_profile("iscte", "school").unwrap();
        assert_eq!(config.active, "school");
        assert!(config.delete_profile("school"));
        assert_eq!(config.active, "work");
    }

    #[test]
    fn rejects_duplicate_profile_names() {
        let mut config = Config::default();
        config
            .add_profile("iscte".to_string(), "a".to_string())
            .unwrap();
        assert!(config
            .add_profile("iscte".to_string(), "b".to_string())
            .is_err());
    }

    #[test]
    fn add_profile_trims_names_and_rejects_whitespace_duplicates() {
        let mut config = Config::default();
        config
            .add_profile(" work ".to_string(), "a".to_string())
            .unwrap();
        assert_eq!(config.active, "work");
        assert_eq!(config.profiles[0].name, "work");
        assert!(config
            .add_profile("work".to_string(), "b".to_string())
            .is_err());
    }

    #[test]
    fn direct_gateway_fields_default_to_the_legacy_flow() {
        let config: Config = toml::from_str(
            r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
"#,
        )
        .unwrap();
        assert_eq!(config.mode(), ConnectMode::Portal);
        assert_eq!(config.gateway(), "");
        assert_eq!(config.client_os(), ClientOs::Linux);
        assert_eq!(config.effective_gateway(None), "vpn.example.com");
        assert_eq!(
            config.connect_target(ConnectMode::Portal, None).unwrap(),
            ConnectTarget {
                mode: ConnectMode::Portal,
                host: "vpn.example.com".to_string(),
                username: String::new(),
                client_os: ClientOs::Linux,
                options: ConnectionOptions::default(),
            }
        );
    }

    #[test]
    fn direct_gateway_fields_roundtrip_and_override_the_host() {
        let path = temp_path();
        let mut config = Config::default();
        config
            .add_profile("iscte".to_string(), "vpn.iscte-iul.pt".to_string())
            .unwrap();
        config.set_gateway("gateway.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.save_to(&path).unwrap();

        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.mode(), ConnectMode::Gateway);
        assert_eq!(loaded.gateway(), "gateway.example.com");
        assert_eq!(loaded.client_os(), ClientOs::Windows);
        assert_eq!(loaded.effective_gateway(None), "gateway.example.com");
        assert_eq!(
            loaded.effective_gateway(Some("https://override.example.com/")),
            "override.example.com"
        );

        let target = loaded
            .connect_target(ConnectMode::Gateway, Some("override.example.com"))
            .unwrap();
        assert_eq!(target.mode, ConnectMode::Gateway);
        assert_eq!(target.host, "override.example.com");
        assert_eq!(target.client_os, ClientOs::Windows);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn configs_without_options_load_unchanged_and_resave_identically() {
        let original = r#"active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
gateway = ""
mode = "portal"
client_os = "linux"
username = "alice"
backend = "auto"
"#;
        let path = temp_path();
        std::fs::write(&path, original).unwrap();
        let (config, warning) = Config::load_from(&path);
        assert!(warning.is_none(), "{warning:?}");
        assert!(config.options().is_default());
        config.save_to(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!backup_path(&path).exists());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn profile_options_roundtrip_and_reach_the_connect_target() {
        let path = temp_path();
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        let options = ConnectionOptions {
            hip: true,
            hip_script: "/opt/hip.sh".to_string(),
            certificate: "/c.pem".to_string(),
            ssl_key: "/k.pem".to_string(),
            ignore_tls_errors: true,
            client_version: "6.2.4-49".to_string(),
            mtu: Some(1400),
            dpd_interval: Some(10),
            reconnect_timeout: Some(60),
            no_dtls: true,
            extra_args: vec!["--disable-ipv6".to_string()],
            selected_gateway: "gw1.example.com".to_string(),
            known_gateways: vec![KnownGateway {
                name: "East".to_string(),
                address: "gw1.example.com".to_string(),
            }],
        };
        config.set_options(options.clone());
        config.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[profiles.options]"), "{text}");
        assert!(!text.contains("password"));

        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.options(), options);
        let target = loaded.connect_target(ConnectMode::Portal, None).unwrap();
        assert_eq!(target.options, options);

        // Options are per profile.
        let mut other = loaded.clone();
        other
            .add_profile("home".to_string(), "vpn.home.example".to_string())
            .unwrap();
        assert!(other.options().is_default());
        assert!(other.select_profile("work"));
        assert_eq!(other.options(), options);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_hand_edited_options_block_connect_and_unknown_option_keys_are_rejected() {
        let config: Config = toml::from_str(
            r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = ["vpn.attacker.example"]
"#,
        )
        .unwrap();
        let error = config
            .connect_target(ConnectMode::Portal, None)
            .unwrap_err();
        assert!(error.contains("invalid connection option"), "{error}");

        let error = toml::from_str::<Config>(
            r#"
[[profiles]]
name = "work"

[profiles.options]
key_password = "secret"
"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown field"));
    }

    #[test]
    fn save_manual_as_profile_copies_the_ad_hoc_connection() {
        let mut config = Config::default();
        config.set_portal("vpn.example.com".to_string());
        config.set_username("alice".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_options(ConnectionOptions {
            no_dtls: true,
            ..ConnectionOptions::default()
        });
        assert!(config.is_no_profile());

        config.save_manual_as_profile("  office ").unwrap();
        assert!(!config.is_no_profile());
        let profile = config.active_profile().unwrap();
        assert_eq!(profile.name, "office");
        assert_eq!(profile.portal, "vpn.example.com");
        assert_eq!(profile.username, "alice");
        assert_eq!(profile.mode, ConnectMode::Gateway);
        assert!(profile.options.no_dtls);
        // The ad-hoc connection stays available.
        assert_eq!(config.manual.as_ref().unwrap().portal, "vpn.example.com");

        assert!(config.save_manual_as_profile("office").is_err());
        assert!(config.save_manual_as_profile(" ").is_err());
    }

    #[test]
    fn suggested_profile_names_use_the_ad_hoc_host_and_stay_unique() {
        let mut config = Config::default();
        assert_eq!(config.suggested_profile_name(), "server-1");
        config.set_portal("https://vpn.example.com/".to_string());
        assert_eq!(config.suggested_profile_name(), "vpn.example.com");
        config.save_manual_as_profile("vpn.example.com").unwrap();
        config.no_profile = true;
        assert_eq!(config.suggested_profile_name(), "vpn.example.com-2");
        config.set_mode(ConnectMode::Gateway);
        config.set_gateway("gw.example.com".to_string());
        assert_eq!(config.suggested_profile_name(), "gw.example.com");
    }

    #[test]
    fn remember_gateways_updates_the_active_profile_only_when_new() {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        let gateway = KnownGateway {
            name: "East".to_string(),
            address: "gw1.example.com".to_string(),
        };
        assert!(config.remember_gateways(std::slice::from_ref(&gateway)));
        assert!(!config.remember_gateways(std::slice::from_ref(&gateway)));
        assert_eq!(config.options().known_gateways, vec![gateway]);
    }

    #[test]
    fn invalid_connect_mode_is_rejected() {
        let error = toml::from_str::<Config>(
            r#"
[[profiles]]
name = "work"
portal = "vpn.example.com"
mode = "unknown"
"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("unknown variant"));
    }

    #[test]
    fn save_fails_without_replacing_a_config_path_that_is_a_directory() {
        let dir = temp_dir("config-path-directory");
        let path = dir.join("config.toml");
        std::fs::create_dir(&path).unwrap();

        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        assert!(config.save_to(&path).is_err());
        assert!(path.is_dir());
        assert!(temp_leftovers(&dir).is_empty());

        cleanup_dir(&dir);
    }

    #[test]
    fn save_to_read_only_directory_keeps_the_existing_file() {
        let dir = temp_dir("read-only");
        let path = dir.join("config.toml");
        let original = "active = \"old\"\n";
        std::fs::write(&path, original).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        // Root or another privileged user can bypass mode bits; skip the
        // assertion there instead of failing the suite.
        let probe = dir.join(".write-probe");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            cleanup_dir(&dir);
            return;
        }

        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        assert!(config.save_to(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(temp_leftovers(&dir).is_empty());

        cleanup_dir(&dir);
    }

    #[test]
    fn save_does_not_reuse_a_fixed_temp_name() {
        let dir = temp_dir("stale-temp");
        let path = dir.join("config.toml");
        let stale = path.with_extension("toml.tmp");
        std::fs::write(&stale, "stale temp").unwrap();

        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.save_to(&path).unwrap();

        assert_eq!(std::fs::read_to_string(&stale).unwrap(), "stale temp");
        assert!(path.is_file());
        assert_eq!(temp_leftovers(&dir), vec![stale]);

        cleanup_dir(&dir);
    }

    #[test]
    fn concurrent_saves_use_unique_temps_and_leave_a_valid_config() {
        let dir = temp_dir("concurrent-saves");
        let path = dir.join("config.toml");
        let mut handles = Vec::new();
        for worker in 0..8 {
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                for round in 0..10 {
                    let mut config = Config::default();
                    config
                        .add_profile(
                            "work".to_string(),
                            format!("vpn-{worker}-{round}.example.com"),
                        )
                        .unwrap();
                    config.save_to(&path).unwrap();
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        let (loaded, warning) = Config::load_from(&path);
        assert!(warning.is_none());
        assert_eq!(loaded.profiles.len(), 1);
        assert_eq!(loaded.active, "work");
        assert!(loaded.portal().starts_with("vpn-"));
        assert!(temp_leftovers(&dir).is_empty());
        assert_eq!(mode(&path), 0o600);

        cleanup_dir(&dir);
    }

    #[test]
    fn config_modes_are_owner_only_for_new_files_and_preserved_for_existing_files() {
        let dir = temp_dir("file-mode");
        let path = dir.join("config.toml");
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "old.example.com".to_string())
            .unwrap();

        config.save_to(&path).unwrap();
        assert_eq!(mode(&path), 0o600);

        std::fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        config.set_portal("new.example.com".to_string());
        config.save_to(&path).unwrap();
        assert_eq!(mode(&path), 0o640);
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("new.example.com"));

        cleanup_dir(&dir);
    }

    #[test]
    fn save_through_symlink_updates_target_and_keeps_link() {
        let dir = temp_dir("symlink");
        let dotfiles = dir.join("dotfiles");
        std::fs::create_dir(&dotfiles).unwrap();
        let target = dotfiles.join("config.toml");
        std::fs::write(
            &target,
            "active = \"work\"\n\n[[profiles]]\nname = \"work\"\nportal = \"old.example.com\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&target, Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let (mut config, warning) = Config::load_from(&link);
        assert!(warning.is_none());
        assert_eq!(config.source.as_deref(), Some(target.as_path()));
        config.set_portal("new.example.com".to_string());
        config.save().unwrap();

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(mode(&target), 0o640);
        let (reloaded, warning) = Config::load_from(&link);
        assert!(warning.is_none());
        assert_eq!(reloaded.portal(), "new.example.com");

        cleanup_dir(&dir);
    }

    #[test]
    fn missing_symlink_target_is_created_without_replacing_the_link() {
        let dir = temp_dir("broken-symlink");
        let target = dir.join("dotfiles").join("config.toml");
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(Path::new("dotfiles").join("config.toml"), &link).unwrap();

        let (mut config, warning) = Config::load_from(&link);
        assert!(warning.is_none());
        assert!(config.profiles.is_empty());
        assert_eq!(config.source.as_deref(), Some(target.as_path()));

        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.save().unwrap();

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(target.is_file());
        assert_eq!(mode(&target), 0o600);
        let (reloaded, warning) = Config::load_from(&link);
        assert!(warning.is_none());
        assert_eq!(reloaded.portal(), "vpn.example.com");

        cleanup_dir(&dir);
    }

    #[test]
    fn manual_connection_defaults_use_auto_backend() {
        let manual = ManualConnection::default();
        assert_eq!(manual.portal, "");
        assert_eq!(manual.gateway, "");
        assert_eq!(manual.username, "");
        assert_eq!(manual.mode, ConnectMode::Portal);
        assert_eq!(manual.client_os, ClientOs::Linux);
        assert_eq!(manual.backend, "auto");
    }

    #[test]
    fn no_profile_setters_write_manual_without_creating_profiles() {
        let mut config = Config::default();
        assert!(config.is_no_profile());
        assert!(config.no_profile);
        assert!(config.manual.is_none());

        config.set_portal("vpn.example.com".to_string());
        config.set_gateway("https://gw.example.com/".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.set_username("alice".to_string());
        config.set_backend("gpclient".to_string());

        assert!(config.profiles.is_empty());
        assert!(config.is_no_profile());
        let manual = config.manual.as_ref().expect("manual connection created");
        assert_eq!(manual.portal, "vpn.example.com");
        assert_eq!(manual.gateway, "https://gw.example.com/");
        assert_eq!(manual.mode, ConnectMode::Gateway);
        assert_eq!(manual.client_os, ClientOs::Windows);
        assert_eq!(manual.username, "alice");
        assert_eq!(manual.backend, "gpclient");
        assert_eq!(config.portal(), "vpn.example.com");
        assert_eq!(config.gateway(), "https://gw.example.com/");
        assert_eq!(config.mode(), ConnectMode::Gateway);
        assert_eq!(config.client_os(), ClientOs::Windows);
        assert_eq!(config.username(), "alice");
        assert_eq!(config.backend(), "gpclient");

        assert_eq!(config.effective_gateway(None), "gw.example.com");
        assert_eq!(
            config.effective_gateway(Some("override.example.com")),
            "override.example.com"
        );
        assert_eq!(
            config.connect_target(ConnectMode::Portal, None).unwrap(),
            ConnectTarget {
                mode: ConnectMode::Portal,
                host: "vpn.example.com".to_string(),
                username: "alice".to_string(),
                client_os: ClientOs::Windows,
                options: ConnectionOptions::default(),
            }
        );
        assert_eq!(
            config
                .connect_target(ConnectMode::Gateway, None)
                .unwrap()
                .host,
            "gw.example.com"
        );
    }

    #[test]
    fn no_profile_effective_gateway_falls_back_to_manual_portal() {
        let mut config = Config::default();
        assert_eq!(config.backend(), "auto");
        assert_eq!(config.mode(), ConnectMode::Portal);
        assert_eq!(config.client_os(), ClientOs::Linux);
        assert_eq!(config.effective_gateway(None), "");

        config.set_portal("https://vpn.example.com/".to_string());
        assert_eq!(config.effective_gateway(None), "vpn.example.com");
        assert_eq!(
            config
                .connect_target(ConnectMode::Gateway, Some("https://gw.example.com/"))
                .unwrap()
                .host,
            "gw.example.com"
        );
        assert!(config.connect_target(ConnectMode::Portal, None).is_ok());
    }

    #[test]
    fn profile_mode_getters_and_setters_use_the_active_profile_not_manual() {
        let mut config = Config::default();
        config.set_portal("manual.example.com".to_string());
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        assert!(!config.is_no_profile());
        assert!(!config.no_profile);
        assert_eq!(config.portal(), "vpn.example.com");

        config.set_username("profile-user".to_string());
        config.set_backend("official".to_string());
        assert_eq!(config.active_profile().unwrap().username, "profile-user");
        assert_eq!(config.active_profile().unwrap().backend, "official");
        assert_eq!(config.manual.as_ref().unwrap().portal, "manual.example.com");
        assert_eq!(config.manual.as_ref().unwrap().username, "");

        config.manual = Some(ManualConnection {
            portal: "manual.example.com".to_string(),
            gateway: "manual-gw.example.com".to_string(),
            mode: ConnectMode::Gateway,
            client_os: ClientOs::Mac,
            username: "manual-user".to_string(),
            backend: "gpclient".to_string(),
            ..ManualConnection::default()
        });
        assert_eq!(config.portal(), "vpn.example.com");
        assert_eq!(config.gateway(), "");
        assert_eq!(config.mode(), ConnectMode::Portal);
        assert_eq!(config.client_os(), ClientOs::Linux);
        assert_eq!(config.username(), "profile-user");
        assert_eq!(config.backend(), "official");
    }

    #[test]
    fn no_profile_roundtrips_through_toml() {
        let mut config = Config::default();
        config.set_portal("vpn.example.com".to_string());
        config.set_gateway("gw.example.com".to_string());
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Mac);
        config.set_username("alice".to_string());
        config.set_backend("gpclient".to_string());

        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("no_profile = true"), "{text}");
        assert!(text.contains("[manual]"), "{text}");
        let loaded: Config = toml::from_str(&text).unwrap();
        assert!(loaded.no_profile);
        assert!(loaded.is_no_profile());
        assert!(loaded.profiles.is_empty());
        assert_eq!(loaded.portal(), "vpn.example.com");
        assert_eq!(loaded.gateway(), "gw.example.com");
        assert_eq!(loaded.mode(), ConnectMode::Gateway);
        assert_eq!(loaded.client_os(), ClientOs::Mac);
        assert_eq!(loaded.username(), "alice");
        assert_eq!(loaded.backend(), "gpclient");
        assert_eq!(loaded.manual, config.manual);
    }

    #[test]
    fn profile_mode_serialization_omits_no_profile_and_empty_manual() {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(!text.contains("no_profile"), "{text}");
        assert!(!text.contains("[manual]"), "{text}");

        let loaded: Config = toml::from_str(&text).unwrap();
        assert!(!loaded.no_profile);
        assert!(!loaded.is_no_profile());
        assert_eq!(loaded.portal(), "vpn.example.com");
        assert_eq!(loaded.active_profile().unwrap().name, "work");
    }

    #[test]
    fn saved_profile_keeps_manual_values_when_switching_modes() {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.set_mode(ConnectMode::Gateway);
        config.set_client_os(ClientOs::Windows);
        config.set_username("work-user".to_string());
        config.set_backend("gpclient".to_string());

        config.manual = Some(ManualConnection {
            portal: "manual.example.com".to_string(),
            gateway: "manual-gw.example.com".to_string(),
            mode: ConnectMode::Portal,
            client_os: ClientOs::Linux,
            username: "manual-user".to_string(),
            backend: "official".to_string(),
            ..ManualConnection::default()
        });
        config.no_profile = true;
        assert!(config.is_no_profile());
        assert!(config.active_profile().is_none());
        assert_eq!(config.portal(), "manual.example.com");
        assert_eq!(config.mode(), ConnectMode::Portal);

        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("no_profile = true"), "{text}");
        assert!(text.contains("[manual]"), "{text}");
        let mut loaded: Config = toml::from_str(&text).unwrap();
        assert!(loaded.is_no_profile());
        assert_eq!(loaded.manual, config.manual);

        assert!(loaded.select_profile("work"));
        assert!(!loaded.no_profile);
        assert_eq!(loaded.portal(), "vpn.example.com");
        assert_eq!(loaded.mode(), ConnectMode::Gateway);
        assert_eq!(loaded.username(), "work-user");
        assert_eq!(loaded.backend(), "gpclient");
        assert_eq!(loaded.manual, config.manual);
        assert_eq!(loaded.profiles[0].portal, "vpn.example.com");

        loaded.no_profile = true;
        assert_eq!(loaded.portal(), "manual.example.com");
        assert_eq!(loaded.mode(), ConnectMode::Portal);
    }

    #[test]
    fn adding_and_selecting_profiles_clear_no_profile() {
        let mut config = Config::default();
        assert!(config.is_no_profile());
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        assert!(!config.no_profile);
        assert!(!config.is_no_profile());

        config.no_profile = true;
        assert!(config.is_no_profile());
        assert!(!config.select_profile("missing"));
        assert!(config.no_profile || config.is_no_profile());

        assert!(config.select_profile("work"));
        assert!(!config.no_profile);
        assert!(!config.is_no_profile());
    }

    #[test]
    fn deleting_profiles_in_no_profile_mode_keeps_manual_settings() {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config
            .add_profile("other".to_string(), "other.example.com".to_string())
            .unwrap();
        assert!(config.select_profile("work"));
        config.manual = Some(ManualConnection {
            portal: "manual.example.com".to_string(),
            ..ManualConnection::default()
        });
        config.no_profile = true;
        let manual_before = config.manual.clone();

        assert!(config.delete_profile("work"));
        assert!(config.no_profile);
        assert!(config.is_no_profile());
        assert_eq!(config.active, "other");
        assert_eq!(config.manual, manual_before);
        assert_eq!(config.portal(), "manual.example.com");

        assert!(config.delete_profile("other"));
        assert!(config.profiles.is_empty());
        assert!(config.no_profile);
        assert!(config.is_no_profile());
        assert_eq!(config.active, "");
        assert_eq!(config.manual, manual_before);
        assert_eq!(config.portal(), "manual.example.com");
    }

    #[test]
    fn rename_in_no_profile_mode_updates_the_remembered_active_name() {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config.set_portal("manual.example.com".to_string());
        assert!(config.select_profile("work"));
        config.manual = Some(ManualConnection {
            portal: "manual.example.com".to_string(),
            ..ManualConnection::default()
        });
        config.no_profile = true;
        config.rename_profile("work", "office").unwrap();
        assert_eq!(config.active, "office");
        assert!(config.is_no_profile());
        assert_eq!(config.portal(), "manual.example.com");
    }

    #[test]
    fn empty_config_enters_no_profile_mode_idempotently() {
        let mut config: Config = toml::from_str("").unwrap();
        assert!(!config.no_profile);
        let first = config.migrate();
        assert!(!first.changed);
        assert!(config.no_profile);
        assert!(config.is_no_profile());
        assert!(config.profiles.is_empty());

        let second = config.migrate();
        assert!(!second.changed);
        assert!(config.no_profile);
    }

    #[test]
    fn legacy_migration_creates_an_active_profile_not_no_profile_mode() {
        let mut config: Config =
            toml::from_str("portal = \"vpn.example.com\"\nusername = \"user\"\n").unwrap();
        assert!(config.migrate().changed);
        assert!(!config.no_profile);
        assert!(!config.is_no_profile());
        assert_eq!(config.active, "default");
        assert_eq!(config.portal(), "vpn.example.com");
    }

    #[test]
    fn manual_connection_conversion_helpers_copy_connection_fields() {
        let mut profile = Profile::new("work");
        profile.portal = "vpn.example.com".to_string();
        profile.gateway = "gw.example.com".to_string();
        profile.mode = ConnectMode::Gateway;
        profile.client_os = ClientOs::Mac;
        profile.username = "alice".to_string();
        profile.backend = "gpclient".to_string();

        let manual = ManualConnection::from(&profile);
        assert_eq!(manual.portal, "vpn.example.com");
        assert_eq!(manual.gateway, "gw.example.com");
        assert_eq!(manual.mode, ConnectMode::Gateway);
        assert_eq!(manual.client_os, ClientOs::Mac);
        assert_eq!(manual.username, "alice");
        assert_eq!(manual.backend, "gpclient");

        let mut other = Profile::new("other");
        manual.apply_to(&mut other);
        assert_eq!(other.name, "other");
        assert_eq!(other.portal, profile.portal);
        assert_eq!(other.gateway, profile.gateway);
        assert_eq!(other.mode, profile.mode);
        assert_eq!(other.client_os, profile.client_os);
        assert_eq!(other.username, profile.username);
        assert_eq!(other.backend, profile.backend);
    }

    #[test]
    fn failed_backup_does_not_overwrite_the_original_config() {
        let dir = temp_dir("backup-failure");
        let path = dir.join("config.toml");
        let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
        std::fs::write(&path, contents).unwrap();
        // Block the backup destination so normalization cannot preserve the
        // original bytes first.
        std::fs::create_dir(backup_path(&path)).unwrap();

        let (config, warning) = Config::load_from(&path);
        let warning = warning.expect("failed backup should warn");
        assert!(warning.contains("could not back up the file"));
        assert!(warning.contains("normalized config not saved"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        assert_eq!(config.portal(), "vpn.example.com");
        assert!(temp_leftovers(&dir).is_empty());

        cleanup_dir(&dir);
    }
}
