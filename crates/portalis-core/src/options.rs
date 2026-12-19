//! Per-profile connection options for the free (gpclient/gpauth) backend.
//!

// Secrets are deliberately absent: gpclient/gpauth only take a key passphrase as `--key-password`,
// readable by other users via /proc, so encrypted keys are unsupported.
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Upper bounds that keep obviously wrong numbers out of the command line.
pub const MTU_RANGE: (u32, u32) = (576, 9000);
pub const DPD_RANGE: (u32, u32) = (1, 3600);
pub const RECONNECT_RANGE: (u32, u32) = (1, 86_400);

// Extra arguments are an allowlist, never a denylist: gpclient has hidden options
// such as `--csd-wrapper=<script>` that run code as root.
const ALLOWED_EXTRA_ARGS: &[&str] = &["-v", "-vv", "-vvv", "-q", "--hidpi", "--clean"];

/// Installed vpnc-script locations that gpclient may run as root, in the
/// order the helper tries them when no custom script is configured.
pub const VPNC_SCRIPT_ALLOWLIST: &[&str] = &[
    "/usr/libexec/gpclient/vpnc-script",
    "/usr/local/libexec/gpclient/vpnc-script",
    "/etc/vpnc/vpnc-script",
    "/usr/share/vpnc-scripts/vpnc-script",
    "/usr/lib/vpnc-scripts/vpnc-script",
    "/usr/libexec/vpnc-scripts/vpnc-script",
    "/usr/local/sbin/vpnc-script",
    "/usr/sbin/vpnc-script",
];

/// True when a canonical path is an installed vpnc-script or a custom script
/// directly inside `/etc/vpnc/`.
pub fn vpnc_script_path_allowed(path: &Path) -> bool {
    if VPNC_SCRIPT_ALLOWLIST
        .iter()
        .any(|allowed| path == Path::new(allowed))
    {
        return true;
    }
    path.parent() == Some(Path::new("/etc/vpnc"))
        && path
            .file_name()
            .is_some_and(|name| !name.is_empty() && name != "." && name != "..")
}

// Passing these again via extra arguments would break the cookie handoff, tunnel lifecycle or
// gateway selection.
const RESERVED_ARGS: &[&str] = &[
    "--cookie-on-stdin",
    "--passwd-on-stdin",
    "--cookie-only",
    "--cookie-cache",
    "--background",
    "--log-file",
    "--lock-file",
    "--as-gateway",
    "--auto-gateway",
    "--gateway",
    "-g",
    "--browser",
    "--default-browser",
    "--user",
    "-u",
    "--key-password",
    "-p",
    "--hip",
    "--hip-user",
    "--certificate",
    "-c",
    "--sslkey",
    "-k",
    "--os",
    "--client-version",
    "--mtu",
    "-m",
    "--force-dpd",
    "--reconnect-timeout",
    "--no-dtls",
    "--ignore-tls-errors",
    "--fix-openssl",
    "--script-tun",
    "-S",
    "-h",
    "--help",
    "--disable-ipv6",
    "--no-xmlpost",
    "--local-hostname",
    "--interface",
    "-i",
    "--script",
    "-s",
    "--csc",
];

/// A gateway the backend reported for a portal, remembered per profile so the user can pick it on the next connect.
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

/// Client-side checks support (`gpclient --csc`).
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

/// Browser used for SSO sign-in (`gpclient`/`gpauth --browser`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthBrowser {
    #[default]
    Auto,
    Default,
    Chrome,
    Firefox,
}

impl AuthBrowser {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Default, Self::Chrome, Self::Firefox];

    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Default => "default",
            Self::Chrome => "chrome",
            Self::Firefox => "firefox",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Default => "System default",
            Self::Chrome => "Chrome",
            Self::Firefox => "Firefox",
        }
    }
}

/// How the user signs in.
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

