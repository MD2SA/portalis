//! Linux tool resolution: explicit overrides, `PATH`, then common fallbacks.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::platform::{
    EnvSnapshot, ResolvedTool, ToolId, ToolLocator, ToolSource, Unavailable, UnavailableReason,
};

/// Fallback directories searched after `PATH`, in order.
pub const COMMON_TOOL_DIRS: &[&str] = &[
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/local/sbin",
    "/usr/sbin",
    "/sbin",
];

/// Tool-specific directories for the vendor GlobalProtect CLI.
pub const GLOBALPROTECT_TOOL_DIRS: &[&str] = &["/opt/paloaltonetworks/globalprotect"];

/// Linux [`ToolLocator`] with injectable environment, `PATH` directories and cached resolutions.
pub struct LinuxToolLocator {
    env: EnvSnapshot,
    path_dirs: Vec<PathBuf>,
    common_dirs: Vec<PathBuf>,
    globalprotect_extra_dirs: Vec<PathBuf>,
    cache: Mutex<HashMap<ToolId, Result<ResolvedTool, Unavailable>>>,
}

impl LinuxToolLocator {
    /// Create a locator from an injected environment snapshot and `PATH`-ordered directories.
    pub fn new(env: EnvSnapshot, path_dirs: Vec<PathBuf>) -> Self {
        Self {
            env,
            path_dirs,
            common_dirs: COMMON_TOOL_DIRS.iter().map(PathBuf::from).collect(),
            globalprotect_extra_dirs: GLOBALPROTECT_TOOL_DIRS.iter().map(PathBuf::from).collect(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Create a locator from the current process environment.
    pub fn from_env() -> Self {
        let env = EnvSnapshot::from_process();
        let path_dirs = env.path_dirs();
        Self::new(env, path_dirs)
    }

    /// Replace the common fallback directories (useful for tests or unusual layouts).
    pub fn with_common_dirs<I, P>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.common_dirs = dirs.into_iter().map(Into::into).collect();
        self.cache
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self
    }

    /// Replace the tool-specific GlobalProtect extra directories.
    pub fn with_globalprotect_extra_dirs<I, P>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.globalprotect_extra_dirs = dirs.into_iter().map(Into::into).collect();
        self.cache
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self
    }

    pub fn env(&self) -> &EnvSnapshot {
        &self.env
    }

    // Relative PATH entries are ignored so resolved paths are absolute.
    pub fn candidate_dirs(&self, tool: ToolId) -> Vec<(PathBuf, ToolSource)> {
        let mut dirs = Vec::new();
        let mut seen = Vec::new();
        for dir in &self.path_dirs {
            push_unique(&mut dirs, &mut seen, dir.clone(), ToolSource::Path);
        }
        for dir in &self.common_dirs {
            push_unique(&mut dirs, &mut seen, dir.clone(), ToolSource::CommonDir);
        }
        if tool == ToolId::Globalprotect {
            for dir in &self.globalprotect_extra_dirs {
                push_unique(&mut dirs, &mut seen, dir.clone(), ToolSource::CommonDir);
            }
        }
        dirs
    }

    fn resolve_uncached(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable> {
        if let Some(override_value) = self.env.get(tool.env_var()) {
            return validate_override(tool, override_value);
        }

        let candidates = self.candidate_dirs(tool);
        let mut searched = Vec::with_capacity(candidates.len());
        let mut first_nonexec: Option<UnavailableReason> = None;
        let mut first_error: Option<UnavailableReason> = None;
        for (dir, source) in candidates {
            searched.push(dir.clone());
            let candidate = dir.join(tool.binary_name());
            match check_executable(&candidate) {
                Candidate::Executable => {
                    return Ok(ResolvedTool {
                        path: candidate,
                        source,
                    })
                }
                Candidate::NotExecutable(detail) => {
                    if first_nonexec.is_none() {
                        first_nonexec = Some(UnavailableReason::NotExecutable {
                            path: candidate,
                            detail,
                        });
                    }
                }
                Candidate::PermissionDenied(detail) => {
                    if first_error.is_none() {
                        first_error = Some(UnavailableReason::PermissionDenied {
                            path: candidate,
                            detail,
                        });
                    }
                }
                Candidate::Io(detail) => {
                    if first_error.is_none() {
                        first_error = Some(UnavailableReason::Io {
                            path: candidate,
                            detail,
                        });
                    }
                }
                Candidate::Missing => {}
            }
        }

        let reason = first_error
            .or(first_nonexec)
            .unwrap_or(UnavailableReason::NotFound { searched });
        Err(Unavailable::new(tool, reason))
    }
}

impl ToolLocator for LinuxToolLocator {
    fn resolve(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable> {
        {
            let cache = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = cache.get(&tool) {
                return cached.clone();
            }
        }
        let resolved = self.resolve_uncached(tool);
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .entry(tool)
            .or_insert_with(|| resolved.clone())
            .clone()
    }
}

enum Candidate {
    Executable,
    NotExecutable(String),
    PermissionDenied(String),
    Io(String),
    Missing,
}

fn check_executable(path: &Path) -> Candidate {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return Candidate::NotExecutable("not a regular file".to_string());
            }
            let mode = metadata.permissions().mode();
            if mode & 0o111 == 0 {
                return Candidate::NotExecutable(format!(
                    "mode {:o} has no execute permission",
                    mode & 0o7777
                ));
            }
            Candidate::Executable
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Candidate::Missing,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            Candidate::PermissionDenied(error.to_string())
        }
        Err(error) => Candidate::Io(error.to_string()),
    }
}

fn validate_override(tool: ToolId, raw: &OsStr) -> Result<ResolvedTool, Unavailable> {
    let value = raw.to_string_lossy().into_owned();
    let invalid = |detail: String| {
        Err(Unavailable::new(
            tool,
            UnavailableReason::InvalidOverride {
                value: value.clone(),
                detail,
            },
        ))
    };
    if raw.is_empty() {
        return invalid("path is empty".to_string());
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return invalid("path must be absolute".to_string());
    }
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return invalid("path is not a regular file".to_string());
            }
            let mode = metadata.permissions().mode();
            if mode & 0o111 == 0 {
                return invalid(format!("file is not executable (mode {:o})", mode & 0o7777));
            }
            Ok(ResolvedTool {
                path: path.to_path_buf(),
                source: ToolSource::Override,
            })
        }
        Err(error) => invalid(format!("cannot access path: {error}")),
    }
}

fn push_unique(
    out: &mut Vec<(PathBuf, ToolSource)>,
    seen: &mut Vec<PathBuf>,
    path: PathBuf,
    source: ToolSource,
) {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return;
    }
    let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    if seen.iter().any(|existing| existing == &key) {
        return;
    }
    seen.push(key);
    out.push((path, source));
}

/// True when `path` is a regular file with at least one execute bit.
pub fn is_executable_file(path: &Path) -> bool {
    matches!(check_executable(path), Candidate::Executable)
}

#[cfg(test)]
mod tests;
