//! Session lifecycle helpers shared by the engine and its frontends.
//!
//! This module owns the plain data and pure policy behind session recovery:
//!
//! - [`SessionSettings`]: opt-in auto-reconnect and network/resume reconnect,
//!   persisted in the `[session]` table of the gp-tui config.
//! - [`SessionInfo`]: authentication lifetime reported by the backend (gpclient
//!   logs `VPN session info: ... user_expires=<unix>` once the tunnel is up).
//! - [`ExpiryWarning`]: the two pre-expiry warnings the engine emits.
//! - [`reconnect_delay`]: the auto-reconnect backoff schedule.
//! - [`CredentialLocation`] / [`CredentialClearReport`]: cached sign-in data a
//!   backend owns on disk and the result of removing it.
//!
//! Nothing here runs a command or touches the engine state machine.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Opt-in session recovery preferences. Both default to off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionSettings {
    /// Reconnect with backoff after the tunnel drops without the user asking.
    pub auto_reconnect: bool,
    /// Reconnect a dropped tunnel as soon as the network comes back or the
    /// machine resumes from suspend.
    pub reconnect_on_network_change: bool,
}

impl SessionSettings {
    /// True when nothing differs from the defaults, so the config file does
    /// not grow an empty `[session]` table.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Authentication/session lifetime of the current tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// Wall-clock time at which the gateway ends the session.
    pub expires_at: SystemTime,
    /// Total lifetime granted at login, when reported.
    pub lifetime: Option<Duration>,
    /// How long before expiry the gateway itself would warn, when reported.
    pub warning_prior: Option<Duration>,
    /// Whether the gateway advertises in-place session extension. gp-tui has
    /// no backend command to extend in place, so "Extend session" always
    /// reconnects; this is surfaced only for honest UI copy.
    pub gateway_allows_extension: bool,
}

/// Pre-expiry warning levels, ordered by urgency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExpiryWarning {
    /// Emitted once when 10 minutes or less remain.
    TenMinutes,
    /// Emitted once when 2 minutes or less remain.
    TwoMinutes,
}

impl ExpiryWarning {
    pub const fn threshold(self) -> Duration {
        match self {
            Self::TenMinutes => Duration::from_secs(10 * 60),
            Self::TwoMinutes => Duration::from_secs(2 * 60),
        }
    }

    /// Most urgent warning that applies to `remaining`, if any.
    pub fn for_remaining(remaining: Duration) -> Option<Self> {
        if remaining <= Self::TwoMinutes.threshold() {
            Some(Self::TwoMinutes)
        } else if remaining <= Self::TenMinutes.threshold() {
            Some(Self::TenMinutes)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TenMinutes => "10 minutes",
            Self::TwoMinutes => "2 minutes",
        }
    }
}

/// Why the engine (re)starts a connection on its own or on a recovery action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReconnectReason {
    /// The user pressed Retry.
    Retry,
    /// The user picked another gateway.
    SwitchGateway,
    /// The user cleared cached credentials and retried.
    ClearCredentials,
    /// The user asked to extend the session; gp-tui re-authenticates.
    ExtendSession,
    /// Backoff timer after an unexpected drop.
    AutoReconnect,
    /// The network came back after a drop.
    NetworkChanged,
    /// The machine resumed from suspend after a drop.
    Resumed,
}

impl ReconnectReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::SwitchGateway => "switch gateway",
            Self::ClearCredentials => "clear credentials and retry",
            Self::ExtendSession => "extend session",
            Self::AutoReconnect => "auto-reconnect",
            Self::NetworkChanged => "network changed",
            Self::Resumed => "resumed from suspend",
        }
    }

    /// True for reconnects the user asked for explicitly.
    pub fn is_user_initiated(self) -> bool {
        matches!(
            self,
            Self::Retry | Self::SwitchGateway | Self::ClearCredentials | Self::ExtendSession
        )
    }
}

/// Auto-reconnect backoff, indexed by 1-based attempt.
pub const RECONNECT_DELAYS: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(40),
    Duration::from_secs(60),
];

/// Attempts made before auto-reconnect gives up.
pub const MAX_RECONNECT_ATTEMPTS: u32 = RECONNECT_DELAYS.len() as u32;

/// Delay before 1-based `attempt`, or `None` once attempts are exhausted.
pub fn reconnect_delay(attempt: u32) -> Option<Duration> {
    if attempt == 0 {
        return None;
    }
    RECONNECT_DELAYS.get(attempt as usize - 1).copied()
}

/// A gateway gp-tui has seen for the current portal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayInfo {
    /// Display name (the host when the server gave none).
    pub name: String,
    pub host: String,
}