/// Options stored per saved profile (and for the ad-hoc "No profile" connection).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ConnectionOptions {
    /// Send a HIP report (`gpclient connect --hip`).
    #[serde(skip_serializing_if = "is_false")]
    pub hip: bool,
    /// Optional custom HIP executable (`--hip=<path>`). Only used with `hip`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hip_script: String,
    /// Client certificate: PKCS#12 (.p12/.pfx) or PEM (`--certificate`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub certificate: String,
    /// Separate PEM private key for a PEM certificate (`--sslkey`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ssl_key: String,
    /// Accept invalid server certificates (`--ignore-tls-errors`). Unsafe.
    #[serde(skip_serializing_if = "is_false")]
    pub ignore_tls_errors: bool,
    /// Client version reported to the server (`--client-version`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub client_version: String,
    /// Requested MTU (`--mtu`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtu: Option<u32>,
    /// Forced dead-peer-detection interval in seconds (`--force-dpd`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpd_interval: Option<u32>,
    /// Reconnect retry timeout in seconds (`--reconnect-timeout`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect_timeout: Option<u32>,
    /// Disable DTLS and ESP (`--no-dtls`).
    #[serde(skip_serializing_if = "is_false")]
    pub no_dtls: bool,
    /// Do not ask for IPv6 connectivity (`--disable-ipv6`).
    #[serde(skip_serializing_if = "is_false")]
    pub disable_ipv6: bool,
    /// Use the legacy non-XML login POST (`--no-xmlpost`).
    #[serde(skip_serializing_if = "is_false")]
    pub no_xmlpost: bool,
    /// Hostname reported to the server (`--local-hostname`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub local_hostname: String,
    /// Tunnel interface name (`--interface`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub interface: String,
    /// Custom vpnc-script that configures routes and DNS (`--script`). Empty uses gpclient's default.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vpnc_script: String,
    /// Client-side checks support (`--csc`).
    #[serde(skip_serializing_if = "is_default")]
    pub csc: CscMode,
    /// Debug-level gpclient logging (`-v`).
    #[serde(skip_serializing_if = "is_false")]
    pub verbose: bool,
    /// Browser used for SSO sign-in (`--browser`).
    #[serde(skip_serializing_if = "is_default")]
    pub browser: AuthBrowser,
    /// Work around the OpenSSL 'unsafe legacy renegotiation' error during sign-in (`gpauth --fix-openssl`).
    #[serde(skip_serializing_if = "is_false")]
    pub fix_openssl: bool,
    /// How the user signs in. Stored only; the password flow is implemented separately.
    #[serde(skip_serializing_if = "is_default")]
    pub auth_method: AuthMethod,
    /// Extra `gpclient connect` arguments, passed verbatim as argv entries (never through a shell).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
    /// Gateway chosen in portal mode (`--gateway`); empty means auto select.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub selected_gateway: String,
    /// Gateways the backend reported for this portal.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_gateways: Vec<KnownGateway>,
}

/// Field an option validation error belongs to.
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
    fn new(field: OptionField, message: impl Into<String>) -> Self {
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

/// Parse an optional positive number typed into a form. Empty means `None`.
pub fn parse_optional_number(
    value: &str,
    range: (u32, u32),
    field: OptionField,
    label: &str,
) -> Result<Option<u32>, OptionError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let number: u32 = value.parse().map_err(|_| {
        OptionError::new(
            field,
            format!(
                "{label} must be a whole number from {} to {}.",
                range.0, range.1
            ),
        )
    })?;
    check_range(number, range, field, label)?;
    Ok(Some(number))
}

fn check_range(
    number: u32,
    range: (u32, u32),
    field: OptionField,
    label: &str,
) -> Result<(), OptionError> {
    if number < range.0 || number > range.1 {
        return Err(OptionError::new(
            field,
            format!("{label} must be between {} and {}.", range.0, range.1),
        ));
    }
    Ok(())
}

/// Split the single-line "extra arguments" field into argv entries.
pub fn split_extra_args(value: &str) -> Vec<String> {
    value.split_whitespace().map(str::to_string).collect()
}

fn flag_name(arg: &str) -> &str {
    arg.split_once('=').map(|(name, _)| name).unwrap_or(arg)
}

/// Validate one entry of `extra_args` against the allowlist.
pub(crate) fn validate_extra_arg(arg: &str) -> Result<(), OptionError> {
    if arg.is_empty() || arg.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(OptionError::new(
            OptionField::ExtraArgs,
            "Extra arguments cannot contain spaces or control characters.",
        ));
    }
    if !arg.starts_with('-') || arg == "-" || arg == "--" {
        return Err(OptionError::new(
            OptionField::ExtraArgs,
            format!("'{arg}' is not an option. Extra arguments must start with '-'."),
        ));
    }
    if ALLOWED_EXTRA_ARGS.contains(&arg) {
        return Ok(());
    }
    let name = flag_name(arg);
    if RESERVED_ARGS.contains(&name) {
        return Err(OptionError::new(
            OptionField::ExtraArgs,
            format!("'{name}' is managed by Portalis and cannot be passed as an extra argument."),
        ));
    }
    if let Some(rest) = arg.strip_prefix('-') {
        if !rest.starts_with('-') {
            if let Some(first) = rest.chars().next() {
                let short = format!("-{first}");
                if RESERVED_ARGS.contains(&short.as_str()) {
                    return Err(OptionError::new(
                        OptionField::ExtraArgs,
                        format!(
                            "'{short}' is managed by Portalis and cannot be passed as an extra argument."
                        ),
                    ));
                }
            }
        }
    }
    Err(OptionError::new(
        OptionField::ExtraArgs,
        format!("'{arg}' is not supported as an extra argument."),
    ))
}

