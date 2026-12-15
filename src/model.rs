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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_label_and_activity_flags() {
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
            assert!(!state.label().is_empty());
        }
        assert!(VpnState::Connected.is_active());
        assert!(!VpnState::Connected.is_busy());
        assert!(VpnState::WaitingBrowser.is_active());
        assert!(VpnState::WaitingBrowser.is_busy());
        assert!(!VpnState::Disconnected.is_active());
        assert!(!VpnState::Disconnected.is_busy());
        assert_eq!(VpnState::from_snapshot("Connected"), VpnState::Connected);
        assert_eq!(
            VpnState::from_snapshot("Not installed"),
            VpnState::NoBackend
        );
        assert_eq!(VpnState::from_snapshot("something else"), VpnState::Unknown);
    }
}
