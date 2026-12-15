//! Per-profile connection options for the free (gpclient/gpauth) backend.
//!
//! Every field has a serde default and is skipped when it holds its default,
//! so configs written before these options existed load unchanged and a
//! profile without options serializes exactly as before.
//!
//! Secrets are deliberately absent: gpclient and gpauth only accept a private
//! key passphrase as a command-line argument (`--key-password`), which other
//! local users can read from `/proc`. Encrypted keys are therefore not
//! supported; see [`ConnectionOptions::validate`].

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Upper bounds that keep obviously wrong numbers out of the command line.
pub const MTU_RANGE: (u32, u32) = (576, 9000);
pub const DPD_RANGE: (u32, u32) = (1, 3600);
pub const RECONNECT_RANGE: (u32, u32) = (1, 86_400);

/// Flags the connect flow owns. Passing them again through "extra arguments"
/// would break the cookie handoff, the tunnel lifecycle or gateway selection.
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
    "--hip",
    "--hip-user",
    "--certificate",
    "-c",
    "--sslkey",
    "-k",
    "-p",
    "-h",
    "--help",
];

/// A gateway the backend reported for a portal, remembered per profile so the
/// user can pick it on the next connect.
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

/// Options stored per saved profile (and for the ad-hoc "No profile"
/// connection). Empty strings and `None` mean "use the backend default".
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
    /// Extra `gpclient connect` arguments, passed verbatim as argv entries
    /// (never through a shell). Each must start with `-`.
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
            format!("{label} must be a whole number of {}–{}.", range.0, range.1),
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

/// Split the single-line "extra arguments" field into argv entries. No shell
/// quoting is interpreted: values containing spaces are not supported.
pub fn split_extra_args(value: &str) -> Vec<String> {
    value.split_whitespace().map(str::to_string).collect()
}

fn flag_name(arg: &str) -> &str {
    arg.split_once('=').map(|(name, _)| name).unwrap_or(arg)
}

fn is_pem_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !(lower.ends_with(".p12") || lower.ends_with(".pfx"))
}

impl ConnectionOptions {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Options that change the connection and that the official
    /// GlobalProtect CLI cannot apply. Used to warn instead of ignoring them.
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
        names
    }

    /// Validate values that do not depend on the filesystem. Run before every
    /// connect so a hand-edited config cannot inject unsafe arguments.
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
        for (field, value) in [
            (OptionField::HipScript, &self.hip_script),
            (OptionField::Certificate, &self.certificate),
            (OptionField::SslKey, &self.ssl_key),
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
                    "A PKCS#12 bundle already contains its key; leave the key empty.",
                ));
            }
        }
        for arg in &self.extra_args {
            if arg.is_empty() || arg.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
                return Err(OptionError::new(
                    OptionField::ExtraArgs,
                    "Extra arguments cannot contain spaces or control characters.",
                ));
            }
            if !arg.starts_with('-') || arg == "-" || arg == "--" {
                return Err(OptionError::new(
                    OptionField::ExtraArgs,
                    format!("'{arg}' is not an option. Each extra argument must start with '-'; pass values as --option=value."),
                ));
            }
            if RESERVED_ARGS.contains(&flag_name(arg)) {
                return Err(OptionError::new(
                    OptionField::ExtraArgs,
                    format!(
                        "'{}' is managed by gp-tui and cannot be passed as an extra argument.",
                        flag_name(arg)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// [`validate`](Self::validate) plus checks that configured files exist.
    /// Used by the settings editor before saving.
    pub fn validate_with_files(&self) -> Result<(), OptionError> {
        self.validate()?;
        if self.hip && !self.hip_script.trim().is_empty() {
            let path = expand_home(self.hip_script.trim());
            check_file(&path, OptionField::HipScript, "HIP script")?;
            if !is_executable(&path) {
                return Err(OptionError::new(
                    OptionField::HipScript,
                    "The HIP script is not executable (chmod +x).",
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

    /// Record gateways reported by the backend. Returns whether anything new
    /// was added; existing entries keep their order.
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

/// Expand a leading `~/` so paths typed in the editor work for root gpclient,
/// which would otherwise resolve `~` against root's home.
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
            extra_args: split_extra_args("--disable-ipv6  --local-hostname=host -v"),
            ..ConnectionOptions::default()
        };
        assert_eq!(
            ok.extra_args,
            vec!["--disable-ipv6", "--local-hostname=host", "-v"]
        );
        assert!(ok.validate().is_ok());

        for bad in [
            "vpn.evil.example",
            "--",
            "-",
            "--cookie-on-stdin",
            "--gateway=x",
            "--key-password=secret",
            "-p",
            "--browser",
        ] {
            let options = ConnectionOptions {
                extra_args: vec![bad.to_string()],
                ..ConnectionOptions::default()
            };
            let error = options.validate().unwrap_err();
            assert_eq!(error.field, OptionField::ExtraArgs, "{bad}");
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
    fn file_checks_report_missing_and_non_executable_files() {
        let dir = std::env::temp_dir().join(format!(
            "gp-tui-options-{}-{}",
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

        options.certificate = dir.display().to_string();
        assert!(options
            .validate_with_files()
            .unwrap_err()
            .message
            .contains("not a regular file"));
        let _ = std::fs::remove_dir_all(&dir);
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
