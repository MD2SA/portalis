use super::*;
use std::io::{Read, Seek, SeekFrom};

const SESSION_LOG_SCAN_LINES: usize = 2000;
const LOG_TAIL_MAX_BYTES: u64 = 1024 * 1024;

impl GpclientBackend {
    pub fn gpclient_log_path(&self) -> Option<PathBuf> {
        self.platform.paths.gpclient_log_file()
    }

    // gpclient 3.x logs the lifetime once the tunnel is up; older versions do not.
    pub fn session_info(&self) -> Option<SessionInfo> {
        let path = self.gpclient_log_path()?;
        let lines = read_log_tail(&path, SESSION_LOG_SCAN_LINES).ok()?;
        parse_gpclient_session_info(&lines)
    }

    pub fn known_gateways(&self) -> Vec<GatewayInfo> {
        self.gpclient_log_path()
            .and_then(|path| read_log_tail(&path, SESSION_LOG_SCAN_LINES).ok())
            .map(|lines| parse_gpclient_gateways(&lines))
            .unwrap_or_default()
    }

    // Only user-owned sign-in caches; portalis never stores cookies or uses a keyring.
    pub fn credential_locations(&self) -> Vec<CredentialLocation> {
        let paths = &self.platform.paths;
        [
            (
                paths.gpauth_data_dir(),
                "gpauth embedded-browser cookies and site data",
            ),
            (paths.gpauth_cache_dir(), "gpauth embedded-browser cache"),
            (
                paths.gpclient_cookie_cache_file(),
                "gpclient remembered portal cookie",
            ),
        ]
        .into_iter()
        .filter_map(|(path, description)| path.map(|path| CredentialLocation { path, description }))
        .collect()
    }

    pub fn clear_credentials(&self) -> CredentialClearReport {
        let mut report = clear_credential_locations(&self.credential_locations());
        report.notes.push(
            "Your browser keeps its own SSO session. Sign out there to force a fresh login."
                .to_string(),
        );
        report
    }

    pub fn gpclient_log_tail(&self, max: usize) -> Result<Vec<String>, BackendError> {
        let path = self
            .gpclient_log_path()
            .ok_or_else(|| BackendError::unavailable("cannot determine cache directory"))?;
        read_log_tail(&path, max).map_err(BackendError::failed)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GatewayLog {
    pub portal_count: Option<usize>,
    pub gateways: Vec<KnownGateway>,
    pub current: Option<KnownGateway>,
}

fn parse_gateway_mention(text: &str) -> Option<KnownGateway> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(stripped) = text.strip_suffix(')') {
        if let Some(open) = stripped.rfind(" (") {
            let name = stripped[..open].trim();
            let address = stripped[open + 2..].trim();
            if !address.is_empty() && !address.contains(char::is_whitespace) {
                return Some(KnownGateway {
                    name: name.to_string(),
                    address: address.to_string(),
                });
            }
        }
    }
    if text.contains(char::is_whitespace) {
        return None;
    }
    Some(KnownGateway {
        name: String::new(),
        address: text.to_string(),
    })
}

// gpclient 2.x/3.x logs only the count and each gateway it tries, never the full portal list.
pub fn parse_gateway_log(text: &str) -> GatewayLog {
    const MARKERS: &[&str] = &[
        "Auto-gateway: attempting gateway ",
        "Connecting to the selected gateway: ",
        "Connecting to the only available gateway: ",
    ];
    let mut log = GatewayLog::default();
    for line in text.lines() {
        if let Some(index) = line.find("Found ") {
            let rest = &line[index + "Found ".len()..];
            if let Some(count) = rest.strip_suffix(" gateways in portal config") {
                if let Ok(count) = count.trim().parse() {
                    log.portal_count = Some(count);
                }
                continue;
            }
        }
        for marker in MARKERS {
            let Some(index) = line.find(marker) else {
                continue;
            };
            if let Some(gateway) = parse_gateway_mention(&line[index + marker.len()..]) {
                if !log
                    .gateways
                    .iter()
                    .any(|known| known.address.eq_ignore_ascii_case(&gateway.address))
                {
                    log.gateways.push(gateway.clone());
                }
                log.current = Some(gateway);
            }
            break;
        }
    }
    log
}

pub(super) fn log_tail_from(path: &Path, max: usize) -> Vec<String> {
    read_log_tail(path, max).unwrap_or_default()
}

fn read_log_tail(path: &Path, max: usize) -> Result<Vec<String>, String> {
    let (start, bytes) = (|| -> std::io::Result<(u64, Vec<u8>)> {
        let mut file = fs::File::open(path)?;
        let length = file.metadata()?.len();
        let start = length.saturating_sub(LOG_TAIL_MAX_BYTES);
        if start > 0 {
            file.seek(SeekFrom::Start(start))?;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok((start, bytes))
    })()
    .map_err(|error| format!("reading {}: {error}", path.display()))?;
    let bytes = if start == 0 {
        bytes.as_slice()
    } else {
        match bytes.iter().position(|byte| *byte == b'\n') {
            Some(newline) => &bytes[newline + 1..],
            None => &[],
        }
    };
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let start = lines.len().saturating_sub(max);
    Ok(lines.split_off(start))
}
