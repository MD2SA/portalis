use std::cmp::Ordering;
use std::fmt;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

pub(crate) const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
const RELEASES_API_URL: &str = "https://api.github.com/repos/MD2SA/portalis/releases/latest";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/MD2SA/portalis/releases/";
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const CURL_TIMEOUT_SECS: &str = "10";
const MAX_RELEASE_URL_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) major: u64,
    pub(crate) minor: u64,
    pub(crate) patch: u64,
}

impl Version {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let mut parts = value.trim().split('.');
        let major = parse_component(parts.next()?)?;
        let minor = parse_component(parts.next()?)?;
        let patch = parse_component(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    pub(crate) fn parse_release_tag(tag: &str) -> Option<Self> {
        let body = tag.trim().strip_prefix('v')?;
        Self::parse(body)
    }
}

fn parse_component(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseInfo {
    pub(crate) version: Version,
    pub(crate) url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CheckResult {
    UpToDate { latest: Version },
    Available(ReleaseInfo),
}

#[derive(Debug, Deserialize)]
struct ReleaseJson {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

fn valid_release_url(url: &str) -> bool {
    url.len() > RELEASE_PAGE_PREFIX.len()
        && url.len() <= MAX_RELEASE_URL_BYTES
        && url.starts_with(RELEASE_PAGE_PREFIX)
        && !url.contains("..")
        && url.bytes().all(|byte| byte.is_ascii_graphic())
}

pub(crate) fn parse_release_json(body: &str) -> Result<ReleaseInfo, String> {
    let release: ReleaseJson =
        serde_json::from_str(body).map_err(|error| format!("Invalid release response: {error}"))?;
    if release.draft || release.prerelease {
        return Err("Latest release is not a stable release".to_string());
    }
    let version = Version::parse_release_tag(&release.tag_name)
        .ok_or_else(|| format!("Invalid release tag: {}", release.tag_name.trim()))?;
    let url = release.html_url.trim();
    if !valid_release_url(url) {
        return Err("Release page URL is not from the project repository".to_string());
    }
    Ok(ReleaseInfo {
        version,
        url: url.to_string(),
    })
}

pub(crate) fn evaluate_release(release: ReleaseInfo, current: &Version) -> CheckResult {
    if release.version > *current {
        CheckResult::Available(release)
    } else {
        CheckResult::UpToDate {
            latest: release.version,
        }
    }
}

pub(crate) fn should_check_now(
    enabled: bool,
    last_check_secs: Option<u64>,
    now_secs: u64,
    vpn_active: bool,
) -> bool {
    enabled
        && !vpn_active
        && last_check_secs
            .is_none_or(|last| last > now_secs || now_secs - last >= CHECK_INTERVAL_SECS)
}

fn latest_attempt(persisted: Option<u64>, memory: Option<u64>, now: u64) -> Option<u64> {
    [persisted, memory]
        .into_iter()
        .flatten()
        .filter(|&attempt| attempt <= now)
        .max()
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn fetch_body(current_version: &str) -> Result<String, String> {
    let mut child = Command::new("curl")
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("--proto")
        .arg("=https")
        .arg("--max-time")
        .arg(CURL_TIMEOUT_SECS)
        .arg("--max-filesize")
        .arg(MAX_RESPONSE_BYTES.to_string())
        .arg("--user-agent")
        .arg(format!("portalis/{current_version}"))
        .arg("--header")
        .arg("Accept: application/vnd.github+json")
        .arg(RELEASES_API_URL)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run curl: {error}"))?;

    let mut body = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        stdout
            .take(MAX_RESPONSE_BYTES as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|error| {
                let _ = child.kill();
                format!("Could not read release response: {error}")
            })?;
    }
    if body.len() > MAX_RESPONSE_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Release response was too large".to_string());
    }

    let status = child
        .wait()
        .map_err(|error| format!("Could not wait for curl: {error}"))?;
    if !status.success() {
        let mut stderr = Vec::new();
        if let Some(pipe) = child.stderr.take() {
            let _ = pipe.take(2048).read_to_end(&mut stderr);
        }
        let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("curl exited with {status}")
        } else {
            format!("curl exited with {status}: {stderr}")
        });
    }
    String::from_utf8(body).map_err(|_| "Release response was not valid UTF-8".to_string())
}

pub(crate) fn check_for_update(current_version: &str) -> Result<CheckResult, String> {
    let current = Version::parse(current_version)
        .ok_or_else(|| "Running version is not valid semver".to_string())?;
    let body = fetch_body(current_version)?;
    let release = parse_release_json(&body)?;
    Ok(evaluate_release(release, &current))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) checking: bool,
    pub(crate) result: Option<CheckResult>,
}

pub(crate) struct Checker {
    snapshot: Snapshot,
    receiver: Option<Receiver<Result<CheckResult, String>>>,
    last_attempt: Option<u64>,
}

impl Checker {
    pub(crate) fn new() -> Self {
        Self {
            snapshot: Snapshot::default(),
            receiver: None,
            last_attempt: None,
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.snapshot.clone()
    }

    pub(crate) fn should_start(
        &self,
        enabled: bool,
        persisted_last: Option<u64>,
        now: u64,
        vpn_active: bool,
    ) -> bool {
        if self.receiver.is_some() {
            return false;
        }
        let last = latest_attempt(persisted_last, self.last_attempt, now);
        should_check_now(enabled, last, now, vpn_active)
    }

    pub(crate) fn mark_attempt(&mut self, now: u64) {
        self.last_attempt = Some(now);
    }

    pub(crate) fn start(&mut self, current_version: &str) -> Result<(), String> {
        if self.receiver.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        let version = current_version.to_string();
        std::thread::Builder::new()
            .name("portalis-update-check".to_string())
            .spawn(move || {
                let result = check_for_update(&version);
                let _ = tx.send(result);
            })
            .map_err(|error| format!("Could not start update check: {error}"))?;
        self.receiver = Some(rx);
        self.snapshot.checking = true;
        Ok(())
    }

    pub(crate) fn poll(&mut self) -> Option<Result<CheckResult, String>> {
        let receiver = self.receiver.as_ref()?;
        match receiver.try_recv() {
            Ok(result) => {
                self.receiver = None;
                self.snapshot.checking = false;
                if let Ok(check) = &result {
                    self.snapshot.result = Some(check.clone());
                }
                Some(result)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.receiver = None;
                self.snapshot.checking = false;
                Some(Err("Update check stopped".to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests;
