//! Profiles and the on-disk config file.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn default_backend() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub portal: String,
    #[serde(default)]
    pub username: String,
    #[serde(default = "default_backend")]
    pub backend: String,
}

impl Profile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            portal: String::new(),
            username: String::new(),
            backend: default_backend(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub profiles: Vec<Profile>,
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
            notes.push("migrated legacy settings to profile 'default'".to_string());
        }
        if !self.legacy_discarded.is_empty() {
            notes.push(format!(
                "ignored legacy {} because profiles are defined",
                self.legacy_discarded.join("/")
            ));
        }
        if self.dropped_profiles > 0 {
            notes.push(format!(
                "removed {} profile(s) with an empty name",
                self.dropped_profiles
            ));
        }
        if self.duplicate_profiles > 0 {
            notes.push(format!(
                "removed {} duplicate profile(s)",
                self.duplicate_profiles
            ));
        }
        if self.lost_profiles {
            notes.push("no usable profiles remained".to_string());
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
        let contents = match std::fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Self::with_source(path), None);
            }
            Err(error) => {
                return (
                    Self::with_source(path),
                    Some(format!(
                        "could not read {}: {error}; using defaults",
                        path.display()
                    )),
                );
            }
        };

        match toml::from_str::<Self>(&contents) {
            Ok(mut config) => {
                config.source = Some(path.to_path_buf());
                let migration = config.migrate();
                if !migration.changed {
                    return (config, None);
                }
                let backup_note = Self::backup(path);
                let save_note = match config.save_to(path) {
                    Ok(()) => "normalized config saved".to_string(),
                    Err(error) => format!("could not save normalized config: {error}"),
                };
                (
                    config,
                    Some(format!(
                        "{} ({}); {}; {}",
                        migration.describe(),
                        path.display(),
                        backup_note,
                        save_note
                    )),
                )
            }
            Err(error) => {
                let backup_note = Self::backup(path);
                (
                    Self::with_source(path),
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

    fn backup(path: &Path) -> String {
        let backup = path.with_extension("toml.bak");
        match std::fs::copy(path, &backup) {
            Ok(_) => format!("backup saved to {}", backup.display()),
            Err(error) => format!("could not back up the file: {error}"),
        }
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
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let mut config = self.clone();
        config.migrate();
        let contents = toml::to_string_pretty(&config)?;
        let temp = path.with_extension("toml.tmp");
        if let Err(error) = std::fs::write(&temp, contents) {
            let _ = std::fs::remove_file(&temp);
            return Err(error).with_context(|| format!("writing {}", temp.display()));
        }
        if let Err(error) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(error).with_context(|| format!("replacing {}", path.display()));
        }
        Ok(())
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
                username: self.legacy_username.clone(),
                backend,
            });
            self.active = "default".to_string();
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

    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| profile.name == self.active)
    }

    pub fn ensure_profile(&mut self) -> &mut Profile {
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
        self.active_profile()
            .map(|profile| profile.portal.as_str())
            .unwrap_or("")
    }

    pub fn username(&self) -> &str {
        self.active_profile()
            .map(|profile| profile.username.as_str())
            .unwrap_or("")
    }

    pub fn backend(&self) -> &str {
        self.active_profile()
            .map(|profile| profile.backend.as_str())
            .unwrap_or("auto")
    }

    pub fn set_portal(&mut self, portal: String) {
        self.ensure_profile().portal = portal;
    }

    pub fn set_username(&mut self, username: String) {
        self.ensure_profile().username = username;
    }

    pub fn set_backend(&mut self, backend: String) {
        self.ensure_profile().backend = backend;
    }

    pub fn select_profile(&mut self, name: &str) -> bool {
        if self.profiles.iter().any(|profile| profile.name == name) {
            self.active = name.to_string();
            true
        } else {
            false
        }
    }

    pub fn unique_profile_name(&self) -> String {
        let mut index = 1;
        loop {
            let name = format!("profile-{index}");
            if !self.profiles.iter().any(|profile| profile.name == name) {
                return name;
            }
            index += 1;
        }
    }

    pub fn add_profile(&mut self, name: String, portal: String) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("profile name cannot be empty".to_string());
        }
        if self.profiles.iter().any(|profile| profile.name == name) {
            return Err(format!("profile '{name}' already exists"));
        }
        self.profiles.push(Profile {
            name: name.clone(),
            portal,
            username: String::new(),
            backend: default_backend(),
        });
        self.active = name;
        Ok(())
    }

    pub fn rename_profile(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("profile name cannot be empty".to_string());
        }
        if new != old && self.profiles.iter().any(|profile| profile.name == new) {
            return Err(format!("profile '{new}' already exists"));
        }
        let Some(profile) = self.profiles.iter_mut().find(|profile| profile.name == old) else {
            return Err(format!("profile '{old}' not found"));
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
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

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
        assert!(warning.contains("no usable profiles"));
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
        assert!(!path.with_extension("toml.tmp").exists());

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
        assert!(!path.with_extension("toml.tmp").exists());

        cleanup_dir(&dir);
    }
}