/// True when a file's uid/mode make it safe to execute as root.
pub(crate) fn root_protected(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

fn is_pem_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !(lower.ends_with(".p12") || lower.ends_with(".pfx"))
}

impl ConnectionOptions {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Options that change the connection and that the official GlobalProtect CLI cannot apply.
    pub fn unsupported_by_official(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.hip {
            names.push("HIP report");
        }
        if !self.certificate.trim().is_empty() {
            names.push("client certificate");
        }
        if self.ignore_tls_errors {
            names.push("ignore TLS errors");
        }
        if !self.client_version.trim().is_empty() {
            names.push("client version");
        }
        if self.mtu.is_some() {
            names.push("MTU");
        }
        if self.dpd_interval.is_some() {
            names.push("DPD interval");
        }
        if self.reconnect_timeout.is_some() {
            names.push("reconnect timeout");
        }
        if self.no_dtls {
            names.push("disable DTLS");
        }
        if !self.extra_args.is_empty() {
            names.push("extra arguments");
        }
        if !self.selected_gateway.trim().is_empty() {
            names.push("gateway selection");
        }
        if self.disable_ipv6 {
            names.push("disable IPv6");
        }
        if self.no_xmlpost {
            names.push("disable XML POST");
        }
        if !self.local_hostname.trim().is_empty() {
            names.push("local hostname");
        }
        if !self.interface.trim().is_empty() {
            names.push("interface name");
        }
        if !self.vpnc_script.trim().is_empty() {
            names.push("VPNC script");
        }
        if self.csc != CscMode::Auto {
            names.push("CSC mode");
        }
        if self.verbose {
            names.push("verbose logging");
        }
        if self.browser != AuthBrowser::Auto {
            names.push("browser choice");
        }
        if self.fix_openssl {
            names.push("OpenSSL fix");
        }
        names
    }

    // Run before every connect so a hand-edited config cannot inject unsafe arguments.
    /// Validate values that do not depend on the filesystem.
    pub fn validate(&self) -> Result<(), OptionError> {
        if let Some(mtu) = self.mtu {
            check_range(mtu, MTU_RANGE, OptionField::Mtu, "MTU")?;
        }
        if let Some(dpd) = self.dpd_interval {
            check_range(dpd, DPD_RANGE, OptionField::DpdInterval, "DPD interval")?;
        }
        if let Some(timeout) = self.reconnect_timeout {
            check_range(
                timeout,
                RECONNECT_RANGE,
                OptionField::ReconnectTimeout,
                "Reconnect timeout",
            )?;
        }
        let version = self.client_version.trim();
        if !version.is_empty()
            && !version
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        {
            return Err(OptionError::new(
                OptionField::ClientVersion,
                "Client version may only contain letters, digits, '.', '-' and '_' (e.g. 6.2.4-49).",
            ));
        }
        let local_hostname = self.local_hostname.trim();
        if !local_hostname.is_empty() {
            if local_hostname.len() > 253 {
                return Err(OptionError::new(
                    OptionField::LocalHostname,
                    "Local hostname must be 253 characters or fewer.",
                ));
            }
            if local_hostname.starts_with('-')
                || !local_hostname
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-'))
            {
                return Err(OptionError::new(
                    OptionField::LocalHostname,
                    "Local hostname may only contain letters, digits, '.' and '-' and cannot start with '-'.",
                ));
            }
        }
        let interface = self.interface.trim();
        if !interface.is_empty() {
            if interface.len() > 15 {
                return Err(OptionError::new(
                    OptionField::Interface,
                    "Interface name must be 15 characters or fewer.",
                ));
            }
            if interface.starts_with('-')
                || !interface
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
            {
                return Err(OptionError::new(
                    OptionField::Interface,
                    "Interface name may only contain letters, digits, '_', '.' and '-' and cannot start with '-'.",
                ));
            }
        }
        for (field, value) in [
            (OptionField::HipScript, &self.hip_script),
            (OptionField::Certificate, &self.certificate),
            (OptionField::SslKey, &self.ssl_key),
            (OptionField::VpncScript, &self.vpnc_script),
        ] {
            let value = value.trim();
            if !value.is_empty() && !value.starts_with('/') && !value.starts_with("~/") {
                return Err(OptionError::new(
                    field,
                    "Use an absolute path (starting with / or ~/).",
                ));
            }
        }
        if !self.ssl_key.trim().is_empty() {
            if self.certificate.trim().is_empty() {
                return Err(OptionError::new(
                    OptionField::SslKey,
                    "A private key needs a client certificate.",
                ));
            }
            if !is_pem_path(self.certificate.trim()) {
                return Err(OptionError::new(
                    OptionField::SslKey,
                    "A PKCS#12 bundle already contains its key. Leave the key empty.",
                ));
            }
        }
        for arg in &self.extra_args {
            validate_extra_arg(arg)?;
        }
        Ok(())
    }

