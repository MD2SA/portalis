//! Linux process inspection via procfs and process signalling via `libc`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::platform::{
    ProcessControl, ProcessError, ProcessInfo, ProcessInspector, ProcessLineage, ProcessState,
    Signal, SignalError,
};

/// Procfs-backed [`ProcessInspector`].
#[derive(Debug, Clone)]
pub struct LinuxProcessInspector {
    proc_root: PathBuf,
}

impl LinuxProcessInspector {
    /// Create an inspector rooted at the real `/proc`.
    pub fn new() -> Self {
        Self {
            proc_root: PathBuf::from("/proc"),
        }
    }

    /// Inspect a synthetic or mounted procfs tree at `root`.
    pub fn with_proc_root(root: impl Into<PathBuf>) -> Self {
        Self {
            proc_root: root.into(),
        }
    }

    /// Configured procfs root directory.
    pub fn proc_root(&self) -> &Path {
        &self.proc_root
    }

    fn read_proc_dir(&self) -> Result<fs::ReadDir, ProcessError> {
        fs::read_dir(&self.proc_root).map_err(|error| {
            let path = self.proc_root.clone();
            match error.kind() {
                io::ErrorKind::NotFound => ProcessError::Unsupported {
                    detail: format!("procfs is not mounted at {}", path.display()),
                },
                io::ErrorKind::PermissionDenied => ProcessError::PermissionDenied {
                    pid: None,
                    path,
                    detail: error.to_string(),
                },
                _ => ProcessError::Io {
                    pid: None,
                    path,
                    detail: error.to_string(),
                },
            }
        })
    }

    fn lineage_at(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        let stat_path = self.proc_root.join(pid.to_string()).join("stat");
        let stat = read_proc_string(&stat_path, pid)?;
        parse_stat_lineage(pid, &stat).ok_or_else(|| ProcessError::Io {
            pid: Some(pid),
            path: stat_path,
            detail: "malformed process stat".to_string(),
        })
    }

    fn inspect_at(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        let base = self.proc_root.join(pid.to_string());

        let comm_path = base.join("comm");
        let comm = read_proc_string(&comm_path, pid)?;

        let status_path = base.join("status");
        let status = read_proc_string(&status_path, pid)?;
        let Some(uid) = parse_status_uid(&status) else {
            return Err(ProcessError::Io {
                pid: Some(pid),
                path: status_path,
                detail: "missing Uid field".to_string(),
            });
        };

        let stat_path = base.join("stat");
        let stat = read_proc_string(&stat_path, pid)?;
        let Some(state_char) = parse_stat_state_char(&stat) else {
            return Err(ProcessError::Io {
                pid: Some(pid),
                path: stat_path,
                detail: "missing process state".to_string(),
            });
        };

        let cmdline_path = base.join("cmdline");
        let cmdline = match fs::read(&cmdline_path) {
            Ok(bytes) => bytes,
            Err(error) => return Err(map_proc_error(pid, &cmdline_path, &error)),
        };

        Ok(ProcessInfo {
            pid,
            name: comm.trim().to_string(),
            uid,
            state: ProcessState::from_stat_char(state_char),
            argv: parse_cmdline(&cmdline),
        })
    }
}

impl Default for LinuxProcessInspector {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessInspector for LinuxProcessInspector {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        self.inspect_at(pid)
    }

    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
        let entries = self.read_proc_dir()?;

        let mut matches = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(pid) = file_name.parse::<u32>() else {
                continue;
            };
            match self.inspect_at(pid) {
                Ok(info) if info.name == name => matches.push(info),
                // Processes can exit or be hidden (hidepid) while scanning;
                // skip unreadable entries rather than failing the scan.
                Ok(_)
                | Err(ProcessError::NotFound { .. })
                | Err(ProcessError::PermissionDenied { .. })
                | Err(ProcessError::Io { .. }) => {}
                Err(ProcessError::Unsupported { .. }) => {}
            }
        }
        matches.sort_by_key(|info| info.pid);
        Ok(matches)
    }

    fn current_uid(&self) -> u32 {
        // SAFETY: geteuid takes no arguments, cannot fail, and has no side
        // effects.
        unsafe { libc::geteuid() as u32 }
    }

    fn start_ticks(&self, pid: u32) -> Result<Option<u64>, ProcessError> {
        let path = self.proc_root.join(pid.to_string()).join("stat");
        match read_proc_string(&path, pid) {
            Ok(text) => Ok(parse_stat_start_ticks(&text)),
            Err(ProcessError::NotFound { pid }) => Err(ProcessError::NotFound { pid }),
            Err(error) => Err(error),
        }
    }

    fn lineage(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        self.lineage_at(pid)
    }

    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        let entries = self.read_proc_dir()?;
        let mut lineages: Vec<ProcessLineage> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
                // Processes exit or are hidden (hidepid) while scanning; skip
                // anything unreadable rather than failing the whole scan.
                self.lineage_at(pid).ok()
            })
            .collect();
        lineages.sort_by_key(|lineage| lineage.pid);
        Ok(lineages)
    }
}

