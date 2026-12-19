// Kept in `gui.toml` so the file the engine reads is never touched.
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::components::theme::ThemeMode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DesktopPrefs {
    pub(crate) theme: ThemeMode,
    pub(crate) notifications: bool,
    pub(crate) keep_in_tray: Option<bool>,
    pub(crate) start_minimized: bool,
    pub(crate) connect_on_launch: bool,
    pub(crate) check_for_updates: bool,
    pub(crate) last_update_check: Option<u64>,
    pub(crate) dismissed_update: Option<String>,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            notifications: true,
            keep_in_tray: None,
            start_minimized: false,
            connect_on_launch: false,
            check_for_updates: true,
            last_update_check: None,
            dismissed_update: None,
        }
    }
}

impl DesktopPrefs {
    pub(crate) fn keep_in_tray(&self, tray_available: bool) -> bool {
        tray_available && self.keep_in_tray.unwrap_or(true)
    }

    pub(crate) fn start_hidden(&self, tray_available: bool) -> bool {
        tray_available && self.start_minimized
    }

    pub(crate) fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("portalis").join("gui.toml"))
    }

    pub(crate) fn load() -> Self {
        Self::path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    pub(crate) fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("No config directory is available")?;
        self.save_to(&path)
    }

    pub(crate) fn save_to(&self, path: &Path) -> Result<(), String> {
        let text = toml::to_string_pretty(self).map_err(|error| error.to_string())?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|error| format!("Could not save: {error}"))?;
        }
        let tmp = path.with_extension("toml.tmp");
        let write = || -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp, path)
        };
        write().map_err(|error| {
            let _ = fs::remove_file(&tmp);
            format!("Could not save desktop preferences: {error}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("portalis-prefs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn notification_preferences_default_on_off() {
        let prefs = DesktopPrefs::default();
        assert!(prefs.notifications);
        assert!(prefs.check_for_updates);
        assert_eq!(prefs.last_update_check, None);
        assert_eq!(prefs.dismissed_update, None);
    }

    #[test]
    fn keep_in_tray_defaults_on_only_with_a_tray() {
        let prefs = DesktopPrefs::default();
        assert!(prefs.keep_in_tray(true));
        assert!(!prefs.keep_in_tray(false));

        let off = DesktopPrefs {
            keep_in_tray: Some(false),
            ..DesktopPrefs::default()
        };
        assert!(!off.keep_in_tray(true));

        let on = DesktopPrefs {
            keep_in_tray: Some(true),
            ..DesktopPrefs::default()
        };
        assert!(!on.keep_in_tray(false), "no tray means close quits");
    }

    #[test]
    fn start_minimized_needs_a_tray() {
        let prefs = DesktopPrefs {
            start_minimized: true,
            ..DesktopPrefs::default()
        };
        assert!(prefs.start_hidden(true));
        assert!(!prefs.start_hidden(false));
    }

    #[test]
    fn save_and_load_round_trip_and_tolerate_partial_files() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("gui.toml");
        assert_eq!(DesktopPrefs::load_from(&path), DesktopPrefs::default());

        let prefs = DesktopPrefs {
            theme: ThemeMode::Light,
            notifications: false,
            keep_in_tray: Some(false),
            start_minimized: true,
            connect_on_launch: true,
            check_for_updates: false,
            last_update_check: Some(1_700_000_000),
            dismissed_update: Some("0.14.0".to_string()),
        };
        prefs.save_to(&path).unwrap();
        assert_eq!(DesktopPrefs::load_from(&path), prefs);

        fs::write(&path, "theme = \"dark\"\n").unwrap();
        let partial = DesktopPrefs::load_from(&path);
        assert_eq!(partial.theme, ThemeMode::Dark);
        assert!(partial.notifications);
        assert!(partial.check_for_updates);
        assert_eq!(partial.last_update_check, None);
        assert_eq!(partial.dismissed_update, None);

        fs::write(&path, "not toml {").unwrap();
        assert_eq!(DesktopPrefs::load_from(&path), DesktopPrefs::default());
        let _ = fs::remove_dir_all(&dir);
    }
}
