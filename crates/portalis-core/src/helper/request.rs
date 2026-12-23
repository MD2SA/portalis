use crate::backend::gpclient::gpclient_connect_args_for;
use crate::config::ConnectTarget;
use crate::options::{
    expand_home, root_protected, vpnc_script_path_allowed, OptionField, VPNC_SCRIPT_ALLOWLIST,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

use super::MAX_PAYLOAD_BYTES;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectRequest {
    pub target: ConnectTarget,
    pub payload_hex: String,
}

impl fmt::Debug for ConnectRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConnectRequest")
            .field("target", &self.target)
            .field("payload_hex", &"<redacted>")
            .finish()
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        encoded.push(HEX[usize::from(byte >> 4)] as char);
        encoded.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn decode_hex(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex payload has an odd number of digits".to_string());
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let Some(high) = hex_nibble(pair[0]) else {
            decoded.zeroize();
            return Err("hex payload contains an invalid digit".to_string());
        };
        let Some(low) = hex_nibble(pair[1]) else {
            decoded.zeroize();
            return Err("hex payload contains an invalid digit".to_string());
        };
        decoded.push((high << 4) | low);
    }
    Ok(decoded)
}

pub fn owner_allowed(
    uid: u32,
    mode: u32,
    invoking_uid: u32,
    allow_world_readable_root: bool,
) -> bool {
    uid == invoking_uid || (allow_world_readable_root && uid == 0 && mode & 0o004 != 0)
}

fn validate_token(name: &str, value: &str, required: bool) -> Result<(), String> {
    if required && value.is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    if value.starts_with('-') {
        return Err(format!("{name} must not start with '-'"));
    }
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(format!(
            "{name} must not contain whitespace or control characters"
        ));
    }
    Ok(())
}

pub fn file_error(field: &str) -> String {
    format!("{field}: file is missing or not allowed")
}

fn option_field_name(field: OptionField) -> Option<&'static str> {
    match field {
        OptionField::HipScript => Some("hip_script"),
        OptionField::Certificate => Some("certificate"),
        OptionField::SslKey => Some("ssl_key"),
        OptionField::VpncScript => Some("vpnc_script"),
        _ => None,
    }
}

fn canonical_metadata(path: &str, label: &str) -> Result<(PathBuf, fs::Metadata), String> {
    let expanded = expand_home(path.trim());
    let canonical = fs::canonicalize(&expanded)
        .map_err(|error| format!("{label} cannot be resolved: {error}"))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|error| format!("{label} metadata cannot be read: {error}"))?;
    Ok((canonical, metadata))
}

