//! Pure Linux path resolution for config, cache, logs and gpclient lock files.
//!
//! No directories or files are created here. Paths follow the XDG base
//! directory specification with the same `~/.config/gp-tui` and
//! `~/.cache/gp-tui` layout the terminal UI used.

use std::path::PathBuf;

use crate::platform::EnvSnapshot;

const APP_DIR: &str = "gp-tui";
const CONFIG_FILE: &str = "config.toml";
const GPCLIENT_LOG_FILE: &str = "gpclient.log";
const DIAGNOSTICS_FILE: &str = "diagnostics.txt";
/// Application id gpauth (globalprotect-openconnect) uses for its data dirs.
const GPAUTH_APP_ID: &str = "com.yuezk.gpauth";
/// Per-user directory where the official GlobalProtect agent (PanGPA) writes
/// its logs.
const OFFICIAL_LOG_DIR: &str = ".GlobalProtect";
const OFFICIAL_LOG_FILES: &[&str] = &["PanGPA.log"];
const DEFAULT_LOCK_PATHS: &[&str] = &["/run/gpclient.lock", "/var/run/gpclient.lock"];

/// Resolved platform paths with injectable environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformPaths {
    env: EnvSnapshot,
}

impl PlatformPaths {
    /// Resolve paths against an injected environment snapshot.
    pub fn new(env: EnvSnapshot) -> Self {
        Self { env }
    }

    /// Resolve paths using the current process environment, falling back to
    /// the user database (`dirs::home_dir`) when `HOME` is unset.
    pub fn from_env() -> Self {
        let mut env = EnvSnapshot::from_process();
        if env.get_nonempty("HOME").is_none() {
            if let Some(home) = dirs::home_dir() {
                env.set("HOME", home);
            }
        }
        Self::new(env)
    }

    /// Environment snapshot used for resolution.
    pub fn env(&self) -> &EnvSnapshot {
        &self.env
    }

    fn home_dir(&self) -> Option<PathBuf> {
        let home = self.env.get_nonempty("HOME")?;
        Some(PathBuf::from(home))
    }

    fn xdg_dir(&self, variable: &str) -> Option<PathBuf> {
        let value = self.env.get_nonempty(variable)?;
        let path = PathBuf::from(value);
        // The XDG spec says relative values must be ignored.
        path.is_absolute().then_some(path)
    }

