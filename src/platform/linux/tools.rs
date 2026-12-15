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

/// Linux [`ToolLocator`] with injectable environment, `PATH` directories and
/// cached resolutions. The environment snapshot is never mutated.
pub struct LinuxToolLocator {
    env: EnvSnapshot,
    path_dirs: Vec<PathBuf>,
    common_dirs: Vec<PathBuf>,
    globalprotect_extra_dirs: Vec<PathBuf>,
    cache: Mutex<HashMap<ToolId, Result<ResolvedTool, Unavailable>>>,
}

impl LinuxToolLocator {
    /// Create a locator from an injected environment snapshot and `PATH`-ordered
    /// directories. Common fallback directories are the standard Linux paths.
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

    /// Replace the common fallback directories (useful for tests or unusual
    /// layouts).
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

    /// Environment snapshot used for overrides.
    pub fn env(&self) -> &EnvSnapshot {
        &self.env
    }

    /// Ordered `(directory, source)` search list for `tool`, deduplicated
    /// (symlinked directories such as `/bin` and `/usr/bin` count once).
    /// Relative `PATH` entries are ignored so resolved paths are absolute.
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
mod tests {
    use super::*;
    use crate::platform::linux::test_support::TempDir;

    fn locator_with(path: &Path, env: EnvSnapshot) -> LinuxToolLocator {
        LinuxToolLocator::new(env, vec![path.to_path_buf()])
            .with_common_dirs(Vec::<PathBuf>::new())
            .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
    }

    #[test]
    fn resolves_from_path_with_executable_check() {
        let dir = TempDir::new("tools-path");
        let fake = dir.write_script("gpclient", "exit 0");
        let locator = locator_with(dir.path(), EnvSnapshot::new());
        let resolved = locator
            .resolve(ToolId::Gpclient)
            .expect("gpclient resolved");
        assert_eq!(resolved.path, fake);
        assert_eq!(resolved.source, ToolSource::Path);
        assert!(locator.is_available(ToolId::Gpclient));
        assert_eq!(locator.locate(ToolId::Gpauth), None);
    }

    #[test]
    fn path_takes_precedence_over_common_dirs() {
        let path_dir = TempDir::new("tools-path-dir");
        let common_dir = TempDir::new("tools-common-dir");
        let from_path = path_dir.write_script("gpauth", "exit 0");
        common_dir.write_script("gpauth", "exit 0");
        let locator =
            LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
                .with_common_dirs(vec![common_dir.path().to_path_buf()])
                .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
        let resolved = locator.resolve(ToolId::Gpauth).unwrap();
        assert_eq!(resolved.path, from_path);
        assert_eq!(resolved.source, ToolSource::Path);
    }

    #[test]
    fn falls_back_to_common_dirs_and_dedups_candidates() {
        let path_dir = TempDir::new("tools-fallback-path");
        let common_dir = TempDir::new("tools-fallback-common");
        let fake = common_dir.write_script("sudo", "exit 0");
        let locator =
            LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
                .with_common_dirs(vec![
                    path_dir.path().to_path_buf(),
                    common_dir.path().to_path_buf(),
                    common_dir.path().to_path_buf(),
                ])
                .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
        let resolved = locator.resolve(ToolId::Sudo).unwrap();
        assert_eq!(resolved.path, fake);
        assert_eq!(resolved.source, ToolSource::CommonDir);
        let candidates = locator.candidate_dirs(ToolId::Sudo);
        assert_eq!(candidates.len(), 2);
    }

    #[test]
    fn globalprotect_searches_its_extra_directory() {
        let path_dir = TempDir::new("tools-gp-path");
        let extra_dir = TempDir::new("tools-gp-extra");
        let fake = extra_dir.write_script("globalprotect", "exit 0");
        let locator =
            LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
                .with_common_dirs(Vec::<PathBuf>::new())
                .with_globalprotect_extra_dirs(vec![extra_dir.path().to_path_buf()]);
        let resolved = locator.resolve(ToolId::Globalprotect).unwrap();
        assert_eq!(resolved.path, fake);
        assert_eq!(resolved.source, ToolSource::CommonDir);
        // Other tools do not search the GlobalProtect-specific directory.
        extra_dir.write_script("gpclient", "exit 0");
        assert!(matches!(
            locator.resolve(ToolId::Gpclient),
            Err(Unavailable {
                reason: UnavailableReason::NotFound { .. },
                ..
            })
        ));
    }

    #[test]
    fn env_override_wins_over_path_and_is_validated() {
        let path_dir = TempDir::new("tools-override-path");
        let override_dir = TempDir::new("tools-override-dir");
        path_dir.write_script("gpclient", "exit 0");
        let override_bin = override_dir.write_script("custom-gpclient", "exit 0");
        let env = EnvSnapshot::new().with("GP_TUI_TOOL_GPCLIENT", override_bin.as_os_str());
        let locator = locator_with(path_dir.path(), env);
        let resolved = locator.resolve(ToolId::Gpclient).unwrap();
        assert_eq!(resolved.path, override_bin);
        assert_eq!(resolved.source, ToolSource::Override);
    }

