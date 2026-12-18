use super::*;

/// External programs the platform layer can resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolId {
    Gpclient,
    Gpauth,
    Globalprotect,
    Sudo,
    Doas,
    Systemctl,
    RcService,
    Sv,
    Ip,
    Pgrep,
    Pkexec,
}

impl ToolId {
    /// Every known tool, in stable order.
    pub const ALL: [ToolId; 11] = [
        ToolId::Gpclient,
        ToolId::Gpauth,
        ToolId::Globalprotect,
        ToolId::Sudo,
        ToolId::Doas,
        ToolId::Systemctl,
        ToolId::RcService,
        ToolId::Sv,
        ToolId::Ip,
        ToolId::Pgrep,
        ToolId::Pkexec,
    ];

    /// Executable file name searched in `PATH` and common directories.
    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Gpclient => "gpclient",
            Self::Gpauth => "gpauth",
            Self::Globalprotect => "globalprotect",
            Self::Sudo => "sudo",
            Self::Doas => "doas",
            Self::Systemctl => "systemctl",
            Self::RcService => "rc-service",
            Self::Sv => "sv",
            Self::Ip => "ip",
            Self::Pgrep => "pgrep",
            Self::Pkexec => "pkexec",
        }
    }

    /// Environment variable that overrides resolution for this tool.
    pub fn env_var(self) -> &'static str {
        match self {
            Self::Gpclient => "PORTALIS_TOOL_GPCLIENT",
            Self::Gpauth => "PORTALIS_TOOL_GPAUTH",
            Self::Globalprotect => "PORTALIS_TOOL_GLOBALPROTECT",
            Self::Sudo => "PORTALIS_TOOL_SUDO",
            Self::Doas => "PORTALIS_TOOL_DOAS",
            Self::Systemctl => "PORTALIS_TOOL_SYSTEMCTL",
            Self::RcService => "PORTALIS_TOOL_RC_SERVICE",
            Self::Sv => "PORTALIS_TOOL_SV",
            Self::Ip => "PORTALIS_TOOL_IP",
            Self::Pgrep => "PORTALIS_TOOL_PGREP",
            Self::Pkexec => "PORTALIS_TOOL_PKEXEC",
        }
    }

    /// Extra tool-specific directories searched after the common directories.
    pub fn extra_dirs(self) -> &'static [&'static str] {
        match self {
            Self::Globalprotect => &["/opt/paloaltonetworks/globalprotect"],
            _ => &[],
        }
    }
}

/// Where a resolved executable was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSource {
    Override,
    Path,
    CommonDir,
}

impl ToolSource {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Path => "path",
            Self::CommonDir => "common-dir",
        }
    }
}

impl fmt::Display for ToolSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An executable resolved to an absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTool {
    pub path: PathBuf,
    pub source: ToolSource,
}

/// Why a tool could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnavailableReason {
    NotFound { searched: Vec<PathBuf> },
    NotExecutable { path: PathBuf, detail: String },
    InvalidOverride { value: String, detail: String },
    Unsupported { detail: String },
    PermissionDenied { path: PathBuf, detail: String },
    Io { path: PathBuf, detail: String },
}

/// A typed tool lookup failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    pub tool: ToolId,
    pub reason: UnavailableReason,
}

impl Unavailable {
    /// Construct a typed unavailable error for `tool`.
    pub fn new(tool: ToolId, reason: UnavailableReason) -> Self {
        Self { tool, reason }
    }
}

impl fmt::Display for Unavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.tool.binary_name())?;
        match &self.reason {
            UnavailableReason::NotFound { searched } => {
                write!(formatter, " not found in ")?;
                let mut first = true;
                for dir in searched {
                    if !first {
                        write!(formatter, ", ")?;
                    }
                    first = false;
                    write!(formatter, "{}", dir.display())?;
                }
                if first {
                    write!(formatter, "any directory")?;
                }
            }
            UnavailableReason::NotExecutable { path, detail } => {
                write!(
                    formatter,
                    " at {} is not executable ({detail})",
                    path.display()
                )?;
            }
            UnavailableReason::InvalidOverride { value, detail } => {
                write!(
                    formatter,
                    " override {}={value:?} is invalid: {detail}",
                    self.tool.env_var()
                )?;
            }
            UnavailableReason::Unsupported { detail } => {
                write!(formatter, " is unsupported: {detail}")?;
            }
            UnavailableReason::PermissionDenied { path, detail } => {
                write!(
                    formatter,
                    " cannot be inspected at {}: permission denied: {detail}",
                    path.display()
                )?;
            }
            UnavailableReason::Io { path, detail } => {
                write!(
                    formatter,
                    " cannot be inspected at {}: {detail}",
                    path.display()
                )?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for Unavailable {}

// Overrides must be absolute executable files; PATH wins over fallback dirs, and the environment
// is treated as immutable after construction.
/// Locates external tools on the host.
pub trait ToolLocator: Send + Sync {
    fn resolve(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable>;

    fn locate(&self, tool: ToolId) -> Option<ResolvedTool> {
        self.resolve(tool).ok()
    }

    fn is_available(&self, tool: ToolId) -> bool {
        self.resolve(tool).is_ok()
    }
}