    fn config_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_CONFIG_HOME")
            .or_else(|| self.home_dir().map(|home| home.join(".config")))
    }

    fn cache_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_CACHE_HOME")
            .or_else(|| self.home_dir().map(|home| home.join(".cache")))
    }

    fn data_home(&self) -> Option<PathBuf> {
        self.xdg_dir("XDG_DATA_HOME")
            .or_else(|| self.home_dir().map(|home| home.join(".local/share")))
    }

    /// gpauth's embedded-browser profile (cookies, local storage):
    /// `$XDG_DATA_HOME/com.yuezk.gpauth`.
    pub fn gpauth_data_dir(&self) -> Option<PathBuf> {
        self.data_home().map(|home| home.join(GPAUTH_APP_ID))
    }

    /// gpauth's embedded-browser cache: `$XDG_CACHE_HOME/com.yuezk.gpauth`.
    pub fn gpauth_cache_dir(&self) -> Option<PathBuf> {
        self.cache_home().map(|home| home.join(GPAUTH_APP_ID))
    }

    /// gpclient's remembered portal cookie for this user:
    /// `$XDG_CONFIG_HOME/gpclient/cookie.json`.
    pub fn gpclient_cookie_cache_file(&self) -> Option<PathBuf> {
        self.config_home()
            .map(|home| home.join("gpclient").join("cookie.json"))
    }

    /// `$XDG_CONFIG_HOME/gp-tui` or `~/.config/gp-tui`.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_home().map(|home| home.join(APP_DIR))
    }

    /// `.../gp-tui/config.toml`.
    pub fn config_file(&self) -> Option<PathBuf> {
        self.config_dir().map(|dir| dir.join(CONFIG_FILE))
    }

    /// `$XDG_CACHE_HOME/gp-tui` or `~/.cache/gp-tui`.
    pub fn cache_dir(&self) -> Option<PathBuf> {
        self.cache_home().map(|home| home.join(APP_DIR))
    }

    /// `.../gp-tui/gpclient.log`.
    pub fn gpclient_log_file(&self) -> Option<PathBuf> {
        self.cache_dir().map(|dir| dir.join(GPCLIENT_LOG_FILE))
    }

    /// `.../gp-tui/diagnostics.txt`.
    pub fn diagnostics_file(&self) -> Option<PathBuf> {
        self.cache_dir().map(|dir| dir.join(DIAGNOSTICS_FILE))
    }

    /// User-readable logs of the official GlobalProtect agent
    /// (`~/.GlobalProtect/PanGPA.log`). The service log lives in a root-owned
    /// directory and is reached through `collect-log` instead.
    pub fn official_log_files(&self) -> Vec<PathBuf> {
        self.home_dir()
            .map(|home| {
                OFFICIAL_LOG_FILES
                    .iter()
                    .map(|name| home.join(OFFICIAL_LOG_DIR).join(name))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Where exported files go when no save dialog is available:
    /// `$XDG_DOWNLOAD_DIR`, then `~/Downloads`, then `$HOME`.
    ///
    /// `XDG_DOWNLOAD_DIR` is normally defined in `user-dirs.dirs`; callers that
    /// want that file honoured should pass it through [`Self::download_dir_with`].
    pub fn download_dir(&self) -> Option<PathBuf> {
        let user_dirs = self
            .config_home()
            .and_then(|home| std::fs::read_to_string(home.join("user-dirs.dirs")).ok());
        self.download_dir_with(user_dirs.as_deref())
    }

    /// Pure variant of [`Self::download_dir`] with the `user-dirs.dirs`
    /// content injected.
    pub fn download_dir_with(&self, user_dirs: Option<&str>) -> Option<PathBuf> {
        if let Some(path) = self.xdg_dir("XDG_DOWNLOAD_DIR") {
            return Some(path);
        }
        let home = self.home_dir()?;
        if let Some(path) =
            user_dirs.and_then(|text| parse_user_dir(text, "XDG_DOWNLOAD_DIR", &home))
        {
            return Some(path);
        }
        Some(home.join("Downloads"))
    }

    /// Explicit lock file override from `GP_TUI_GPCLIENT_LOCK`, if set and
    /// non-empty.
    pub fn gpclient_lock_override(&self) -> Option<PathBuf> {
        self.env
            .get_nonempty("GP_TUI_GPCLIENT_LOCK")
            .map(PathBuf::from)
    }

    /// Candidate gpclient lock files in lookup order, deduplicated:
    /// override, `/run/gpclient.lock`, `/var/run/gpclient.lock`.
    pub fn gpclient_lock_candidates(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(override_path) = self.gpclient_lock_override() {
            candidates.push(override_path);
        }
        for path in DEFAULT_LOCK_PATHS {
            let path = PathBuf::from(path);
            if !candidates.iter().any(|existing| existing == &path) {
                candidates.push(path);
            }
        }
        candidates
    }

    /// First lock candidate (the override when set, otherwise
    /// `/run/gpclient.lock`).
    pub fn primary_gpclient_lock(&self) -> Option<PathBuf> {
        self.gpclient_lock_candidates().into_iter().next()
    }
}

impl Default for PlatformPaths {
    fn default() -> Self {
        Self::from_env()
    }
}

/// Parse one `KEY="$HOME/dir"` entry of `user-dirs.dirs`.
fn parse_user_dir(text: &str, key: &str, home: &std::path::Path) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
        let value = value.trim().trim_matches('"');
        let path = if let Some(rest) = value.strip_prefix("$HOME") {
            home.join(rest.trim_start_matches('/'))
        } else {
            PathBuf::from(value)
        };
        // `XDG_DOWNLOAD_DIR="$HOME/"` means "disabled": fall back.
        (path.is_absolute() && path != home).then_some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_backend_credential_locations() {
        let xdg = PlatformPaths::new(
            EnvSnapshot::new()
                .with("XDG_DATA_HOME", "/x/data")
                .with("XDG_CACHE_HOME", "/x/cache")
                .with("XDG_CONFIG_HOME", "/x/config"),
        );
        assert_eq!(
            xdg.gpauth_data_dir(),
            Some(PathBuf::from("/x/data/com.yuezk.gpauth"))
        );
        assert_eq!(
            xdg.gpauth_cache_dir(),
            Some(PathBuf::from("/x/cache/com.yuezk.gpauth"))
        );
        assert_eq!(
            xdg.gpclient_cookie_cache_file(),
            Some(PathBuf::from("/x/config/gpclient/cookie.json"))
        );
        let home = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/u"));
        assert_eq!(
            home.gpauth_data_dir(),
            Some(PathBuf::from("/home/u/.local/share/com.yuezk.gpauth"))
        );
        assert_eq!(
            PlatformPaths::new(EnvSnapshot::new()).gpauth_data_dir(),
            None
        );
    }

    #[test]
    fn resolves_xdg_directories_with_config_cache_and_files() {
        let env = EnvSnapshot::new()
            .with("XDG_CONFIG_HOME", "/tmp/xdg-config")
            .with("XDG_CACHE_HOME", "/tmp/xdg-cache");
        let paths = PlatformPaths::new(env);
        assert_eq!(
            paths.config_dir(),
            Some(PathBuf::from("/tmp/xdg-config/gp-tui"))
        );
        assert_eq!(
            paths.config_file(),
            Some(PathBuf::from("/tmp/xdg-config/gp-tui/config.toml"))
        );
        assert_eq!(
            paths.cache_dir(),
            Some(PathBuf::from("/tmp/xdg-cache/gp-tui"))
        );
        assert_eq!(
            paths.gpclient_log_file(),
            Some(PathBuf::from("/tmp/xdg-cache/gp-tui/gpclient.log"))
        );
        assert_eq!(
            paths.diagnostics_file(),
            Some(PathBuf::from("/tmp/xdg-cache/gp-tui/diagnostics.txt"))
        );
    }

    #[test]
    fn falls_back_to_home_config_and_cache() {
        let paths = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/alice"));
        assert_eq!(
            paths.config_file(),
            Some(PathBuf::from("/home/alice/.config/gp-tui/config.toml"))
        );
        assert_eq!(
            paths.gpclient_log_file(),
            Some(PathBuf::from("/home/alice/.cache/gp-tui/gpclient.log"))
        );
    }

    #[test]
    fn ignores_relative_xdg_directories() {
        let env = EnvSnapshot::new()
            .with("HOME", "/home/alice")
            .with("XDG_CONFIG_HOME", "relative/config")
            .with("XDG_CACHE_HOME", "./relative-cache");
        let paths = PlatformPaths::new(env);
        assert_eq!(
            paths.config_dir(),
            Some(PathBuf::from("/home/alice/.config/gp-tui"))
        );
        assert_eq!(
            paths.cache_dir(),
            Some(PathBuf::from("/home/alice/.cache/gp-tui"))
        );
    }

    #[test]
    fn missing_home_and_xdg_return_none() {
        let paths = PlatformPaths::new(EnvSnapshot::new());
        assert_eq!(paths.config_dir(), None);
        assert_eq!(paths.config_file(), None);
        assert_eq!(paths.cache_dir(), None);
        assert_eq!(paths.gpclient_log_file(), None);
        assert_eq!(paths.diagnostics_file(), None);
    }

    #[test]
    fn lock_candidates_use_override_first_and_dedup() {
        let default_paths = PlatformPaths::new(EnvSnapshot::new());
        assert_eq!(
            default_paths.gpclient_lock_candidates(),
            vec![
                PathBuf::from("/run/gpclient.lock"),
                PathBuf::from("/var/run/gpclient.lock"),
            ]
        );
        assert_eq!(default_paths.gpclient_lock_override(), None);

        let custom =
            PlatformPaths::new(EnvSnapshot::new().with("GP_TUI_GPCLIENT_LOCK", "/tmp/custom.lock"));
        assert_eq!(
            custom.gpclient_lock_candidates(),
            vec![
                PathBuf::from("/tmp/custom.lock"),
                PathBuf::from("/run/gpclient.lock"),
                PathBuf::from("/var/run/gpclient.lock"),
            ]
        );
        assert_eq!(
            custom.primary_gpclient_lock(),
            Some(PathBuf::from("/tmp/custom.lock"))
        );

        let deduped = PlatformPaths::new(
            EnvSnapshot::new().with("GP_TUI_GPCLIENT_LOCK", "/run/gpclient.lock"),
        );
        assert_eq!(
            deduped.gpclient_lock_candidates(),
            vec![
                PathBuf::from("/run/gpclient.lock"),
                PathBuf::from("/var/run/gpclient.lock"),
            ]
        );

        let empty = PlatformPaths::new(EnvSnapshot::new().with("GP_TUI_GPCLIENT_LOCK", ""));
        assert_eq!(empty.gpclient_lock_override(), None);
        assert_eq!(empty.gpclient_lock_candidates().len(), 2);
    }

    #[test]
    fn paths_are_pure_and_do_not_create_directories() {
        let dir = crate::platform::linux::test_support::TempDir::new("paths-pure");
        let root = dir.path();
        let env = EnvSnapshot::new()
            .with("HOME", root.join("home"))
            .with("XDG_CONFIG_HOME", root.join("cfg"))
            .with("XDG_CACHE_HOME", root.join("cache"));
        let paths = PlatformPaths::new(env);
        let _ = paths.config_file();
        let _ = paths.gpclient_log_file();
        let _ = paths.diagnostics_file();
        assert!(!root.join("home").exists());
        assert!(!root.join("cfg").exists());
        assert!(!root.join("cache").exists());
    }

    #[test]
    fn official_logs_and_download_dir_resolve_from_home() {
        let paths = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/alice"));
        assert_eq!(
            paths.official_log_files(),
            vec![PathBuf::from("/home/alice/.GlobalProtect/PanGPA.log")]
        );
        assert_eq!(
            paths.download_dir_with(None),
            Some(PathBuf::from("/home/alice/Downloads"))
        );
        let user_dirs = "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        assert_eq!(
            paths.download_dir_with(Some(user_dirs)),
            Some(PathBuf::from("/home/alice/Téléchargements"))
        );
        assert_eq!(
            paths.download_dir_with(Some("XDG_DOWNLOAD_DIR=\"$HOME/\"")),
            Some(PathBuf::from("/home/alice/Downloads"))
        );

        let env_override = PlatformPaths::new(
            EnvSnapshot::new()
                .with("HOME", "/home/alice")
                .with("XDG_DOWNLOAD_DIR", "/data/dl"),
        );
        assert_eq!(
            env_override.download_dir_with(Some(user_dirs)),
            Some(PathBuf::from("/data/dl"))
        );

        let empty = PlatformPaths::new(EnvSnapshot::new());
        assert!(empty.official_log_files().is_empty());
        assert_eq!(empty.download_dir_with(None), None);
    }
}