    #[test]
    fn invalid_overrides_are_typed_errors() {
        let path_dir = TempDir::new("tools-bad-override");
        let nonexec = path_dir.write_file("gpclient-noexec", b"#!/bin/sh\n", 0o644);
        let subdir = path_dir.mkdir("gpclient-dir");

        let cases = [
            ("GP_TUI_TOOL_GPCLIENT", ""),
            ("GP_TUI_TOOL_GPCLIENT", "relative/gpclient"),
            ("GP_TUI_TOOL_GPCLIENT", "/definitely/not/here/gpclient"),
        ];
        for (key, value) in cases {
            let locator = locator_with(path_dir.path(), EnvSnapshot::new().with(key, value));
            let error = locator.resolve(ToolId::Gpclient).unwrap_err();
            assert!(
                matches!(error.reason, UnavailableReason::InvalidOverride { .. }),
                "unexpected reason for {value:?}: {error:?}"
            );
        }

        let nonexec_locator = locator_with(
            path_dir.path(),
            EnvSnapshot::new().with("GP_TUI_TOOL_GPCLIENT", nonexec.as_os_str()),
        );
        assert!(matches!(
            nonexec_locator
                .resolve(ToolId::Gpclient)
                .unwrap_err()
                .reason,
            UnavailableReason::InvalidOverride { .. }
        ));

        let dir_locator = locator_with(
            path_dir.path(),
            EnvSnapshot::new().with("GP_TUI_TOOL_GPCLIENT", subdir.as_os_str()),
        );
        assert!(matches!(
            dir_locator.resolve(ToolId::Gpclient).unwrap_err().reason,
            UnavailableReason::InvalidOverride { .. }
        ));
    }

    #[test]
    fn reports_not_executable_and_not_found_with_searched_dirs() {
        let dir = TempDir::new("tools-nonexec");
        let common = TempDir::new("tools-nonexec-common");
        dir.write_file("gpclient", b"#!/bin/sh\n", 0o644);
        let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![dir.path().to_path_buf()])
            .with_common_dirs(vec![common.path().to_path_buf()])
            .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
        let error = locator.resolve(ToolId::Gpclient).unwrap_err();
        match error.reason {
            UnavailableReason::NotExecutable { path, .. } => {
                assert_eq!(path, dir.join("gpclient"))
            }
            other => panic!("unexpected reason: {other:?}"),
        }

        let missing = locator.resolve(ToolId::Gpauth).unwrap_err();
        match missing.reason {
            UnavailableReason::NotFound { searched } => {
                assert_eq!(
                    searched,
                    vec![dir.path().to_path_buf(), common.path().to_path_buf()]
                );
            }
            other => panic!("unexpected reason: {other:?}"),
        }
    }

    #[test]
    fn relative_path_entries_are_ignored_and_results_are_absolute() {
        let locator =
            LinuxToolLocator::new(EnvSnapshot::new(), vec![PathBuf::from("relative-bin")])
                .with_common_dirs(Vec::<PathBuf>::new())
                .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
        let error = locator.resolve(ToolId::Gpclient).unwrap_err();
        match error.reason {
            UnavailableReason::NotFound { searched } => assert!(searched.is_empty()),
            other => panic!("unexpected reason: {other:?}"),
        }
    }

    #[test]
    fn caches_resolution_results() {
        let dir = TempDir::new("tools-cache");
        dir.write_script("sv", "exit 0");
        let locator = locator_with(dir.path(), EnvSnapshot::new());
        let first = locator.resolve(ToolId::Sv).unwrap();
        std::fs::remove_file(&first.path).unwrap();
        let second = locator.resolve(ToolId::Sv).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn missing_tool_display_lists_searched_dirs_and_env_var() {
        let dir = TempDir::new("tools-display");
        let locator = locator_with(dir.path(), EnvSnapshot::new());
        let missing = locator.resolve(ToolId::RcService).unwrap_err();
        let text = missing.to_string();
        assert!(text.contains("rc-service"));
        assert!(text.contains(&dir.path().display().to_string()));

        let invalid = locator_with(
            dir.path(),
            EnvSnapshot::new().with("GP_TUI_TOOL_RC_SERVICE", "relative"),
        )
        .resolve(ToolId::RcService)
        .unwrap_err();
        assert!(invalid.to_string().contains("GP_TUI_TOOL_RC_SERVICE"));
    }

    #[test]
    fn from_env_uses_process_environment_without_mutating_it() {
        let locator = LinuxToolLocator::from_env();
        // At minimum the standard common directories are searched for a tool
        // that is certainly absent on a test host; resolution must not panic.
        let _ = locator.resolve(ToolId::Globalprotect);
        let candidates = locator.candidate_dirs(ToolId::Ip);
        assert!(!candidates.is_empty());
    }
}
