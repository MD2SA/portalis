use super::*;

/// Parsed state from `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Sleeping,
    Zombie,
    Dead,
    Stopped,
    Other(char),
}

impl ProcessState {
    /// Map a procfs `stat` state character to [`ProcessState`].
    pub fn from_stat_char(value: char) -> Self {
        match value {
            'R' => Self::Running,
            'S' | 'D' | 'I' => Self::Sleeping,
            'Z' => Self::Zombie,
            'X' | 'x' => Self::Dead,
            'T' | 't' => Self::Stopped,
            other => Self::Other(other),
        }
    }

    /// False for zombie/dead processes; those no longer run user code.
    pub fn is_alive(self) -> bool {
        !matches!(self, Self::Zombie | Self::Dead)
    }
}

/// Snapshot of one process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub uid: u32,
    pub state: ProcessState,
    pub argv: Vec<String>,
}

// `start_ticks` with `pid` identifies one instance, so a recycled PID never matches an older
// process.
/// Process-tree relationships plus a stable start-time identity for one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessLineage {
    pub pid: u32,
    pub ppid: u32,
    pub pgrp: u32,
    pub session: u32,
    pub start_ticks: u64,
}

/// Typed failure from process inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessError {
    NotFound {
        pid: u32,
    },
    PermissionDenied {
        pid: Option<u32>,
        path: PathBuf,
        detail: String,
    },
    Io {
        pid: Option<u32>,
        path: PathBuf,
        detail: String,
    },
    Unsupported {
        detail: String,
    },
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { pid } => write!(formatter, "process {pid} not found"),
            Self::PermissionDenied { pid, path, detail } => {
                if let Some(pid) = pid {
                    write!(formatter, "process {pid}: ")?;
                }
                write!(
                    formatter,
                    "permission denied reading {}: {detail}",
                    path.display()
                )
            }
            Self::Io { pid, path, detail } => {
                if let Some(pid) = pid {
                    write!(formatter, "process {pid}: ")?;
                }
                write!(formatter, "reading {}: {detail}", path.display())
            }
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
        }
    }
}

impl std::error::Error for ProcessError {}

/// Platform process inspection (Linux: procfs).
pub trait ProcessInspector: Send + Sync {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError>;

    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError>;

    fn current_uid(&self) -> u32;

    fn start_ticks(&self, _pid: u32) -> Result<Option<u64>, ProcessError> {
        Ok(None)
    }

    fn lineage(&self, _pid: u32) -> Result<ProcessLineage, ProcessError> {
        Err(ProcessError::Unsupported {
            detail: "process lineage is not exposed by this inspector".to_string(),
        })
    }

    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        Err(ProcessError::Unsupported {
            detail: "process table enumeration is not exposed by this inspector".to_string(),
        })
    }
}

/// Portable signal set used by process control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Signal {
    Term,
    Kill,
}

/// Typed failure from sending a signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalError {
    InvalidTarget {
        target: u32,
    },
    PermissionDenied {
        target: u32,
        detail: String,
    },
    Io {
        target: u32,
        raw_os_error: Option<i32>,
        detail: String,
    },
    Unsupported {
        detail: String,
    },
}

impl fmt::Display for SignalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget { target } => {
                write!(formatter, "refusing to signal pid/pgid {target}")
            }
            Self::PermissionDenied { target, detail } => {
                write!(formatter, "permission denied signalling {target}: {detail}")
            }
            Self::Io {
                target,
                detail,
                raw_os_error,
            } => {
                write!(formatter, "failed to signal {target}: {detail}")?;
                if let Some(code) = raw_os_error {
                    write!(formatter, " (errno {code})")?;
                }
                Ok(())
            }
            Self::Unsupported { detail } => write!(formatter, "unsupported: {detail}"),
        }
    }
}

impl std::error::Error for SignalError {}

/// Native process signalling (no external `kill` command).
pub trait ProcessControl: Send + Sync {
    // `pid <= 1` is refused; ESRCH is benign.
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError>;

    // `pgid <= 1` is refused; ESRCH is benign.
    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError>;
}
