use super::*;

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

// Kept separate from `Profile` so a CLI override is never mistaken for a saved config change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectTarget {
    pub mode: ConnectMode,
    pub host: String,
    pub username: String,
    pub client_os: ClientOs,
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
    #[serde(default, skip_serializing_if = "SessionSettings::is_default")]
    pub session: SessionSettings,
    #[serde(default, rename = "portal", skip_serializing_if = "String::is_empty")]
    pub(super) legacy_portal: String,
    #[serde(default, rename = "username", skip_serializing_if = "String::is_empty")]
    pub(super) legacy_username: String,
    #[serde(default, rename = "backend", skip_serializing_if = "String::is_empty")]
    pub(super) legacy_backend: String,
    #[serde(skip)]
    pub(super) source: Option<PathBuf>,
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
