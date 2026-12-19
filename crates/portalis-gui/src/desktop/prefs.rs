//! Desktop-only preferences (theme, tray, notifications, launch behaviour).
//!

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
    /// Native desktop notifications for connection changes.
    pub(crate) notifications: bool,
    /// Closing Home hides it to the tray.
    pub(crate) keep_in_tray: Option<bool>,
    /// Launch without opening Home (only honoured when the tray is visible).
    pub(crate) start_minimized: bool,
    /// Connect the active profile right after launch.
    pub(crate) connect_on_launch: bool,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            notifications: true,
            keep_in_tray: None,
            start_minimized: false,
            connect_on_launch: false,
        }
    }
}

impl DesktopPrefs {
    /// Effective "Keep running in tray" for the current session.
    pub(crate) fn keep_in_tray(&self, tray_available: bool) -> bool {
        tray_available && self.keep_in_tray.unwrap_or(true)
    }

    /// Start hidden only when there is a tray icon to bring the window back.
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

    /// Write through a temporary file and rename, like the main config.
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
        };
        prefs.save_to(&path).unwrap();
        assert_eq!(DesktopPrefs::load_from(&path), prefs);

        fs::write(&path, "theme = \"dark\"\n").unwrap();
        let partial = DesktopPrefs::load_from(&path);
        assert_eq!(partial.theme, ThemeMode::Dark);
        assert!(partial.notifications);

        fs::write(&path, "not toml {").unwrap();
        assert_eq!(DesktopPrefs::load_from(&path), DesktopPrefs::default());
        let _ = fs::remove_dir_all(&dir);
    }
}
