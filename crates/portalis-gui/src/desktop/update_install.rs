use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use sha2::{Digest, Sha256};

use super::update_check::Version;

mod plan;

const MAX_CHECKSUM_BYTES: u64 = 256 * 1024;
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
const CURL_CONNECT_TIMEOUT_SECS: &str = "15";
const CURL_MAX_TIME_SECS: &str = "300";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Preparing,
    Downloading,
    Verifying,
    Installing,
}

pub(crate) const QUIT_BLOCKED_NOTICE: &str = "Wait for the update to finish.";

pub(crate) fn quit_blocked_by_update(state: &State) -> bool {
    matches!(
        state,
        State::Running {
            stage: Stage::Installing,
            ..
        }
    )
}

impl Stage {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Stage::Preparing => "Preparing update…",
            Stage::Downloading => "Downloading update…",
            Stage::Verifying => "Verifying download…",
            Stage::Installing => "Installing update…",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum State {
    #[default]
    Idle,
    Running {
        version: Version,
        stage: Stage,
    },
    Installed {
        version: Version,
    },
    Failed {
        version: Version,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Poll {
    Unchanged,
    Progress,
    Installed(Version),
    Failed { version: Version, message: String },
}

enum Message {
    Stage(Stage),
    Done(Result<(), String>),
}

pub(crate) struct Updater {
    state: State,
    receiver: Option<Receiver<Message>>,
}

impl Updater {
    pub(crate) fn new() -> Self {
        Self {
            state: State::Idle,
            receiver: None,
        }
    }

    pub(crate) fn snapshot(&self) -> State {
        self.state.clone()
    }

    pub(crate) fn start(&mut self, version: Version) -> Result<(), String> {
        if self.receiver.is_some() {
            return Ok(());
        }
        if matches!(self.state, State::Installed { .. }) {
            return Err("The update is already installed. Restart portalis to finish.".to_string());
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("portalis-update-install".to_string())
            .spawn(move || {
                let result = install(version, |stage| {
                    let _ = tx.send(Message::Stage(stage));
                });
                let _ = tx.send(Message::Done(result));
            })
            .map_err(|error| format!("Could not start the update: {error}"))?;
        self.receiver = Some(rx);
        self.state = State::Running {
            version,
            stage: Stage::Preparing,
        };
        Ok(())
    }

    pub(crate) fn fail(&mut self, version: Version, message: String) {
        if self.receiver.is_none() && !matches!(self.state, State::Installed { .. }) {
            self.state = State::Failed { version, message };
        }
    }

    pub(crate) fn poll(&mut self) -> Poll {
        let Some(receiver) = self.receiver.take() else {
            return Poll::Unchanged;
        };
        let mut progressed = false;
        let mut finished = None;
        loop {
            match receiver.try_recv() {
                Ok(Message::Stage(stage)) => {
                    if let State::Running { stage: current, .. } = &mut self.state {
                        if *current != stage {
                            *current = stage;
                            progressed = true;
                        }
                    }
                }
                Ok(Message::Done(result)) => {
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Err("The update stopped unexpectedly.".to_string()));
                    break;
                }
            }
        }
        if let Some(result) = finished {
            let State::Running { version, .. } = self.state else {
                return Poll::Unchanged;
            };
            return match result {
                Ok(()) => {
                    self.state = State::Installed { version };
                    Poll::Installed(version)
                }
                Err(message) => {
                    self.state = State::Failed {
                        version,
                        message: message.clone(),
                    };
                    Poll::Failed { version, message }
                }
            };
        }
        self.receiver = Some(receiver);
        if progressed {
            Poll::Progress
        } else {
            Poll::Unchanged
        }
    }
}

fn install(version: Version, progress: impl Fn(Stage)) -> Result<(), String> {
    progress(Stage::Preparing);
    let plan = plan::detect(version)?;
    progress(Stage::Downloading);
    let dir = staging_dir()?;
    let checksums = dir.path().join("SHA256SUMS");
    let asset = dir.path().join(&plan.asset);
    fetch(&plan.checksums_url, &checksums, version, MAX_CHECKSUM_BYTES)?;
    fetch(&plan.asset_url, &asset, version, MAX_ASSET_BYTES)?;
    progress(Stage::Verifying);
    let expected_sha256 = verify_sha256(&checksums, &plan.asset, &asset)?;
    progress(Stage::Installing);
    plan::run_install(&plan, &asset, dir.path(), &expected_sha256)
}

fn staging_dir() -> Result<tempfile::TempDir, String> {
    let base = std::env::temp_dir();
    let base = if base.is_absolute() {
        base
    } else {
        PathBuf::from("/tmp")
    };
    let dir = tempfile::Builder::new()
        .prefix("portalis-update-")
        .tempdir_in(base)
        .map_err(|error| format!("Could not create a temporary directory: {error}"))?;
    // apt's unprivileged download method reads local packages as _apt.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755))
        .map_err(|error| format!("Could not prepare the update directory: {error}"))?;
    Ok(dir)
}

fn fetch(url: &str, dest: &Path, version: Version, max_bytes: u64) -> Result<(), String> {
    let curl = plan::require_tool("curl")?;
    let max_filesize = max_bytes.to_string();
    let user_agent = format!("portalis/{version}");
    let output = Command::new(curl)
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("--location")
        .arg("--proto")
        .arg("=https")
        .arg("--proto-redir")
        .arg("=https")
        .arg("--connect-timeout")
        .arg(CURL_CONNECT_TIMEOUT_SECS)
        .arg("--max-time")
        .arg(CURL_MAX_TIME_SECS)
        .arg("--max-filesize")
        .arg(&max_filesize)
        .arg("--user-agent")
        .arg(&user_agent)
        .arg("--output")
        .arg(dest)
        .arg("--url")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run curl: {error}"))?;
    if !output.status.success() {
        return Err(format!("Download failed: {}", error_detail(&output)));
    }
    let size = fs::metadata(dest)
        .map_err(|error| format!("Could not read the downloaded file: {error}"))?
        .len();
    if size > max_bytes {
        return Err("The downloaded file is too large.".to_string());
    }
    fs::set_permissions(dest, fs::Permissions::from_mode(0o644))
        .map_err(|error| format!("Could not prepare the downloaded file: {error}"))?;
    Ok(())
}

fn verify_sha256(checksums_path: &Path, asset: &str, asset_path: &Path) -> Result<String, String> {
    let size = fs::metadata(checksums_path)
        .map_err(|error| format!("Could not read SHA256SUMS: {error}"))?
        .len();
    if size > MAX_CHECKSUM_BYTES {
        return Err("SHA256SUMS is too large.".to_string());
    }
    let text = fs::read_to_string(checksums_path)
        .map_err(|error| format!("Could not read SHA256SUMS: {error}"))?;
    let expected = parse_checksums(&text, asset)?;
    let actual = file_sha256(asset_path)?;
    if actual != expected {
        return Err(format!("Checksum mismatch for {asset}."));
    }
    Ok(expected)
}

fn parse_checksums(text: &str, asset: &str) -> Result<String, String> {
    let mut found = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err("SHA256SUMS is malformed.".to_string());
        };
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err("SHA256SUMS contains an invalid file name.".to_string());
        }
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("SHA256SUMS contains an invalid checksum.".to_string());
        }
        if name == asset {
            if found.is_some() {
                return Err(format!("SHA256SUMS lists {asset} more than once."));
            }
            found = Some(hash.to_ascii_lowercase());
        }
    }
    found.ok_or_else(|| format!("SHA256SUMS has no entry for {asset}."))
}

fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("Could not open the update file: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Could not read the update file: {error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let digest = digest.as_slice();
    let mut hex = String::with_capacity(digest.len() * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        hex.push(HEX[(byte >> 4) as usize] as char);
        hex.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(hex)
}

pub(super) fn find_tool(name: &str) -> Option<PathBuf> {
    plan::find_tool(name)
}

pub(super) fn error_detail(output: &Output) -> String {
    let detail = last_line(&output.stderr).or_else(|| last_line(&output.stdout));
    let detail = detail.unwrap_or_else(|| format!("exit status {}", output.status));
    shorten(&detail, 240)
}

fn last_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests;