fn read_proc_string(path: &Path, pid: u32) -> Result<String, ProcessError> {
    fs::read_to_string(path).map_err(|error| map_proc_error(pid, path, &error))
}

fn map_proc_error(pid: u32, path: &Path, error: &io::Error) -> ProcessError {
    match error.kind() {
        io::ErrorKind::NotFound => ProcessError::NotFound { pid },
        io::ErrorKind::PermissionDenied => ProcessError::PermissionDenied {
            pid: Some(pid),
            path: path.to_path_buf(),
            detail: error.to_string(),
        },
        _ => ProcessError::Io {
            pid: Some(pid),
            path: path.to_path_buf(),
            detail: error.to_string(),
        },
    }
}

/// Parse the real UID (first field of the `Uid:` line) from procfs `status`.
pub fn parse_status_uid(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("Uid:")?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

/// Return the single-character state following the last `)` in procfs `stat`.
pub fn parse_stat_state_char(text: &str) -> Option<char> {
    let (_, rest) = text.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

/// Parse procfs `stat` into a typed [`ProcessState`].
#[cfg(test)]
pub(crate) fn parse_process_state(text: &str) -> Option<ProcessState> {
    parse_stat_state_char(text).map(ProcessState::from_stat_char)
}

/// Parse the process start time (field 22) from procfs `stat`.
pub fn parse_stat_start_ticks(text: &str) -> Option<u64> {
    let (_, rest) = text.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    // State, ppid, pgrp, session; then skip tty_nr (7) through itrealvalue (21)
    // so the next field is starttime (22).
    let _state = fields.next()?;
    let _ppid = fields.next()?;
    let _pgrp = fields.next()?;
    let _session = fields.next()?;
    fields.nth(15)?.parse().ok()
}

/// Parse parent, process group, session and start time from procfs `stat`.
pub fn parse_stat_lineage(pid: u32, text: &str) -> Option<ProcessLineage> {
    let (_, rest) = text.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    // tty_nr (7) through itrealvalue (21) precede starttime (22).
    let start_ticks = fields.nth(15)?.parse().ok()?;
    Some(ProcessLineage {
        pid,
        ppid,
        pgrp,
        session,
        start_ticks,
    })
}

/// Parse `/proc/<pid>/cmdline` NUL-separated arguments (lossy UTF-8).
pub fn parse_cmdline(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let body = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if body.is_empty() {
        return Vec::new();
    }
    body.split(|&byte| byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

/// Native signal implementation using only `libc::kill`/`libc::killpg`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxProcessControl;

impl LinuxProcessControl {
    /// Create the native signal controller.
    pub fn new() -> Self {
        Self
    }
}

impl ProcessControl for LinuxProcessControl {
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
        raw_signal_pid(pid, signal)
    }

    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
        raw_signal_group(pgid, signal)
    }
}

fn guard_target(target: u32) -> Result<libc::pid_t, SignalError> {
    if target <= 1 || target > i32::MAX as u32 {
        return Err(SignalError::InvalidTarget { target });
    }
    Ok(target as libc::pid_t)
}

fn signal_number(signal: Signal) -> libc::c_int {
    match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    }
}

fn map_signal_result(
    target: u32,
    result: libc::c_int,
    error: Option<io::Error>,
) -> Result<(), SignalError> {
    if result == 0 {
        return Ok(());
    }
    let error = error.unwrap_or_else(io::Error::last_os_error);
    match error.raw_os_error() {
        // The process/group is already gone; signalling is idempotent.
        Some(libc::ESRCH) => Ok(()),
        Some(libc::EPERM) => Err(SignalError::PermissionDenied {
            target,
            detail: error.to_string(),
        }),
        Some(libc::EINVAL) => Err(SignalError::InvalidTarget { target }),
        raw_os_error => Err(SignalError::Io {
            target,
            raw_os_error,
            detail: error.to_string(),
        }),
    }
}

pub(crate) fn raw_signal_pid(pid: u32, signal: Signal) -> Result<(), SignalError> {
    let target = guard_target(pid)?;
    let raw = signal_number(signal);
    // SAFETY: kill(2) receives a validated positive pid and a signal constant.
    let result = unsafe { libc::kill(target, raw) };
    map_signal_result(pid, result, None)
}

pub(crate) fn raw_signal_group(pgid: u32, signal: Signal) -> Result<(), SignalError> {
    let target = guard_target(pgid)?;
    let raw = signal_number(signal);
    // SAFETY: killpg(2) receives a validated positive process group id and a
    // signal constant.
    let result = unsafe { libc::killpg(target, raw) };
    map_signal_result(pgid, result, None)
}

// Used to avoid reaping a group leader before signalling surviving group members.
pub(crate) fn proc_state_char(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_state_char(&stat)
}

#[cfg(test)]
mod tests;
