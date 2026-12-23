use crate::platform::{EnvSnapshot, Platform, ToolId};
use std::sync::{Arc, Mutex};

use super::{GpclientBackend, OfficialBackend, Snapshot, VpnBackend};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Official,
    Gpclient,
    None,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::Official => "official globalprotect CLI",
            Backend::Gpclient => "gpclient (openconnect)",
            Backend::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendPreference {
    Auto,
    Official,
    Gpclient,
}

impl BackendPreference {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "official" => Self::Official,
            "gpclient" => Self::Gpclient,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Official => "official",
            Self::Gpclient => "gpclient",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Official => "official only",
            Self::Gpclient => "gpclient only",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Official,
            Self::Official => Self::Gpclient,
            Self::Gpclient => Self::Auto,
        }
    }
}

fn select_backend(preference: BackendPreference, official: bool, gpclient: bool) -> Backend {
    match preference {
        BackendPreference::Auto if official => Backend::Official,
        BackendPreference::Auto if gpclient => Backend::Gpclient,
        BackendPreference::Official if official => Backend::Official,
        BackendPreference::Gpclient if gpclient => Backend::Gpclient,
        _ => Backend::None,
    }
}

pub fn detect_backend_with(platform: &Platform, preference: BackendPreference) -> Backend {
    let official = platform.tools.is_available(ToolId::Globalprotect);
    let gpclient = platform.tools.is_available(ToolId::Gpclient)
        && platform.tools.is_available(ToolId::Gpauth);
    select_backend(preference, official, gpclient)
}

pub(crate) struct BackendCatalog {
    platform: Arc<Platform>,
    official: OfficialBackend,
    gpclient: GpclientBackend,
}

impl BackendCatalog {
    pub(crate) fn new(platform: Arc<Platform>) -> Self {
        let official = OfficialBackend::new(Arc::clone(&platform));
        let gpclient = GpclientBackend::new(Arc::clone(&platform));
        Self {
            platform,
            official,
            gpclient,
        }
    }

    #[cfg(test)]
    pub(super) fn platform(&self) -> &Arc<Platform> {
        &self.platform
    }

    pub(crate) fn official(&self) -> &OfficialBackend {
        &self.official
    }

    pub(crate) fn gpclient(&self) -> &GpclientBackend {
        &self.gpclient
    }

    pub(crate) fn detect(&self, preference: BackendPreference) -> Backend {
        detect_backend_with(&self.platform, preference)
    }

    pub(crate) fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

#[derive(Clone)]
pub struct BackendSet {
    official: Arc<dyn VpnBackend>,
    gpclient: Arc<dyn VpnBackend>,
}

impl BackendSet {
    pub fn new(official: Arc<dyn VpnBackend>, gpclient: Arc<dyn VpnBackend>) -> Self {
        Self { official, gpclient }
    }

    pub fn from_platform(platform: Arc<Platform>) -> Self {
        Self::new(
            Arc::new(OfficialBackend::new(Arc::clone(&platform))),
            Arc::new(GpclientBackend::new(platform)),
        )
    }

    pub fn system() -> Self {
        Self::from_platform(default_platform())
    }

    pub fn official(&self) -> &Arc<dyn VpnBackend> {
        &self.official
    }

    pub fn gpclient(&self) -> &Arc<dyn VpnBackend> {
        &self.gpclient
    }

    pub fn detect(&self, preference: BackendPreference) -> Backend {
        select_backend(
            preference,
            self.official.is_installed(),
            self.gpclient.is_installed(),
        )
    }

    pub fn snapshot(&self, preference: BackendPreference) -> Snapshot {
        match self.detect(preference) {
            Backend::Official => self.official.snapshot(),
            Backend::Gpclient => self.gpclient.snapshot(),
            Backend::None => Snapshot::not_installed(preference),
        }
    }
}

static DEFAULT_PLATFORM: Mutex<Option<(EnvSnapshot, Arc<Platform>)>> = Mutex::new(None);

pub fn default_platform() -> Arc<Platform> {
    let env = EnvSnapshot::from_process();
    let mut guard = DEFAULT_PLATFORM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_env, platform)) = guard.as_ref() {
        if cached_env == &env {
            return Arc::clone(platform);
        }
    }
    let platform = Arc::new(Platform::detect_linux_with_env(env.clone()));
    *guard = Some((env, Arc::clone(&platform)));
    Arc::clone(&platform)
}

pub fn refresh_default_platform() -> Arc<Platform> {
    let env = EnvSnapshot::from_process();
    let platform = Arc::new(Platform::detect_linux_with_env(env.clone()));
    let mut guard = DEFAULT_PLATFORM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some((env, Arc::clone(&platform)));
    Arc::clone(&platform)
}

pub(crate) fn default_catalog() -> BackendCatalog {
    BackendCatalog::new(default_platform())
}
