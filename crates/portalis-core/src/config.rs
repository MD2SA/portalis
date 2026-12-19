use crate::session::SessionSettings;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::options::{validate_extra_arg, DPD_RANGE, MTU_RANGE, RECONNECT_RANGE};
pub use crate::options::{
    AuthBrowser, AuthMethod, ConnectionOptions, CscMode, KnownGateway, OptionError, OptionField,
};

fn default_backend() -> String {
    "auto".to_string()
}

pub fn normalize_server(value: &str) -> String {
    value
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

mod migration;
mod profiles;
mod storage;
mod types;

pub use types::*;

#[cfg(test)]
mod tests;
