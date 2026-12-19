use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SudoPurpose {
    Connect,
    Disconnect,
}

impl SudoPurpose {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Disconnect => "disconnect",
        }
    }
}

impl From<SudoAction> for SudoPurpose {
    fn from(action: SudoAction) -> Self {
        match action {
            SudoAction::Connect => Self::Connect,
            // No quit-time prompt exists, so a pending quit is handled as a disconnect.
            SudoAction::Disconnect | SudoAction::Quit => Self::Disconnect,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    AuthStarted,
    SudoRequired {
        purpose: SudoPurpose,
    },
    PasswordRequired,
    Connected,
    Disconnected,
    Error(String),
    // Belongs to the open sudo prompt, not a connection error.
    SudoAuthFailed(String),
    // Expected teardown requested by the user, not a tunnel loss.
    UserStop,
    Log(String),
    StateChanged(VpnState),
    SessionExpiring {
        warning: ExpiryWarning,
        expires_at: SystemTime,
    },
    ReconnectScheduled {
        reason: ReconnectReason,
        attempt: u32,
        delay: Duration,
    },
    Reconnecting {
        reason: ReconnectReason,
        attempt: u32,
    },
    ReconnectGaveUp {
        attempts: u32,
    },
    ReconnectCancelled,
    CredentialsCleared {
        removed: usize,
        failed: usize,
    },
}
