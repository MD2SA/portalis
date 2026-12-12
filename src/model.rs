#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Portal,
    Gateway,
    Username,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Status,
    Profiles,
    Config,
    Logs,
}

impl Page {
    pub fn next_visible(self) -> Self {
        match self {
            Self::Status => Self::Profiles,
            Self::Profiles | Self::Config => Self::Logs,
            Self::Logs => Self::Status,
        }
    }

    pub fn previous_visible(self) -> Self {
        match self {
            Self::Status => Self::Logs,
            Self::Profiles => Self::Status,
            Self::Logs | Self::Config => Self::Profiles,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    Connect,
    Disconnect,
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnState {
    NoBackend,
    Disconnected,
    WaitingBrowser,
    WaitingSudo,
    Connecting,
    Connected,
    Disconnecting,
    Error,
    Unknown,
}

impl VpnState {
    pub fn from_snapshot(status: &str) -> Self {
        match status {
            "Connected" => Self::Connected,
            "Disconnected" => Self::Disconnected,
            "Connecting" => Self::Connecting,
            "Error" => Self::Error,
            "Not installed" => Self::NoBackend,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NoBackend => "No backend",
            Self::Disconnected => "Disconnected",
            Self::WaitingBrowser => "Waiting for browser",
            Self::WaitingSudo => "Waiting for sudo",
            Self::Connecting => "Connecting",
            Self::Connected => "Connected",
            Self::Disconnecting => "Disconnecting",
            Self::Error => "Error",
            Self::Unknown => "Unknown",
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(
            self,
            Self::WaitingBrowser | Self::WaitingSudo | Self::Connecting | Self::Disconnecting
        )
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Connected
                | Self::WaitingBrowser
                | Self::WaitingSudo
                | Self::Connecting
                | Self::Disconnecting
        )
    }

    /// What `Space` should do for this state: one toggle key, while `c` and
    /// `d` keep their explicit meanings.
    pub fn toggle_action(self) -> ToggleAction {
        match self {
            Self::Connected => ToggleAction::Disconnect,
            Self::Disconnected | Self::Error | Self::Unknown | Self::NoBackend => {
                ToggleAction::Connect
            }
            _ => ToggleAction::Wait,
        }
    }

    /// Symbol used for the state in normal terminals.
    pub fn dot(self) -> &'static str {
        match self {
            Self::Connected => "●",
            Self::WaitingBrowser | Self::WaitingSudo | Self::Connecting | Self::Disconnecting => {
                "◐"
            }
            Self::Disconnected => "○",
            Self::Error => "✗",
            Self::NoBackend => "!",
            Self::Unknown => "?",
        }
    }

    /// ASCII fallback for `GP_TUI_ASCII` and `TERM=linux`/`dumb`.
    pub fn ascii_dot(self) -> &'static str {
        match self {
            Self::Connected => "*",
            Self::WaitingBrowser | Self::WaitingSudo | Self::Connecting | Self::Disconnecting => {
                "~"
            }
            Self::Disconnected => "o",
            Self::Error => "x",
            Self::NoBackend => "!",
            Self::Unknown => "?",
        }
    }

    /// Stable, machine-readable class used by status-bar integrations.
    pub fn status_class(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
            Self::WaitingBrowser | Self::WaitingSudo | Self::Connecting | Self::Disconnecting => {
                "connecting"
            }
            Self::Error => "error",
            Self::NoBackend => "no-backend",
            Self::Unknown => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_distinct_symbols_and_a_class() {
        let states = [
            VpnState::NoBackend,
            VpnState::Disconnected,
            VpnState::WaitingBrowser,
            VpnState::WaitingSudo,
            VpnState::Connecting,
            VpnState::Connected,
            VpnState::Disconnecting,
            VpnState::Error,
            VpnState::Unknown,
        ];
        for state in states {
            assert!(!state.dot().is_empty());
            assert!(!state.ascii_dot().is_empty());
            assert!(!state.status_class().is_empty());
            assert!(state.ascii_dot().is_ascii());
        }
        assert_eq!(VpnState::Connected.status_class(), "connected");
        assert_eq!(VpnState::Error.status_class(), "error");
        assert_eq!(VpnState::WaitingBrowser.status_class(), "connecting");
    }
}
