use super::*;

/// Service managed by a platform service manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    Gpa,
    Gpd,
}

impl Service {
    /// systemd unit name (`gpa.service` or `gpd.service`).
    pub fn unit(self) -> &'static str {
        match self {
            Self::Gpa => "gpa.service",
            Self::Gpd => "gpd.service",
        }
    }

    /// Service name used by OpenRC and runit.
    pub fn base_name(self) -> &'static str {
        match self {
            Self::Gpa => "gpa",
            Self::Gpd => "gpd",
        }
    }

    /// Gpa is a user systemd service; Gpd is a system service.
    pub fn is_user(self) -> bool {
        matches!(self, Self::Gpa)
    }
}

/// Observed service state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Active,
    Inactive,
    Unknown,
    Unavailable,
}

/// Service manager implementation family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceBackendKind {
    Systemd,
    OpenRc,
    Runit,
    None,
}

impl ServiceBackendKind {
    /// Stable lowercase name for diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::OpenRc => "openrc",
            Self::Runit => "runit",
            Self::None => "none",
        }
    }
}

impl fmt::Display for ServiceBackendKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Typed failure from a service manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    Unsupported {
        service: Option<Service>,
        backend: ServiceBackendKind,
        message: String,
    },
    Unavailable {
        message: String,
    },
    Timeout {
        message: String,
    },
    Failed {
        message: String,
        exit_code: Option<i32>,
    },
    Io {
        message: String,
    },
}

impl ServiceError {
    /// Human-readable error message.
    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { message, .. }
            | Self::Unavailable { message }
            | Self::Timeout { message }
            | Self::Failed { message, .. }
            | Self::Io { message } => message,
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for ServiceError {}

/// Platform service manager adapter.
pub trait ServiceManager: Send + Sync {
    fn backend(&self) -> ServiceBackendKind;

    fn supports(&self, service: Service) -> bool;

    fn is_usable(&self) -> bool;

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError>;

    fn start(&self, service: Service) -> Result<(), ServiceError>;

    fn stop(&self, service: Service) -> Result<(), ServiceError>;
}