pub fn validate_root_ancestors(path: &Path, label: &str) -> Result<(), String> {
    for ancestor in path.ancestors().skip(1) {
        let directory = fs::metadata(ancestor)
            .map_err(|error| format!("{label} directory cannot be read: {error}"))?;
        if !directory.is_dir() {
            return Err(format!("{label} has a non-directory parent"));
        }
        if !root_protected(directory.uid(), directory.mode()) {
            return Err(format!(
                "{label} directory {} must be owned by root with no group or other write permission",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_vpnc_script(script: &str) -> Result<PathBuf, String> {
    let (canonical, metadata) = canonical_metadata(script, "vpnc_script")?;
    if !metadata.is_file() {
        return Err("vpnc_script must be a regular file".to_string());
    }
    if !root_protected(metadata.uid(), metadata.mode()) {
        return Err(
            "vpnc_script must be owned by root with no group or other write permission".to_string(),
        );
    }
    validate_root_ancestors(&canonical, "vpnc_script")?;
    if !vpnc_script_path_allowed(&canonical) {
        return Err(
            "vpnc_script must be a vpnc-script installed by your system or placed in /etc/vpnc/"
                .to_string(),
        );
    }
    Ok(canonical)
}

pub(super) fn select_default_vpnc_script(
    candidates: &[&str],
    validate: impl Fn(&str) -> Result<PathBuf, String>,
) -> Option<PathBuf> {
    candidates
        .iter()
        .find_map(|candidate| validate(candidate).ok())
}

pub fn default_vpnc_script() -> Option<PathBuf> {
    select_default_vpnc_script(VPNC_SCRIPT_ALLOWLIST, validate_vpnc_script)
}

pub const NO_TRUSTED_VPNC_SCRIPT: &str = "No trusted vpnc-script found. Install vpnc-scripts.";

pub fn ensure_vpnc_script(
    req: &mut ConnectRequest,
    resolve: impl FnOnce() -> Option<PathBuf>,
) -> Result<(), String> {
    if !req.target.options.vpnc_script.trim().is_empty() {
        return Ok(());
    }
    let Some(script) = resolve() else {
        return Err(NO_TRUSTED_VPNC_SCRIPT.to_string());
    };
    req.target.options.vpnc_script = script.display().to_string();
    Ok(())
}

fn validate_owned_file(
    path: &str,
    label: &str,
    invoking_uid: u32,
    require_regular_file: bool,
    allow_world_readable_root: bool,
) -> Result<PathBuf, String> {
    let (canonical, metadata) = canonical_metadata(path, label)?;
    if require_regular_file && !metadata.is_file() {
        return Err(format!("{label} must be a regular file"));
    }
    if !owner_allowed(
        metadata.uid(),
        metadata.mode(),
        invoking_uid,
        allow_world_readable_root,
    ) {
        return Err(format!(
            "{label} must be owned by the invoking user or a world-readable root file"
        ));
    }
    Ok(canonical)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CanonicalPaths {
    pub(crate) vpnc_script: Option<PathBuf>,
    pub(crate) certificate: Option<PathBuf>,
    pub(crate) ssl_key: Option<PathBuf>,
    pub(crate) hip_script: Option<PathBuf>,
}

impl CanonicalPaths {
    pub fn certificate(&self) -> Option<&Path> {
        self.certificate.as_deref()
    }

    pub fn ssl_key(&self) -> Option<&Path> {
        self.ssl_key.as_deref()
    }

    pub fn hip_script(&self) -> Option<&Path> {
        self.hip_script.as_deref()
    }
}

pub fn validate_payload(payload: &[u8]) -> Result<(), String> {
    if payload
        .iter()
        .any(|&byte| matches!(byte, b'\n' | b'\r' | 0))
    {
        return Err("invalid payload".to_string());
    }
    if payload.is_empty() {
        return Err("payload must not be empty".to_string());
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err("payload is too large".to_string());
    }
    Ok(())
}

pub fn validate_request(req: &ConnectRequest, invoking_uid: u32) -> Result<CanonicalPaths, String> {
    let mut payload = decode_hex(&req.payload_hex)?;
    let result = validate_request_with_payload(req, invoking_uid, &payload);
    payload.zeroize();
    result
}

pub fn validate_request_with_payload(
    req: &ConnectRequest,
    invoking_uid: u32,
    payload: &[u8],
) -> Result<CanonicalPaths, String> {
    let options = &req.target.options;
    // The app expands `~/` as the invoking user; the root helper must never resolve ~.
    for (field, value) in [
        ("certificate", &options.certificate),
        ("ssl_key", &options.ssl_key),
        ("hip_script", &options.hip_script),
        ("vpnc_script", &options.vpnc_script),
    ] {
        let path = value.trim();
        if !path.is_empty() && !path.starts_with('/') {
            return Err(format!("{field} must be an absolute path"));
        }
    }
    options
        .validate()
        .map_err(|error| format!("invalid connection option: {error}"))?;
    options
        .validate_with_files()
        .map_err(|error| match option_field_name(error.field) {
            Some(field) => file_error(field),
            None => format!("invalid connection option or file: {error}"),
        })?;

    validate_token("host", &req.target.host, true)?;
    validate_token("username", &req.target.username, false)?;

    let mut paths = CanonicalPaths::default();
    if !options.vpnc_script.trim().is_empty() {
        paths.vpnc_script = Some(
            validate_vpnc_script(&options.vpnc_script).map_err(|_| file_error("vpnc_script"))?,
        );
    }
    if !options.certificate.trim().is_empty() {
        paths.certificate = Some(
            validate_owned_file(
                &options.certificate,
                "certificate",
                invoking_uid,
                true,
                true,
            )
            .map_err(|_| file_error("certificate"))?,
        );
    }
    if !options.ssl_key.trim().is_empty() {
        paths.ssl_key = Some(
            validate_owned_file(&options.ssl_key, "ssl_key", invoking_uid, true, true)
                .map_err(|_| file_error("ssl_key"))?,
        );
    }
    if !options.hip_script.trim().is_empty() {
        paths.hip_script = Some(
            validate_owned_file(&options.hip_script, "hip_script", invoking_uid, true, false)
                .map_err(|_| file_error("hip_script"))?,
        );
    }

    validate_payload(payload)?;
    Ok(paths)
}

// Rewrite paths to the canonical ones validation approved, so argv cannot follow a swapped symlink.
pub fn apply_canonical_paths(req: &mut ConnectRequest, paths: &CanonicalPaths) {
    let options = &mut req.target.options;
    if let Some(path) = &paths.vpnc_script {
        options.vpnc_script = path.display().to_string();
    }
    if let Some(path) = &paths.certificate {
        options.certificate = path.display().to_string();
    }
    if let Some(path) = &paths.ssl_key {
        options.ssl_key = path.display().to_string();
    }
    if let Some(path) = &paths.hip_script {
        options.hip_script = path.display().to_string();
    }
}

pub fn build_argv(req: &ConnectRequest, invoking_user: &str) -> Vec<String> {
    gpclient_connect_args_for(&req.target, Some(invoking_user.to_string()))
}
