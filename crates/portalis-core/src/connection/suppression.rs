use super::child_guard::ProcessIdentity;
use crate::vpn_state::VpnState;
use std::time::{Duration, Instant};

pub(super) const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);
// Bound for backends that expose no tunnel process identity, such as the official CLI.
pub(super) const FALLBACK_STOP_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub(super) struct StopSuppression {
    pub(super) tunnels: Vec<ProcessIdentity>,
    pub(super) started: Instant,
    pub(super) escalated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Normal,
    Suppressed,
    PersistentStoppedTunnel(ProcessIdentity),
}

pub(super) fn reconcile_state(
    current: VpnState,
    snapshot: VpnState,
    gpclient_running: bool,
) -> VpnState {
    // A poll cannot complete an in-flight authentication or disconnect.
    let next = match (current, snapshot) {
        (VpnState::WaitingBrowser, _) => VpnState::WaitingBrowser,
        (VpnState::WaitingSudo, _) => VpnState::WaitingSudo,
        (VpnState::Disconnecting, _) => VpnState::Disconnecting,
        (VpnState::Error, VpnState::Disconnected) => VpnState::Error,
        (_, state) => state,
    };
    if gpclient_running && next == VpnState::Disconnected {
        VpnState::Connecting
    } else {
        next
    }
}