    /// [`validate`](Self::validate) plus checks that configured files exist.
    pub fn validate_with_files(&self) -> Result<(), OptionError> {
        self.validate()?;
        if self.hip && !self.hip_script.trim().is_empty() {
            check_executable(
                &expand_home(self.hip_script.trim()),
                OptionField::HipScript,
                "HIP script",
            )?;
        }
        if !self.vpnc_script.trim().is_empty() {
            let path = expand_home(self.vpnc_script.trim());
            check_executable(&path, OptionField::VpncScript, "VPNC script")?;
            let metadata = std::fs::metadata(&path).map_err(|error| {
                OptionError::new(
                    OptionField::VpncScript,
                    format!("VPNC script cannot be read: {error}."),
                )
            })?;
            if !root_protected(metadata.uid(), metadata.mode()) {
                return Err(OptionError::new(
                    OptionField::VpncScript,
                    "The VPNC script runs as root, so it must be owned by root and not writable by other users.",
                ));
            }
            let canonical = std::fs::canonicalize(&path).map_err(|error| {
                OptionError::new(
                    OptionField::VpncScript,
                    format!("VPNC script cannot be resolved: {error}."),
                )
            })?;
            if !vpnc_script_path_allowed(&canonical) {
                return Err(OptionError::new(
                    OptionField::VpncScript,
                    "The VPNC script must be a vpnc-script installed by your system or placed in /etc/vpnc/.",
                ));
            }
        }
        if !self.certificate.trim().is_empty() {
            check_file(
                &expand_home(self.certificate.trim()),
                OptionField::Certificate,
                "Certificate",
            )?;
        }
        if !self.ssl_key.trim().is_empty() {
            check_file(
                &expand_home(self.ssl_key.trim()),
                OptionField::SslKey,
                "Private key",
            )?;
        }
        Ok(())
    }

    /// Record gateways reported by the backend.
    pub fn remember_gateways(&mut self, gateways: &[KnownGateway]) -> bool {
        let mut changed = false;
        for gateway in gateways {
            let address = gateway.address.trim();
            if address.is_empty() {
                continue;
            }
            match self
                .known_gateways
                .iter_mut()
                .find(|known| known.address.eq_ignore_ascii_case(address))
            {
                Some(known) => {
                    if known.name.is_empty() && !gateway.name.is_empty() {
                        known.name = gateway.name.clone();
                        changed = true;
                    }
                }
                None => {
                    self.known_gateways.push(KnownGateway {
                        name: gateway.name.trim().to_string(),
                        address: address.to_string(),
                    });
                    changed = true;
                }
            }
        }
        changed
    }
}

/// Expand a leading `~/` so paths typed in the editor work for root gpclient, which would otherwise resolve `~` against root's home.
pub fn expand_home(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => match dirs::home_dir() {
            Some(home) => home.join(rest).display().to_string(),
            None => path.to_string(),
        },
        None => path.to_string(),
    }
}

fn check_file(path: &str, field: OptionField, label: &str) -> Result<(), OptionError> {
    match std::fs::metadata(Path::new(path)) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(OptionError::new(
            field,
            format!("{label} path is not a regular file."),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(OptionError::new(
            field,
            format!("{label} file does not exist."),
        )),
        Err(error) => Err(OptionError::new(
            field,
            format!("{label} cannot be read: {error}."),
        )),
    }
}

fn check_executable(path: &str, field: OptionField, label: &str) -> Result<(), OptionError> {
    check_file(path, field, label)?;
    if !is_executable(path) {
        return Err(OptionError::new(
            field,
            format!("The {label} is not executable (chmod +x)."),
        ));
    }
    Ok(())
}

fn is_executable(path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
