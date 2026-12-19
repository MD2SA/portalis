use super::child_guard::ProcessIdentity;
use crate::vpn_state::VpnState;
use std::time::{Duration, Instant};

/// How long a local stop waits for a poll to confirm that a remembered
/// tunnel process has exited before surfacing an explicit Error.
pub(super) const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);
/// Bounded suppression for backends that do not expose a tunnel process
/// identity (for example the official CLI). Verified gpclient identities use
/// the longer identity-based suppression below instead.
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
    /// Same stopped tunnel still reported after the confirmation timeout; state became Error.
    PersistentStoppedTunnel(ProcessIdentity),
}

pub(super) fn reconcile_state(
    current: VpnState,
    snapshot: VpnState,
    gpclient_running: bool,
) -> VpnState {
    // A poll cannot complete an in-flight authentication or disconnect action.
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
