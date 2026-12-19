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

use crate::options::{validate_extra_arg, DPD_RANGE, MTU_RANGE, RECONNECT_RANGE};
pub use crate::options::{
    AuthBrowser, AuthMethod, ConnectionOptions, CscMode, KnownGateway, OptionError, OptionField,
};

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
    #[default]
    Portal,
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

// Kept separate from `Profile` so a CLI override cannot be mistaken for a saved config change.
/// The resolved target for one free-backend connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    migrated_extra_args: usize,
    dropped_extra_args: usize,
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
        if self.migrated_extra_args > 0 {
            notes.push(format!(
                "moved {} legacy extra argument(s) into connection options",
                self.migrated_extra_args
            ));
        }
        if self.dropped_extra_args > 0 {
            notes.push(format!(
                "dropped {} unsupported legacy extra argument(s)",
                self.dropped_extra_args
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

fn parse_csc_mode(value: &str) -> Option<CscMode> {
    match value {
        "auto" => Some(CscMode::Auto),
        "yes" => Some(CscMode::Yes),
        "no" => Some(CscMode::No),
        _ => None,
    }
}

fn parse_client_os(value: &str) -> Option<ClientOs> {
    match value.to_ascii_lowercase().as_str() {
        "linux" => Some(ClientOs::Linux),
        "windows" => Some(ClientOs::Windows),
        "mac" | "macos" => Some(ClientOs::Mac),
        _ => None,
    }
}

fn parse_number_in_range(value: &str, range: (u32, u32)) -> Option<u32> {
    let number: u32 = value.parse().ok()?;
    (number >= range.0 && number <= range.1).then_some(number)
}

fn option_value_is_valid(apply: impl FnOnce(&mut ConnectionOptions)) -> bool {
    let mut probe = ConnectionOptions::default();
    apply(&mut probe);
    probe.validate().is_ok()
}

fn migrate_flag_value(
    options: &mut ConnectionOptions,
    client_os: &mut ClientOs,
    flag: &str,
    value: &str,
) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    match flag {
        "--local-hostname" => {
            if !option_value_is_valid(|probe| probe.local_hostname = value.to_string()) {
                return false;
            }
            options.local_hostname = value.to_string();
            true
        }
        "--interface" => {
            if !option_value_is_valid(|probe| probe.interface = value.to_string()) {
                return false;
            }
            options.interface = value.to_string();
            true
        }
        "--script" => {
            if !option_value_is_valid(|probe| probe.vpnc_script = value.to_string()) {
                return false;
            }
            options.vpnc_script = value.to_string();
            true
        }
        "--csc" => match parse_csc_mode(value) {
            Some(mode) => {
                options.csc = mode;
                true
            }
            None => false,
        },
        "--mtu" | "-m" => match parse_number_in_range(value, MTU_RANGE) {
            Some(parsed) => {
                options.mtu = Some(parsed);
                true
            }
            None => false,
        },
        "--force-dpd" => match parse_number_in_range(value, DPD_RANGE) {
            Some(parsed) => {
                options.dpd_interval = Some(parsed);
                true
            }
            None => false,
        },
        "--reconnect-timeout" => match parse_number_in_range(value, RECONNECT_RANGE) {
            Some(parsed) => {
                options.reconnect_timeout = Some(parsed);
                true
            }
            None => false,
        },
        "--os" => match parse_client_os(value) {
            Some(parsed) => {
                *client_os = parsed;
                true
            }
            None => false,
        },
        "--client-version" => {
            if !option_value_is_valid(|probe| probe.client_version = value.to_string()) {
                return false;
            }
            options.client_version = value.to_string();
            true
        }
        _ => false,
    }
}

#[derive(Debug, Default)]
struct ExtraArgMigration {
    migrated: usize,
    dropped: usize,
}

fn migrate_extra_args(
    options: &mut ConnectionOptions,
    client_os: &mut ClientOs,
) -> ExtraArgMigration {
    let legacy = std::mem::take(&mut options.extra_args);
    let mut remaining = Vec::new();
    let mut result = ExtraArgMigration::default();
    let mut iter = legacy.into_iter().peekable();
    while let Some(arg) = iter.next() {
        let migrated = match arg.as_str() {
            "--disable-ipv6" => {
                options.disable_ipv6 = true;
                true
            }
            "--no-xmlpost" => {
                options.no_xmlpost = true;
                true
            }
            "--no-dtls" => {
                options.no_dtls = true;
                true
            }
            "--ignore-tls-errors" => {
                options.ignore_tls_errors = true;
                true
            }
            "--fix-openssl" => {
                options.fix_openssl = true;
                true
            }
            "-v" => {
                options.verbose = true;
                true
            }
            "--local-hostname"
            | "--interface"
            | "--script"
            | "--csc"
            | "--mtu"
            | "-m"
            | "--force-dpd"
            | "--reconnect-timeout"
            | "--os"
            | "--client-version" => {
                let next_value = iter.peek().filter(|value| !value.starts_with('-')).cloned();
                match next_value {
                    Some(value) => {
                        iter.next();
                        migrate_flag_value(options, client_os, &arg, &value)
                    }
                    None => false,
                }
            }
            _ => {
                let split = arg.split_once('=').filter(|(flag, value)| {
                    !value.is_empty()
                        && matches!(
                            *flag,
                            "--local-hostname"
                                | "--interface"
                                | "--script"
                                | "--csc"
                                | "--mtu"
                                | "-m"
                                | "--force-dpd"
                                | "--reconnect-timeout"
                                | "--os"
                                | "--client-version"
                        )
                });
                match split {
                    Some((flag, value)) => migrate_flag_value(options, client_os, flag, value),
                    None => {
                        remaining.push(arg);
                        continue;
                    }
                }
            }
        };
        if migrated {
            result.migrated += 1;
        } else {
            result.dropped += 1;
        }
    }
    for arg in remaining {
        if validate_extra_arg(&arg).is_ok() {
            options.extra_args.push(arg);
        } else {
            result.dropped += 1;
        }
    }
    result
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("portalis").join("config.toml"))
    }

    pub fn load() -> (Self, Option<String>) {
        let Some(path) = Self::path() else {
            return (
                Self::default(),
                Some("cannot determine the config directory, using defaults".to_string()),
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
                        "could not read {}: {error}. Using defaults",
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
                            "backup saved to {} and the normalized config was saved",
                            backup.display()
                        ),
                        Err(error) => format!(
                            "backup saved to {} but the normalized config could not be saved: {error}",
                            backup.display()
                        ),
                    },
                    // Never replace the user's config when we could not first
                    // preserve its original contents.
                    Err(error) => {
                        format!("could not back up the file: {error}. Normalized config not saved")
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
                        "could not parse {}: {error}. Using defaults ({backup_note})",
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

    // Follow symlinks so saving updates the link target (stow/dotfiles setups); a missing target
    // is still returned so the first save creates it.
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

    // Atomic replace: the temp file is created `create_new` in the same directory, starts owner-
    // only and is removed on any failure.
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

        for profile in &mut self.profiles {
            let migrated = migrate_extra_args(&mut profile.options, &mut profile.client_os);
            if migrated.migrated > 0 {
                report.migrated_extra_args += migrated.migrated;
                report.changed = true;
            }
            if migrated.dropped > 0 {
                report.dropped_extra_args += migrated.dropped;
                report.changed = true;
            }
        }
        if let Some(manual) = &mut self.manual {
            let migrated = migrate_extra_args(&mut manual.options, &mut manual.client_os);
            if migrated.migrated > 0 {
                report.migrated_extra_args += migrated.migrated;
                report.changed = true;
            }
            if migrated.dropped > 0 {
                report.dropped_extra_args += migrated.dropped;
                report.changed = true;
            }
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

    /// True when connection settings come from the ad-hoc manual connection rather than a saved profile.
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
    pub fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> bool {
        let mut options = self.options();
        if !options.remember_gateways(gateways) {
            return false;
        }
        self.set_options(options);
        true
    }

    /// Turn the ad-hoc "No profile" connection into a new saved profile and activate it.
    pub fn save_manual_as_profile(&mut self, name: &str) -> Result<(), String> {
        let manual = self.manual.clone().unwrap_or_default();
        self.add_profile(name.to_string(), String::new())?;
        let profile = self.ensure_profile();
        manual.apply_to(profile);
        Ok(())
    }

    /// A free profile name for "Save as profile".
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

    // An empty gateway means the portal host (single-host deployments).
    /// Gateway to use in direct mode.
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
                ConnectMode::Portal => "portal is empty. Press 'p' to configure it".to_string(),
                ConnectMode::Gateway => {
                    "gateway is empty. Press 'g' to configure it or pass --gateway".to_string()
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
mod tests;
