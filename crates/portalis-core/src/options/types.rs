use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownGateway {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub address: String,
}

impl KnownGateway {
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() || self.name == self.address {
            self.address.clone()
        } else {
            format!("{} ({})", self.name, self.address)
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CscMode {
    #[default]
    Auto,
    Yes,
    No,
}

impl CscMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Yes, Self::No];

    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Yes => "yes",
            Self::No => "no",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Yes => "Always",
            Self::No => "Never",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthBrowser {
    #[default]
    Auto,
    Default,
    Chrome,
    Firefox,
    Embedded,
}

impl AuthBrowser {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Default,
        Self::Chrome,
        Self::Firefox,
        Self::Embedded,
    ];

    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Default => "default",
            Self::Chrome => "chrome",
            Self::Firefox => "firefox",
            Self::Embedded => "embedded",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Default => "System default",
            Self::Chrome => "Chrome",
            Self::Firefox => "Firefox",
            Self::Embedded => "Built-in window",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    #[default]
    Sso,
    Password,
}

impl AuthMethod {
    pub const ALL: [Self; 2] = [Self::Sso, Self::Password];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sso => "Browser (SSO)",
            Self::Password => "Username and password",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ConnectionOptions {
    #[serde(skip_serializing_if = "is_false")]
    pub hip: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hip_script: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub certificate: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ssl_key: String,
    #[serde(skip_serializing_if = "is_false")]
    pub ignore_tls_errors: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtu: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpd_interval: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_timeout: Option<u32>,
    #[serde(skip_serializing_if = "is_false")]
    pub no_dtls: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub disable_ipv6: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub no_xmlpost: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub local_hostname: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub interface: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vpnc_script: String,
    #[serde(skip_serializing_if = "is_default")]
    pub csc: CscMode,
    #[serde(skip_serializing_if = "is_false")]
    pub verbose: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub browser: AuthBrowser,
    #[serde(skip_serializing_if = "is_false")]
    pub fix_openssl: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub auth_method: AuthMethod,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub selected_gateway: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_gateways: Vec<KnownGateway>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionField {
    HipScript,
    Certificate,
    SslKey,
    ClientVersion,
    Mtu,
    DpdInterval,
    ReconnectTimeout,
    LocalHostname,
    Interface,
    VpncScript,
    ExtraArgs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionError {
    pub field: OptionField,
    pub message: String,
}

impl OptionError {
    pub(super) fn new(field: OptionField, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OptionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
