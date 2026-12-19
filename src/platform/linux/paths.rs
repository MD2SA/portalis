//! Pure Linux path resolution for config, cache, logs and gpclient lock files.
//!

use std::path::PathBuf;

use crate::platform::EnvSnapshot;

const APP_DIR: &str = "portalis";
const CONFIG_FILE: &str = "config.toml";
const GPCLIENT_LOG_FILE: &str = "gpclient.log";
const DIAGNOSTICS_FILE: &str = "diagnostics.txt";
const GPAUTH_APP_ID: &str = "com.yuezk.gpauth";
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

    /// Resolve paths using the current process environment, falling back to the user database (`dirs::home_dir`) when `HOME` is unset.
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
    pub fn gpauth_data_dir(&self) -> Option<PathBuf> {
        self.data_home().map(|home| home.join(GPAUTH_APP_ID))
    }

    /// gpauth's embedded-browser cache: `$XDG_CACHE_HOME/com.yuezk.gpauth`.
    pub fn gpauth_cache_dir(&self) -> Option<PathBuf> {
        self.cache_home().map(|home| home.join(GPAUTH_APP_ID))
    }

    /// gpclient's remembered portal cookie for this user:
    pub fn gpclient_cookie_cache_file(&self) -> Option<PathBuf> {
        self.config_home()
            .map(|home| home.join("gpclient").join("cookie.json"))
    }

    /// `$XDG_CONFIG_HOME/portalis` or `~/.config/portalis`.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_home().map(|home| home.join(APP_DIR))
    }

    /// `.../portalis/config.toml`.
    pub fn config_file(&self) -> Option<PathBuf> {
        self.config_dir().map(|dir| dir.join(CONFIG_FILE))
    }

    /// `$XDG_CACHE_HOME/portalis` or `~/.cache/portalis`.
    pub fn cache_dir(&self) -> Option<PathBuf> {
        self.cache_home().map(|home| home.join(APP_DIR))
    }

    /// `.../portalis/gpclient.log`.
    pub fn gpclient_log_file(&self) -> Option<PathBuf> {
        self.cache_dir().map(|dir| dir.join(GPCLIENT_LOG_FILE))
    }

    /// `.../portalis/diagnostics.txt`.
    pub fn diagnostics_file(&self) -> Option<PathBuf> {
        self.cache_dir().map(|dir| dir.join(DIAGNOSTICS_FILE))
    }

    // The service log is in a root-owned directory and is reached through `collect-log` instead.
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

    // XDG_DOWNLOAD_DIR normally lives in `user-dirs.dirs`; pass it through `download_dir_with` to
    // honour that file.
    pub fn download_dir(&self) -> Option<PathBuf> {
        let user_dirs = self
            .config_home()
            .and_then(|home| std::fs::read_to_string(home.join("user-dirs.dirs")).ok());
        self.download_dir_with(user_dirs.as_deref())
    }

    /// Pure variant of [`Self::download_dir`] with injected `user-dirs.dirs` contents.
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

    /// Explicit lock file override from `PORTALIS_GPCLIENT_LOCK`, if set and non-empty.
    pub fn gpclient_lock_override(&self) -> Option<PathBuf> {
        self.env
            .get_nonempty("PORTALIS_GPCLIENT_LOCK")
            .map(PathBuf::from)
    }

    /// Candidate gpclient lock files in lookup order, deduplicated:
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

    /// First lock candidate (the override when set, otherwise `/run/gpclient.lock`).
    pub fn primary_gpclient_lock(&self) -> Option<PathBuf> {
        self.gpclient_lock_candidates().into_iter().next()
    }
}

impl Default for PlatformPaths {
    fn default() -> Self {
        Self::from_env()
    }
}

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
mod tests;