/// Parse `Auto-gateway: attempting gateway NAME (HOST)` lines from gpclient.
pub fn parse_gpclient_gateways(lines: &[String]) -> Vec<GatewayInfo> {
    const MARKER: &str = "attempting gateway ";
    let mut gateways: Vec<GatewayInfo> = Vec::new();
    for line in lines {
        let Some(index) = line.find(MARKER) else {
            continue;
        };
        let rest = line[index + MARKER.len()..].trim();
        let (name, host) = match (rest.rfind('('), rest.ends_with(')')) {
            (Some(open), true) => (
                rest[..open].trim().to_string(),
                rest[open + 1..rest.len() - 1].trim().to_string(),
            ),
            _ => (rest.to_string(), rest.to_string()),
        };
        if host.is_empty() || host.contains(char::is_whitespace) {
            continue;
        }
        let name = if name.is_empty() { host.clone() } else { name };
        if !gateways.iter().any(|gateway| gateway.host == host) {
            gateways.push(GatewayInfo { name, host });
        }
    }
    gateways
}

/// Parse the last `VPN session info:` line written by gpclient 3.x, e.g.
///
/// ```text
/// [2026-12-15T15:19:31Z INFO  gpclient::connect::gateway] VPN session info: lifetime_secs=2591999 (...), user_expires=1799939970 (...), lifetime_warning_prior=1800 (30m), allow_extend_session=false
/// ```
///
/// `user_expires` (unix seconds) wins; otherwise the line's RFC 3339 stamp
/// plus `lifetime_secs` is used.
pub fn parse_gpclient_session_info(lines: &[String]) -> Option<SessionInfo> {
    let line = lines
        .iter()
        .rev()
        .find(|line| line.contains("VPN session info:"))?;
    let mut lifetime = None;
    let mut user_expires = None;
    let mut warning_prior = None;
    let mut extend = false;
    for token in line.split(|c: char| c.is_whitespace() || c == ',') {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "lifetime_secs" => lifetime = value.parse::<u64>().ok().map(Duration::from_secs),
            "user_expires" => user_expires = value.parse::<u64>().ok(),
            "lifetime_warning_prior" => {
                warning_prior = value.parse::<u64>().ok().map(Duration::from_secs)
            }
            "allow_extend_session" => extend = value == "true",
            _ => {}
        }
    }
    let expires_at = match (user_expires, lifetime) {
        (Some(seconds), _) if seconds > 0 => UNIX_EPOCH + Duration::from_secs(seconds),
        (_, Some(lifetime)) => log_timestamp(line)? + lifetime,
        _ => return None,
    };
    Some(SessionInfo {
        expires_at,
        lifetime,
        warning_prior,
        gateway_allows_extension: extend,
    })
}

/// `[YYYY-MM-DDTHH:MM:SSZ ...` prefix of an env_logger line.
fn log_timestamp(line: &str) -> Option<SystemTime> {
    let stamp = line.strip_prefix('[')?.get(..20)?;
    let bytes = stamp.as_bytes();
    if bytes.get(4) != Some(&b'-') || bytes.get(10) != Some(&b'T') || bytes.get(19) != Some(&b'Z') {
        return None;
    }
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds)
        .ok()
        .map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds))
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Compact remaining-time label such as `2d 4h`, `3h 12m` or `9m`.
pub fn format_remaining(remaining: Duration) -> String {
    let total = remaining.as_secs();
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let minutes = (total % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{total}s")
    }
}

/// Cached sign-in data a backend owns on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialLocation {
    pub path: PathBuf,
    /// Human-readable owner/purpose for the confirmation dialog.
    pub description: &'static str,
}

/// Outcome of [`clear_credential_locations`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialClearReport {
    pub removed: Vec<PathBuf>,
    /// Paths that could not be removed, with the reason.
    pub failed: Vec<(PathBuf, String)>,
    /// Extra notes for the user (for example data gp-tui cannot remove).
    pub notes: Vec<String>,
}

impl CredentialClearReport {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        parts.push(match self.removed.len() {
            0 => "no cached sign-in data found".to_string(),
            1 => "removed 1 cached sign-in item".to_string(),
            count => format!("removed {count} cached sign-in items"),
        });
        if !self.failed.is_empty() {
            parts.push(format!("{} could not be removed", self.failed.len()));
        }
        parts.join("; ")
    }
}

/// Remove every existing location. Missing paths are skipped silently;
/// symlinks are unlinked rather than followed so a link can never redirect
/// deletion outside the backend's own directory.
pub fn clear_credential_locations(locations: &[CredentialLocation]) -> CredentialClearReport {
    let mut report = CredentialClearReport::default();
    for location in locations {
        match remove_path(&location.path) {
            Ok(true) => report.removed.push(location.path.clone()),
            Ok(false) => {}
            Err(error) => report
                .failed
                .push((location.path.clone(), error.to_string())),
        }
    }
    report
}

