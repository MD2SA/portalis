use super::*;

/// Privilege broker implementation family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivilegeKind {
    Sudo,
    Doas,
    None,
}

impl PrivilegeKind {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sudo => "sudo",
            Self::Doas => "doas",
            Self::None => "none",
        }
    }
}

impl fmt::Display for PrivilegeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Typed failure from privilege elevation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivilegeError {
    CredentialsRequired {
        message: String,
    },
    Unsupported {
        message: String,
    },
    Timeout {
        message: String,
    },
    Failed {
        message: String,
        exit_code: Option<i32>,
    },
    Unavailable {
        message: String,
    },
    InvalidCommand {
        message: String,
    },
    Io {
        message: String,
    },
}

impl PrivilegeError {
    /// Human-readable error message without secrets.
    pub fn message(&self) -> &str {
        match self {
            Self::CredentialsRequired { message }
            | Self::Unsupported { message }
            | Self::Timeout { message }
            | Self::Failed { message, .. }
            | Self::Unavailable { message }
            | Self::InvalidCommand { message }
            | Self::Io { message } => message,
        }
    }

    /// True when the helper specifically requires credentials.
    pub fn requires_credentials(&self) -> bool {
        matches!(self, Self::CredentialsRequired { .. })
    }
}

impl fmt::Display for PrivilegeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for PrivilegeError {}

// Programs must be resolved absolute paths so narrow sudoers rules match; only `authenticate`
// sends a password (on stdin, never logged).
/// Elevation adapter used by the free backend.
pub trait PrivilegeBroker: Send + Sync {
    fn kind(&self) -> PrivilegeKind;

    fn executable(&self) -> Option<&Path>;

    fn supports_password_auth(&self) -> bool;

    // Callers zero the slice afterwards; implementations must not log it or put it in errors.
    fn authenticate(&self, password: &[u8]) -> Result<(), PrivilegeError>;

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError>;

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError>;

    fn prepare_command(
        &self,
        program: &Path,
        args: &[String],
    ) -> Result<CommandSpec, PrivilegeError>;

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError;

    fn describe(&self, program: &Path, args: &[String]) -> String;

    fn probe_ready(&self, program: &Path, args: &[String]) -> bool {
        self.run_privileged(Duration::from_secs(10), program, args)
            .is_ok()
    }
}
