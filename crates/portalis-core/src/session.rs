use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionSettings {
    pub auto_reconnect: bool,
    pub reconnect_on_network_change: bool,
}

impl SessionSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub expires_at: SystemTime,
    pub lifetime: Option<Duration>,
    pub warning_prior: Option<Duration>,
    // No backend can extend in place, so UI copy must not imply it can.
    pub gateway_allows_extension: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExpiryWarning {
    TenMinutes,
    TwoMinutes,
}

impl ExpiryWarning {
    pub const fn threshold(self) -> Duration {
        match self {
            Self::TenMinutes => Duration::from_secs(10 * 60),
            Self::TwoMinutes => Duration::from_secs(2 * 60),
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReconnectReason {
    Retry,
    SwitchGateway,
    ClearCredentials,
    ExtendSession,
    AutoReconnect,
    NetworkChanged,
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

    pub fn is_user_initiated(self) -> bool {
        matches!(
            self,
            Self::Retry | Self::SwitchGateway | Self::ClearCredentials | Self::ExtendSession
        )
    }
}

pub const RECONNECT_DELAYS: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(40),
    Duration::from_secs(60),
];

pub const MAX_RECONNECT_ATTEMPTS: u32 = RECONNECT_DELAYS.len() as u32;

pub fn reconnect_delay(attempt: u32) -> Option<Duration> {
    if attempt == 0 {
        return None;
    }
    RECONNECT_DELAYS.get(attempt as usize - 1).copied()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayInfo {
    pub name: String,
    pub host: String,
}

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

// `user_expires` wins; otherwise the line's RFC 3339 stamp plus `lifetime_secs` is used.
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

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialLocation {
    pub path: PathBuf,
    pub description: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialClearReport {
    pub removed: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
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
        parts.join(". ")
    }
}

// Symlinks are unlinked, not followed, so a link cannot redirect deletion elsewhere.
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
mod tests;
