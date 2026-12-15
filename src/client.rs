//! Compatibility facade over the backend port and platform adapters.
//!
//! The historical free-function API is preserved for `connection.rs`,
//! `engine.rs` and the GPUI shell while all OS/tool access now lives in
//! [`crate::backend`] and [`crate::platform`].

use crate::backend::{default_catalog, BackendError, VpnBackend};
use crate::config::ConnectTarget;
use crate::connection::AuthControl;
use std::path::PathBuf;
use std::sync::Arc;

pub use crate::backend::gpclient::parse_tun_ip;
pub use crate::backend::{
    clean_output, parse_details, parse_ssl_only, parse_status, sudo_needs_password, AuthResult,
    Backend, BackendLogFile, BackendPreference, Details, GpclientEarlyExit, GpclientStart,
    Snapshot, AUTH_CANCELLED,
};

fn error_string(error: BackendError) -> String {
    error.to_string()
}

/// Detect the available backend for `preference` using the platform tool
/// locator. `Auto` prefers official GlobalProtect, then gpclient.
pub fn detect_backend(preference: BackendPreference) -> Backend {
    default_catalog().detect(preference)
}

/// Poll the selected backend.
pub fn snapshot(preference: BackendPreference) -> Snapshot {
    default_catalog().snapshot(preference)
}

/// True when the user `gpa.service` is verified active.
pub fn gpa_active() -> bool {
    default_catalog().official().gpa_active()
}

/// Connect through the official GlobalProtect CLI.
pub fn connect(
    portal: &str,
    username: &str,
    control: Arc<AuthControl>,
) -> Result<Vec<String>, String> {
    default_catalog()
        .official()
        .connect(portal, username, control)
        .map_err(error_string)
}

/// Disconnect through the official GlobalProtect CLI.
pub fn disconnect() -> Result<Vec<String>, String> {
    default_catalog()
        .official()
        .disconnect()
        .map_err(error_string)
}

/// Start the user `gpa.service` through the platform service manager.
pub fn start_gpa() -> Result<(), String> {
    default_catalog()
        .official()
        .start_gpa()
        .map_err(error_string)
}

/// Collect a log bundle through the official GlobalProtect CLI.
pub fn collect_log() -> Result<String, String> {
    default_catalog()
        .official()
        .collect_log()
        .map_err(error_string)
}

/// Query SSL-only mode through the official GlobalProtect CLI.
pub fn ssl_only_status() -> Result<bool, String> {
    default_catalog()
        .official()
        .ssl_only_status()
        .map_err(error_string)
}

/// Set SSL-only mode through the official GlobalProtect CLI.
pub fn set_ssl_only(enabled: bool) -> Result<(), String> {
    default_catalog()
        .official()
        .set_ssl_only(enabled)
        .map_err(error_string)
}

/// Toggle SSL-only mode and return the resulting state.
pub fn toggle_ssl_only(current: bool) -> Result<bool, String> {
    default_catalog()
        .official()
        .toggle_ssl_only(current)
        .map_err(error_string)
}

/// Human-readable `gpauth` command line for logs.
pub fn describe_gpauth(target: &ConnectTarget) -> String {
    default_catalog().gpclient().describe_gpauth(target)
}

/// Run `gpauth` as the user with cancellable, bounded execution.
pub fn gpclient_auth(
    target: &ConnectTarget,
    control: Arc<AuthControl>,
) -> Result<AuthResult, String> {
    default_catalog()
        .gpclient()
        .gpclient_auth(target, control)
        .map_err(error_string)
}

/// True when the privilege broker can run `gpclient connect --help` without
/// prompting (cached credential timestamp or a NOPASSWD rule).
pub fn sudo_connect_ready() -> bool {
    default_catalog().gpclient().sudo_connect_ready()
}

/// Validate/cache privilege credentials without giving the helper a terminal.
/// The engine zeroes the caller-owned password bytes afterwards.
pub fn sudo_authenticate(password: &[u8]) -> Result<(), String> {
    default_catalog()
        .gpclient()
        .sudo_authenticate(password)
        .map_err(error_string)
}

/// Start the gpclient tunnel in the background with output redirected to the
/// cache log file.
pub fn gpclient_start(cookie: &str, target: &ConnectTarget) -> Result<GpclientStart, String> {
    default_catalog()
        .gpclient()
        .gpclient_start(cookie, target)
        .map_err(error_string)
}

/// Human-readable elevated gpclient command line for logs.
pub fn describe_gpclient(target: &ConnectTarget) -> String {
    default_catalog().gpclient().describe_gpclient(target)
}

/// Stop the gpclient tunnel after verifying the lock/process state.
pub fn gpclient_disconnect() -> Result<(), String> {
    default_catalog()
        .gpclient()
        .gpclient_disconnect()
        .map_err(error_string)
}

/// Cache log path for `gpclient`.
pub fn gpclient_log_path() -> Option<PathBuf> {
    default_catalog().gpclient().gpclient_log_path()
}

