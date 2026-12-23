use crate::failure::Failure;
use crate::platform::{Unavailable, UnavailableReason};
use std::fmt;

use super::{Backend, AUTH_CANCELLED};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Unsupported {
        message: String,
    },
    Unavailable {
        message: String,
        failure: Option<Failure>,
    },
    CredentialsRequired {
        message: String,
    },
    Timeout {
        message: String,
        failure: Option<Failure>,
    },
    Failed {
        message: String,
        failure: Option<Failure>,
    },
    Cancelled,
}

impl BackendError {
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported {
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable {
            message: message.into(),
            failure: None,
        }
    }

    pub fn no_backend(message: impl Into<String>) -> Self {
        let message = message.into();
        let failure = Failure::no_backend(&message);
        Self::Unavailable {
            message,
            failure: Some(failure),
        }
    }

    pub fn credentials_required(message: impl Into<String>) -> Self {
        Self::CredentialsRequired {
            message: message.into(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::Timeout {
            message: message.into(),
            failure: None,
        }
    }

    pub fn sign_in_timed_out(message: impl Into<String>) -> Self {
        let message = message.into();
        let failure = Failure::sign_in_timed_out(&message);
        Self::Timeout {
            message,
            failure: Some(failure),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
            failure: None,
        }
    }

    pub fn classified(failure: Failure) -> Self {
        let message = failure.technical_text().to_string();
        Self::Failed {
            message,
            failure: Some(failure),
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported { message }
            | Self::Unavailable { message, .. }
            | Self::CredentialsRequired { message }
            | Self::Timeout { message, .. }
            | Self::Failed { message, .. } => message,
            Self::Cancelled => AUTH_CANCELLED,
        }
    }

    pub fn failure(&self) -> Failure {
        match self {
            Self::Unavailable {
                failure: Some(failure),
                ..
            }
            | Self::Timeout {
                failure: Some(failure),
                ..
            }
            | Self::Failed {
                failure: Some(failure),
                ..
            } => failure.clone(),
            Self::Timeout { message, .. } => Failure::client_not_responding(message),
            Self::Failed { message, .. } => Failure::from_output(message),
            Self::Unsupported { message }
            | Self::Unavailable { message, .. }
            | Self::CredentialsRequired { message } => Failure::unknown(message),
            Self::Cancelled => Failure::unknown(AUTH_CANCELLED),
        }
    }
}

pub(crate) fn tool_unavailable_error(action: &str, error: Unavailable) -> BackendError {
    let message = format!("failed to run {action}: {error}");
    if matches!(error.reason, UnavailableReason::NotFound { .. }) {
        BackendError::no_backend(message)
    } else {
        BackendError::unavailable(message)
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for BackendError {}

pub(super) fn unsupported_operation(kind: Backend, operation: &str) -> BackendError {
    BackendError::unsupported(format!(
        "{} backend does not support {operation}",
        kind.label()
    ))
}
