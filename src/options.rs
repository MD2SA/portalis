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
    // Passed as argv entries, never through a shell.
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
        if !rest.starts_with('-') && !rest.is_empty() {
            let short = format!("-{}", rest.chars().next().unwrap());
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

// Root gpclient would otherwise resolve `~` against root's home.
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
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn default_options_are_default_and_supported_everywhere() {
        let options = ConnectionOptions::default();
        assert!(options.is_default());
        assert!(options.unsupported_by_official().is_empty());
        assert!(options.validate().is_ok());
    }

    #[test]
    fn numbers_parse_with_ranges() {
        assert_eq!(
            parse_optional_number(" ", MTU_RANGE, OptionField::Mtu, "MTU"),
            Ok(None)
        );
        assert_eq!(
            parse_optional_number("1400", MTU_RANGE, OptionField::Mtu, "MTU"),
            Ok(Some(1400))
        );
        let error = parse_optional_number("abc", MTU_RANGE, OptionField::Mtu, "MTU").unwrap_err();
        assert_eq!(error.field, OptionField::Mtu);
        assert!(parse_optional_number("100", MTU_RANGE, OptionField::Mtu, "MTU").is_err());
        assert!(parse_optional_number("-5", DPD_RANGE, OptionField::DpdInterval, "DPD").is_err());
    }

    #[test]
    fn validate_rejects_out_of_range_numbers_from_hand_edited_configs() {
        let options = ConnectionOptions {
            dpd_interval: Some(0),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::DpdInterval
        );
        let options = ConnectionOptions {
            reconnect_timeout: Some(100_000),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::ReconnectTimeout
        );
    }

    #[test]
    fn extra_args_must_be_plain_options_and_not_managed_flags() {
        let ok = ConnectionOptions {
            extra_args: split_extra_args("-v -vv -vvv -q --hidpi --clean"),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            ok.extra_args,
            vec!["-v", "-vv", "-vvv", "-q", "--hidpi", "--clean"]
        );
        assert!(ok.validate().is_ok());

        for bad in [
            "vpn.evil.example",
            "--some-flag",
            "--other=value",
            "--",
            "-",
            "--cookie-on-stdin",
            "--gateway=x",
            "--key-password=secret",
            "-p",
            "--browser",
            "--disable-ipv6",
            "--no-xmlpost",
            "--local-hostname=host",
            "--interface=tun0",
            "-i",
            "--script=/tmp/vpnc.sh",
            "-s",
            "--csc=yes",
        ] {
            let options = ConnectionOptions {
                extra_args: vec![bad.to_string()],
                ..ConnectionOptions::default()
            };
            let error = options.validate().unwrap_err();
            assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
        }

        for unsupported in [
            "--some-flag",
            "--other=value",
            "--csd-wrapper=/tmp/x",
            "--csd-user=root",
            "--background-worker-fd=3",
        ] {
            let options = ConnectionOptions {
                extra_args: vec![unsupported.to_string()],
                ..ConnectionOptions::default()
            };
            let error = options.validate().unwrap_err();
            assert_eq!(error.field, OptionField::ExtraArgs, "{unsupported}");
            assert!(
                error.message.contains("not supported as an extra argument"),
                "{unsupported}: {}",
                error.message
            );
        }

        let options = ConnectionOptions {
            extra_args: vec!["--a b".to_string()],
            ..ConnectionOptions::default()
        };
        assert!(options.validate().is_err());
        let options = ConnectionOptions {
            extra_args: vec!["--a\nb".to_string()],
            ..ConnectionOptions::default()
        };
        assert!(options.validate().is_err());
    }

    #[test]
    fn extra_args_reject_attached_short_options_and_manage_new_flags() {
        for bad in [
            "-s/tmp/evil.sh",
            "-psecret",
            "-i/tun0",
            "-gGW",
            "-ualice",
            "-cfile",
            "-kfile",
            "--script-tun",
            "-S",
            "--os=Windows",
            "--client-version=6.2.4-49",
            "--mtu=1400",
            "-m1400",
            "--force-dpd=10",
            "--reconnect-timeout=30",
            "--no-dtls",
            "--ignore-tls-errors",
            "--fix-openssl",
        ] {
            let options = ConnectionOptions {
                extra_args: vec![bad.to_string()],
                ..ConnectionOptions::default()
            };
            let error = options.validate().unwrap_err();
            assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
            assert!(
                error.message.contains("managed by Portalis"),
                "{bad}: {}",
                error.message
            );
        }

        for bad in [
            "-vs/tmp/evil.sh",
            "--csd-wrapper=/tmp/x",
            "--csd-user=root",
            "--background-worker-fd=3",
        ] {
            let options = ConnectionOptions {
                extra_args: vec![bad.to_string()],
                ..ConnectionOptions::default()
            };
            let error = options.validate().unwrap_err();
            assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
            assert!(
                error.message.contains("not supported as an extra argument"),
                "{bad}: {}",
                error.message
            );
        }

        let options = ConnectionOptions {
            extra_args: split_extra_args("-v -vv -vvv -q --hidpi --clean"),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.extra_args,
            vec!["-v", "-vv", "-vvv", "-q", "--hidpi", "--clean"]
        );
        assert!(options.validate().is_ok());
    }

    #[test]
    fn client_version_and_paths_are_checked() {
        let options = ConnectionOptions {
            client_version: "6.2.4-49".to_string(),
            ..ConnectionOptions::default()
        };
        assert!(options.validate().is_ok());
        let options = ConnectionOptions {
            client_version: "6.2 --hip".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::ClientVersion
        );
        let options = ConnectionOptions {
            certificate: "relative/cert.pem".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.validate().unwrap_err().field,
            OptionField::Certificate
        );
        let options = ConnectionOptions {
            ssl_key: "/k.pem".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(options.validate().unwrap_err().field, OptionField::SslKey);
        let options = ConnectionOptions {
            certificate: "/c.P12".to_string(),
            ssl_key: "/k.pem".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(options.validate().unwrap_err().field, OptionField::SslKey);
    }

    #[test]
    fn hostname_interface_and_vpnc_script_are_checked() {
        let options = ConnectionOptions {
            local_hostname: "host.example.com".to_string(),
            interface: "tun0".to_string(),
            vpnc_script: "/opt/vpnc.sh".to_string(),
            ..ConnectionOptions::default()
        };
        assert!(options.validate().is_ok());

        for hostname in [
            "-host".to_string(),
            "host name".to_string(),
            "host_name".to_string(),
            "a".repeat(254),
        ] {
            let options = ConnectionOptions {
                local_hostname: hostname,
                ..ConnectionOptions::default()
            };
            assert_eq!(
                options.validate().unwrap_err().field,
                OptionField::LocalHostname
            );
        }

        for interface in [
            "-tun0".to_string(),
            "tun 0".to_string(),
            "tun/0".to_string(),
            "a".repeat(16),
        ] {
            let options = ConnectionOptions {
                interface,
                ..ConnectionOptions::default()
            };
            assert_eq!(
                options.validate().unwrap_err().field,
                OptionField::Interface
            );
        }

        for script in ["script.sh", "./script.sh", "~"] {
            let options = ConnectionOptions {
                vpnc_script: script.to_string(),
                ..ConnectionOptions::default()
            };
            assert_eq!(
                options.validate().unwrap_err().field,
                OptionField::VpncScript
            );
        }

        let options = ConnectionOptions {
            vpnc_script: "~/vpnc.sh".to_string(),
            ..ConnectionOptions::default()
        };
        assert!(options.validate().is_ok());
    }

    #[test]
    fn file_checks_report_missing_and_non_executable_files() {
        let dir = std::env::temp_dir().join(format!(
            "portalis-options-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cert = dir.join("client.pem");
        std::fs::write(&cert, "cert").unwrap();
        let script = dir.join("hip.sh");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();

        let mut options = ConnectionOptions {
            certificate: cert.display().to_string(),
            ..ConnectionOptions::default()
        };
        assert!(options.validate_with_files().is_ok());

        options.ssl_key = dir.join("missing.key").display().to_string();
        let error = options.validate_with_files().unwrap_err();
        assert_eq!(error.field, OptionField::SslKey);
        assert!(error.message.contains("does not exist"));
        options.ssl_key.clear();

        options.hip = true;
        options.hip_script = script.display().to_string();
        assert_eq!(
            options.validate_with_files().unwrap_err().field,
            OptionField::HipScript
        );
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(options.validate_with_files().is_ok());

        options.vpnc_script = dir.join("missing-vpnc.sh").display().to_string();
        let error = options.validate_with_files().unwrap_err();
        assert_eq!(error.field, OptionField::VpncScript);
        assert!(error.message.contains("does not exist"));
        options.vpnc_script = script.display().to_string();
        let error = options.validate_with_files().unwrap_err();
        assert_eq!(error.field, OptionField::VpncScript);
        assert_eq!(
            error.message,
            "The VPNC script runs as root, so it must be owned by root and not writable by other users."
        );
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(
            options.validate_with_files().unwrap_err().message,
            "The VPNC script runs as root, so it must be owned by root and not writable by other users."
        );
        options.hip = false;
        options.vpnc_script = dir.display().to_string();
        assert!(options
            .validate_with_files()
            .unwrap_err()
            .message
            .contains("not a regular file"));
        options.vpnc_script.clear();

        options.certificate = dir.display().to_string();
        assert!(options
            .validate_with_files()
            .unwrap_err()
            .message
            .contains("not a regular file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn root_protected_predicate_requires_root_owner_and_no_group_or_world_write() {
        assert!(root_protected(0, 0o755));
        assert!(root_protected(0, 0o700));
        assert!(root_protected(0, 0o555));
        assert!(!root_protected(0, 0o775));
        assert!(!root_protected(0, 0o757));
        assert!(!root_protected(0, 0o777));
        assert!(!root_protected(1000, 0o755));
    }

    #[test]
    fn vpnc_script_allowlist_accepts_installed_and_etc_vpnc_scripts_only() {
        for allowed in VPNC_SCRIPT_ALLOWLIST {
            assert!(
                vpnc_script_path_allowed(Path::new(allowed)),
                "{allowed} should be allowed"
            );
        }
        assert!(vpnc_script_path_allowed(Path::new("/etc/vpnc/custom.sh")));
        assert!(vpnc_script_path_allowed(Path::new(
            "/etc/vpnc/company-vpnc-script"
        )));

        for rejected in [
            "/bin/sh",
            "/usr/bin/bash",
            "/usr/bin/python3",
            "/usr/local/bin/evil.sh",
            "/etc/vpnc",
            "/etc/vpnc/",
            "/etc/vpnc/sub/script",
            "/etc/vpnc/../vpnc/script",
            "/tmp/vpnc-script",
            "/usr/libexec/gpclient/vpnc-script/extra",
            "etc/vpnc/script",
            "",
        ] {
            assert!(
                !vpnc_script_path_allowed(Path::new(rejected)),
                "{rejected} should be rejected"
            );
        }
    }

    #[test]
    fn validate_with_files_rejects_non_vpnc_scripts_with_the_allowlist_message() {
        let options = ConnectionOptions {
            vpnc_script: "/bin/sh".to_string(),
            ..ConnectionOptions::default()
        };
        let error = options.validate_with_files().unwrap_err();
        assert_eq!(error.field, OptionField::VpncScript);
        assert_eq!(
            error.message,
            "The VPNC script must be a vpnc-script installed by your system or placed in /etc/vpnc/."
        );
    }

    #[test]
    fn unsupported_by_official_lists_active_options() {
        let options = ConnectionOptions {
            hip: true,
            no_dtls: true,
            selected_gateway: "gw.example.com".to_string(),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.unsupported_by_official(),
            vec!["HIP report", "disable DTLS", "gateway selection"]
        );
    }

    #[test]
    fn unsupported_by_official_lists_new_options_but_not_auth_method() {
        let options = ConnectionOptions {
            disable_ipv6: true,
            no_xmlpost: true,
            local_hostname: "host.example.com".to_string(),
            interface: "tun0".to_string(),
            vpnc_script: "/opt/vpnc.sh".to_string(),
            csc: CscMode::Yes,
            verbose: true,
            browser: AuthBrowser::Firefox,
            fix_openssl: true,
            auth_method: AuthMethod::Password,
            ..ConnectionOptions::default()
        };
        assert_eq!(
            options.unsupported_by_official(),
            vec![
                "disable IPv6",
                "disable XML POST",
                "local hostname",
                "interface name",
                "VPNC script",
                "CSC mode",
                "verbose logging",
                "browser choice",
                "OpenSSL fix",
            ]
        );
        let defaults = ConnectionOptions::default();
        assert!(defaults.unsupported_by_official().is_empty());
    }

    #[test]
    fn remember_gateways_dedupes_by_address_and_fills_names() {
        let mut options = ConnectionOptions::default();
        assert!(options.remember_gateways(&[KnownGateway {
            name: String::new(),
            address: "gw1.example.com".to_string(),
        }]));
        assert!(options.remember_gateways(&[
            KnownGateway {
                name: "US East".to_string(),
                address: "GW1.example.com".to_string(),
            },
            KnownGateway {
                name: "EU".to_string(),
                address: "gw2.example.com".to_string(),
            },
        ]));
        assert!(!options.remember_gateways(&[KnownGateway {
            name: "EU".to_string(),
            address: "gw2.example.com".to_string(),
        }]));
        assert_eq!(options.known_gateways.len(), 2);
        assert_eq!(
            options.known_gateways[0].label(),
            "US East (gw1.example.com)"
        );
        assert_eq!(options.known_gateways[1].label(), "EU (gw2.example.com)");
    }
}