fn remove_path(path: &Path) -> io::Result<bool> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to remove a relative path",
        ));
    }
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if metadata.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn parses_gpclient_session_info_with_user_expires() {
        let log = lines(
            "[2026-12-15T15:19:31Z INFO  openconnect::vpn] Connected to VPN, pipe_fd: 12\n\
             [2026-12-15T15:19:31Z INFO  gpclient::connect::gateway] VPN session info: lifetime_secs=2591999 (29days 23h 59m 59s), user_expires=1799939970 (2027-01-14 15:19:30, in 29days 23h 59m 59s), lifetime_warning_prior=1800 (30m), allow_extend_session=false",
        );
        let info = parse_gpclient_session_info(&log).expect("session info");
        assert_eq!(
            info.expires_at,
            UNIX_EPOCH + Duration::from_secs(1_799_939_970)
        );
        assert_eq!(info.lifetime, Some(Duration::from_secs(2_591_999)));
        assert_eq!(info.warning_prior, Some(Duration::from_secs(1800)));
        assert!(!info.gateway_allows_extension);
    }

    #[test]
    fn falls_back_to_log_timestamp_plus_lifetime() {
        let log = lines(
            "[2026-12-15T15:19:31Z INFO  gpclient] VPN session info: lifetime_secs=3600, allow_extend_session=true",
        );
        let info = parse_gpclient_session_info(&log).expect("session info");
        // 2026-12-15T15:19:31Z == 1797347971.
        assert_eq!(
            info.expires_at,
            UNIX_EPOCH + Duration::from_secs(1_797_347_971 + 3600)
        );
        assert!(info.gateway_allows_extension);
    }

    #[test]
    fn missing_or_malformed_session_info_is_none() {
        assert!(parse_gpclient_session_info(&lines("no session here")).is_none());
        assert!(parse_gpclient_session_info(&lines("VPN session info: nothing")).is_none());
    }

    #[test]
    fn parses_attempted_gateways_without_duplicates() {
        let log = lines(
            "x Auto-gateway: attempting gateway VPN ISCTE-IUL (vpn.iscte-iul.pt)\n\
             x Auto-gateway: attempting gateway Backup (gw2.example.com)\n\
             x Auto-gateway: attempting gateway VPN ISCTE-IUL (vpn.iscte-iul.pt)\n\
             x Auto-gateway: attempting gateway bare.example.com",
        );
        assert_eq!(
            parse_gpclient_gateways(&log),
            vec![
                GatewayInfo {
                    name: "VPN ISCTE-IUL".to_string(),
                    host: "vpn.iscte-iul.pt".to_string()
                },
                GatewayInfo {
                    name: "Backup".to_string(),
                    host: "gw2.example.com".to_string()
                },
                GatewayInfo {
                    name: "bare.example.com".to_string(),
                    host: "bare.example.com".to_string()
                },
            ]
        );
    }

    #[test]
    fn expiry_warning_thresholds_and_backoff_schedule() {
        assert_eq!(ExpiryWarning::for_remaining(Duration::from_secs(601)), None);
        assert_eq!(
            ExpiryWarning::for_remaining(Duration::from_secs(600)),
            Some(ExpiryWarning::TenMinutes)
        );
        assert_eq!(
            ExpiryWarning::for_remaining(Duration::from_secs(120)),
            Some(ExpiryWarning::TwoMinutes)
        );
        assert!(ExpiryWarning::TwoMinutes > ExpiryWarning::TenMinutes);

        assert_eq!(reconnect_delay(0), None);
        assert_eq!(reconnect_delay(1), Some(Duration::from_secs(5)));
        assert_eq!(reconnect_delay(5), Some(Duration::from_secs(60)));
        assert_eq!(reconnect_delay(MAX_RECONNECT_ATTEMPTS + 1), None);
    }

    #[test]
    fn formats_remaining_time_compactly() {
        assert_eq!(
            format_remaining(Duration::from_secs(2 * 86_400 + 4 * 3_600)),
            "2d 4h"
        );
        assert_eq!(
            format_remaining(Duration::from_secs(3 * 3_600 + 12 * 60)),
            "3h 12m"
        );
        assert_eq!(format_remaining(Duration::from_secs(9 * 60 + 5)), "9m");
        assert_eq!(format_remaining(Duration::from_secs(42)), "42s");
    }

    #[test]
    fn clearing_removes_dirs_files_and_symlinks_without_following() {
        let base = std::env::temp_dir().join(format!(
            "gp-tui-clear-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = base.join("com.yuezk.gpauth");
        fs::create_dir_all(data.join("storage")).unwrap();
        fs::write(data.join("cookies"), "secret").unwrap();
        let outside = base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();
        let link = base.join("cookie.json");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let report = clear_credential_locations(&[
            CredentialLocation {
                path: data.clone(),
                description: "gpauth",
            },
            CredentialLocation {
                path: link.clone(),
                description: "link",
            },
            CredentialLocation {
                path: base.join("missing"),
                description: "missing",
            },
            CredentialLocation {
                path: PathBuf::from("relative"),
                description: "relative",
            },
        ]);

        assert_eq!(report.removed, vec![data.clone(), link.clone()]);
        assert_eq!(report.failed.len(), 1);
        assert!(!data.exists());
        assert!(fs::symlink_metadata(&link).is_err());
        assert!(outside.join("keep").exists(), "symlink target must survive");
        assert!(report.summary().contains("removed 2"));
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn settings_default_off_and_round_trip() {
        let settings = SessionSettings::default();
        assert!(settings.is_default());
        let text = toml::to_string(&SessionSettings {
            auto_reconnect: true,
            reconnect_on_network_change: false,
        })
        .unwrap();
        let parsed: SessionSettings = toml::from_str(&text).unwrap();
        assert!(parsed.auto_reconnect);
        assert!(!parsed.reconnect_on_network_change);
    }
}