/// Every backend log file a viewer can follow: the gpclient cache log and
/// the official agent's user log, whichever backend is installed. Paths are
/// resolved through the platform layer and may not exist yet.
pub fn log_files() -> Vec<BackendLogFile> {
    let catalog = default_catalog();
    let mut files = catalog.gpclient().log_files();
    for file in catalog.official().log_files() {
        if !files.iter().any(|existing| existing.path == file.path) {
            files.push(file);
        }
    }
    files
}

/// Directory used for exports when no save dialog is available.
pub fn download_dir() -> Option<PathBuf> {
    crate::platform::PlatformPaths::from_env().download_dir()
}

/// Last `max` lines of the `gpclient` cache log.
pub fn gpclient_log_tail(max: usize) -> Result<Vec<String>, String> {
    default_catalog()
        .gpclient()
        .gpclient_log_tail(max)
        .map_err(error_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ClientOs, ConnectMode};

    fn target(host: &str, mode: ConnectMode, client_os: ClientOs) -> ConnectTarget {
        ConnectTarget {
            mode,
            host: host.to_string(),
            username: String::new(),
            client_os,
            options: Default::default(),
        }
    }

    #[test]
    fn parses_status_with_spinner() {
        assert_eq!(
            parse_status(
                "\r                                                                        \rGlobalProtect status: Connected"
            ),
            "Connected"
        );
        assert_eq!(
            parse_status("GlobalProtect status: Disconnected"),
            "Disconnected"
        );
        assert_eq!(
            parse_status("GlobalProtect status: Connecting"),
            "Connecting"
        );
    }

    #[test]
    fn parses_details() {
        let text = "Gateway Name: vpn.example.com\n\
                    Gateway Description: Example VPN\n\
                    Assigned IP Address: 10.22.32.92\n\
                    Gateway IP Address: 192.0.2.1\n\
                    Protocol: IPSec\n\
                    Uptime(sec): 77\n";
        let details = parse_details(text);
        assert_eq!(details.ip, "10.22.32.92");
        assert_eq!(details.gateway, "vpn.example.com");
        assert_eq!(details.gateway_ip, "192.0.2.1");
        assert_eq!(details.protocol, "IPSec");
        assert_eq!(details.uptime, "1m 17s");
    }

    #[test]
    fn cleans_control_sequences() {
        let text = "\r\x1b[1;34m==>\x1b[0m Connected\r\n";
        assert_eq!(clean_output(text), "==> Connected\n");
    }

    #[test]
    fn parses_tun_addresses_and_ignores_unrelated_interfaces() {
        assert_eq!(
            parse_tun_ip("tun0             UP             10.8.0.2/24\n").as_deref(),
            Some("10.8.0.2")
        );
        assert_eq!(
            parse_tun_ip(
                "eth0 UP 192.168.1.20/24\nwg0 UNKNOWN 10.9.0.1/24\ntun12 UP 172.16.0.5/16\n"
            )
            .as_deref(),
            Some("172.16.0.5")
        );
        assert_eq!(
            parse_tun_ip("lo UNKNOWN 127.0.0.1/8\nwg0 UNKNOWN 10.9.0.1/24\n"),
            None
        );
        // Not a tun interface even though the name starts with "tun".
        assert_eq!(parse_tun_ip("tunnel0 UP 10.8.0.2/24\n"), None);
    }

    #[test]
    fn backend_preference_cycles() {
        assert_eq!(
            BackendPreference::parse("OFFICIAL"),
            BackendPreference::Official
        );
        assert_eq!(
            BackendPreference::parse("nonsense"),
            BackendPreference::Auto
        );
        assert_eq!(
            BackendPreference::Official.next(),
            BackendPreference::Gpclient
        );
        assert_eq!(BackendPreference::Gpclient.next(), BackendPreference::Auto);
    }

    #[test]
    fn detects_expired_sudo_credentials() {
        assert!(sudo_needs_password("sudo: a password is required"));
        assert!(sudo_needs_password(
            "sudo: a password is required\nsudo: no tty present"
        ));
        assert!(!sudo_needs_password("sudo: a terminal is required"));
        assert!(!sudo_needs_password("connection refused"));
    }

    #[test]
    fn parses_ssl_only_status() {
        assert_eq!(parse_ssl_only("SSL only: yes"), Some(true));
        assert_eq!(parse_ssl_only("SSL-only: enabled"), Some(true));
        assert_eq!(parse_ssl_only("SSL only: no"), Some(false));
        assert_eq!(parse_ssl_only("something else"), None);
    }

    #[test]
    fn build_args_helpers_remain_compatible() {
        let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
        assert_eq!(
            crate::backend::gpclient::gpauth_args(&direct),
            vec![
                "vpn.iscte-iul.pt",
                "--browser",
                "--gateway",
                "--os",
                "Windows"
            ]
        );
        assert_eq!(
            crate::backend::gpclient::gpclient_args(&direct),
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "--as-gateway",
                "--os",
                "Windows",
                "vpn.iscte-iul.pt",
                "--browser"
            ]
        );
    }
}
