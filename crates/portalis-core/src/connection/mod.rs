mod auth;
mod child_guard;
mod suppression;
#[cfg(test)]
mod tests;

pub use auth::{AuthCancelReason, AuthControl};
#[cfg(test)]
pub(crate) use child_guard::managed_std_child;
pub(crate) use child_guard::process_identity;
pub use child_guard::{ChildGuard, ProcessIdentity};
pub use suppression::ReconcileOutcome;

use crate::failure::Failure;
use crate::platform::{ProcessControl, ProcessInspector};
use crate::vpn_state::VpnState;
use child_guard::{linux_platform, merge_identities};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};
use suppression::{reconcile_state, StopSuppression, FALLBACK_STOP_GRACE, STOP_CONFIRM_TIMEOUT};
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SudoAction {
    Connect,
    Disconnect,
    Quit,
}

pub struct SudoRequest {
    pub action: SudoAction,
    pub cookie: Option<String>,
}

fn zero_cookie(cookie: &mut Option<String>) {
    if let Some(secret) = cookie.as_mut() {
        secret.zeroize();
    }
    *cookie = None;
}

impl Drop for SudoRequest {
    fn drop(&mut self) {
        zero_cookie(&mut self.cookie);
    }
}

#[derive(Debug, Clone, Default)]
pub struct CancelReport {
    pub survivors: Vec<ProcessIdentity>,
}

enum Phase {
    NoBackend,
    Unknown,
    Disconnected,
    OfficialConnecting {
        control: Arc<AuthControl>,
        started: Instant,
    },
    Authenticating {
        control: Arc<AuthControl>,
        started: Instant,
    },
    WaitingSudo {
        action: SudoAction,
        cookie: Option<String>,
    },
    Connecting,
    Connected,
    Disconnecting,
    Failed,
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Phase::WaitingSudo { cookie, .. } = self {
            zero_cookie(cookie);
        }
    }
}

pub struct Connection {
    phase: Phase,
    child: Option<ChildGuard>,
    // Replies from a superseded operation are ignored.
    operation_epoch: u64,
    // Advances on local completions too, so earlier snapshots cannot regress them.
    epoch: u64,
    // A good poll clears only its own error, never a local one.
    poll_error: Option<Failure>,
    sudo_epoch: u64,
    auth_cancel: Option<AuthCancelReason>,
    auth_cancel_started: Option<Instant>,
    last_tunnel: Option<ProcessIdentity>,
    stop_suppression: Option<StopSuppression>,
    disconnect_started: Option<Instant>,
    process_control: Arc<dyn ProcessControl>,
    process_inspector: Arc<dyn ProcessInspector>,
}

impl Connection {
    pub(crate) fn new(initial: VpnState) -> Self {
        let (control, inspector) = linux_platform();
        Self::with_process_platform(initial, control, inspector)
    }

    pub(crate) fn with_process_platform(
        initial: VpnState,
        process_control: Arc<dyn ProcessControl>,
        process_inspector: Arc<dyn ProcessInspector>,
    ) -> Self {
        Self {
            phase: phase_for(initial),
            child: None,
            operation_epoch: 0,
            epoch: 0,
            poll_error: None,
            sudo_epoch: 0,
            auth_cancel: None,
            auth_cancel_started: None,
            last_tunnel: None,
            stop_suppression: None,
            disconnect_started: None,
            process_control,
            process_inspector,
        }
    }

    pub(crate) fn reset(&mut self, initial: VpnState) {
        self.next_epoch();
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.poll_error = None;
        self.disconnect_started = None;
        self.terminate_child();
        self.phase = phase_for(initial);
    }

    // Suppress polls for these processes and `last_tunnel`; a different process is a new tunnel.
    pub(crate) fn suppress_tunnels(
        &mut self,
        identities: impl IntoIterator<Item = ProcessIdentity>,
    ) {
        let mut tunnels = self
            .stop_suppression
            .take()
            .map(|suppression| suppression.tunnels)
            .unwrap_or_default();
        merge_identities(&mut tunnels, identities.into_iter().chain(self.last_tunnel));
        self.stop_suppression = Some(StopSuppression {
            tunnels,
            started: Instant::now(),
            escalated: false,
        });
    }

    pub(crate) fn suppress_stale_polls(&mut self) {
        self.suppress_tunnels([]);
    }

    #[cfg(test)]
    pub(crate) fn backdate_stop_suppression(&mut self, by: Duration) {
        if let Some(suppression) = self.stop_suppression.as_mut() {
            suppression.started = suppression
                .started
                .checked_sub(by)
                .unwrap_or(suppression.started);
        }
    }

    pub(crate) fn state(&self) -> VpnState {
        match self.phase {
            Phase::NoBackend => VpnState::NoBackend,
            Phase::Unknown => VpnState::Unknown,
            Phase::Disconnected => VpnState::Disconnected,
            Phase::OfficialConnecting { .. } => VpnState::WaitingBrowser,
            Phase::Authenticating { .. } => VpnState::WaitingBrowser,
            Phase::WaitingSudo { .. } => VpnState::WaitingSudo,
            Phase::Connecting => VpnState::Connecting,
            Phase::Connected => VpnState::Connected,
            Phase::Disconnecting => VpnState::Disconnecting,
            Phase::Failed => VpnState::Error,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.state().is_active()
    }

    pub(crate) fn has_child(&self) -> bool {
        self.child.is_some()
    }

    pub(crate) fn stop_control(&self) -> Option<Arc<dyn crate::platform::ChildStopper>> {
        self.child.as_ref()?.stop_control()
    }

    pub(crate) fn auth_started(&self) -> Option<Instant> {
        match self.phase {
            Phase::OfficialConnecting { started, .. } | Phase::Authenticating { started, .. } => {
                Some(started)
            }
            _ => None,
        }
    }

    pub(crate) fn auth_control(&self) -> Option<Arc<AuthControl>> {
        match &self.phase {
            Phase::OfficialConnecting { control, .. } | Phase::Authenticating { control, .. } => {
                Some(Arc::clone(control))
            }
            _ => None,
        }
    }

    pub(crate) fn is_authenticating(&self, epoch: u64) -> bool {
        self.operation_epoch == epoch
            && matches!(
                self.phase,
                Phase::OfficialConnecting { .. } | Phase::Authenticating { .. }
            )
    }

    pub(crate) fn begin_auth(&mut self) -> (u64, Arc<AuthControl>) {
        self.next_epoch();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.disconnect_started = None;
        let control = Arc::new(AuthControl::with_process_control(Arc::clone(
            &self.process_control,
        )));
        control.mark_worker();
        self.phase = Phase::Authenticating {
            control: Arc::clone(&control),
            started: Instant::now(),
        };
        (self.operation_epoch, control)
    }

    pub(crate) fn cancel_auth(&mut self) -> Option<u32> {
        self.request_auth_cancel(false)
    }

    // Keep the phase until the worker confirms exit, so the UI never reports
    // cancellation while the process still runs.
    pub(crate) fn request_auth_cancel(&mut self, timeout: bool) -> Option<u32> {
        let control = match &self.phase {
            Phase::OfficialConnecting { control, .. } | Phase::Authenticating { control, .. } => {
                Arc::clone(control)
            }
            _ => return None,
        };
        if !control.has_worker() {
            // A snapshot-derived phase has no process to cancel.
            self.next_epoch();
            self.phase = Phase::Disconnected;
            self.suppress_stale_polls();
            return None;
        }
        if control.is_cancelled() {
            return None;
        }
        self.auth_cancel = Some(if timeout {
            AuthCancelReason::Timeout
        } else {
            AuthCancelReason::User
        });
        self.auth_cancel_started = Some(Instant::now());
        control.cancel()
    }

    pub(crate) fn auth_cancel_reason(&self) -> Option<AuthCancelReason> {
        self.auth_cancel
    }

    pub(crate) fn is_auth_cancelling(&self) -> bool {
        self.auth_cancel.is_some()
            && matches!(
                self.phase,
                Phase::OfficialConnecting { .. } | Phase::Authenticating { .. }
            )
    }

    pub(crate) fn auth_cancel_elapsed(&self) -> Option<Duration> {
        self.auth_cancel?;
        self.auth_cancel_started.map(|started| started.elapsed())
    }

    #[cfg(test)]
    pub(crate) fn backdate_auth_cancel(&mut self, by: Duration) {
        if let Some(started) = self.auth_cancel_started {
            self.auth_cancel_started = Some(started.checked_sub(by).unwrap_or(started));
        }
    }

    pub(crate) fn auth_cancelled(&mut self) -> Option<AuthCancelReason> {
        let reason = self.auth_cancel.take()?;
        self.auth_cancel_started = None;
        self.next_epoch();
        self.phase = Phase::Disconnected;
        self.suppress_stale_polls();
        Some(reason)
    }

    pub(crate) fn begin_official_connect(&mut self) -> u64 {
        self.next_epoch();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.disconnect_started = None;
        let control = Arc::new(AuthControl::with_process_control(Arc::clone(
            &self.process_control,
        )));
        control.mark_worker();
        self.phase = Phase::OfficialConnecting {
            control,
            started: Instant::now(),
        };
        self.operation_epoch
    }

    pub(crate) fn begin_disconnect(&mut self) -> u64 {
        self.next_epoch();
        self.phase = Phase::Disconnecting;
        self.disconnect_started = Some(Instant::now());
        self.operation_epoch
    }

    pub(crate) fn disconnect_elapsed(&self) -> Option<Duration> {
        if !matches!(self.phase, Phase::Disconnecting) {
            return None;
        }
        self.disconnect_started.map(|started| started.elapsed())
    }

    #[cfg(test)]
    pub(crate) fn backdate_disconnect(&mut self, by: Duration) {
        if let Some(started) = self.disconnect_started {
            self.disconnect_started = Some(started.checked_sub(by).unwrap_or(started));
        }
    }

    pub(crate) fn begin_waiting_sudo(&mut self, action: SudoAction, cookie: Option<String>) {
        self.next_epoch();
        self.disconnect_started = None;
        self.phase = Phase::WaitingSudo { action, cookie };
    }

    pub(crate) fn begin_sudo_auth(&mut self) -> u64 {
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.sudo_epoch
    }

    pub(crate) fn is_current_sudo_auth(&self, epoch: u64) -> bool {
        self.sudo_epoch == epoch && matches!(self.phase, Phase::WaitingSudo { .. })
    }

    pub(crate) fn sudo_action(&self) -> Option<SudoAction> {
        match self.phase {
            Phase::WaitingSudo { action, .. } => Some(action),
            _ => None,
        }
    }

    pub(crate) fn cancel_sudo(&mut self) -> Option<SudoAction> {
        let mut request = self.take_sudo_request()?;
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        let action = request.action;
        zero_cookie(&mut request.cookie);
        Some(action)
    }

    pub(crate) fn take_sudo_request(&mut self) -> Option<SudoRequest> {
        let Phase::WaitingSudo { action, cookie } = &mut self.phase else {
            return None;
        };
        let action = *action;
        let cookie = cookie.take();
        self.next_epoch();
        self.phase = match action {
            SudoAction::Connect => {
                self.suppress_stale_polls();
                Phase::Disconnected
            }
            SudoAction::Disconnect | SudoAction::Quit => {
                // The tunnel is live again, so stop suppressing its polls.
                self.stop_suppression = None;
                Phase::Connected
            }
        };
        Some(SudoRequest { action, cookie })
    }

    pub(crate) fn start_gpclient(&mut self, child: ChildGuard) {
        self.terminate_child();
        let child = child.with_platform_from(
            Arc::clone(&self.process_control),
            Arc::clone(&self.process_inspector),
        );
        self.child = Some(child);
        self.phase = Phase::Connecting;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.disconnect_started = None;
        self.next_generation();
    }

    pub(crate) fn cancel_connecting(&mut self) -> Option<CancelReport> {
        if !matches!(self.phase, Phase::Connecting) || self.child.is_none() {
            return None;
        }
        let report = self.child.take().and_then(|mut child| child.terminate());
        let tracked = report
            .as_ref()
            .map(|report| report.tracked.clone())
            .unwrap_or_default();
        let survivors = report.map(|report| report.survivors).unwrap_or_default();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.suppress_tunnels(tracked);
        self.phase = if survivors.is_empty() {
            Phase::Disconnected
        } else {
            Phase::Failed
        };
        self.disconnect_started = None;
        self.next_epoch();
        Some(CancelReport { survivors })
    }

    pub(crate) fn connected(&mut self) {
        self.phase = Phase::Connected;
        self.disconnect_started = None;
        self.next_generation();
    }

    pub(crate) fn disconnected(&mut self) {
        let report = self.child.take().and_then(|mut child| child.terminate());
        let tracked = report.map(|report| report.tracked).unwrap_or_default();
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.disconnect_started = None;
        self.suppress_tunnels(tracked);
        self.next_generation();
    }

    pub(crate) fn force_disconnected(&mut self) {
        let mut tracked = Vec::new();
        if let Some(child) = self.child.as_mut() {
            child.refresh_tracked();
            tracked.extend(child.tracked.iter().copied());
        }
        if let Some(child) = self.child.take() {
            child.force_stop();
        }
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.disconnect_started = None;
        self.suppress_tunnels(tracked);
        self.next_epoch();
    }

    pub(crate) fn failed(&mut self) {
        // Keep the child tracked: the tunnel may still be alive after a failed disconnect.
        self.phase = Phase::Failed;
        self.disconnect_started = None;
        self.next_generation();
    }

    pub(crate) fn set_poll_error(&mut self, error: Option<Failure>) {
        self.poll_error = error;
    }

    pub(crate) fn poll_error(&self) -> Option<&Failure> {
        self.poll_error.as_ref()
    }

    pub(crate) fn terminate_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.terminate();
        }
    }

    #[cfg(test)]
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    #[cfg(test)]
    pub(crate) fn operation_epoch(&self) -> u64 {
        self.operation_epoch
    }

    pub(crate) fn is_current_operation(&self, epoch: u64) -> bool {
        self.operation_epoch == epoch
    }

    #[cfg(test)]
    pub(crate) fn reconcile(&mut self, snapshot: VpnState, gpclient_running: bool) {
        let _ = self.reconcile_snapshot(snapshot, gpclient_running, None);
    }

    // `tunnel` is the verified tunnel process identity. Remembering it lets a local
    // stop suppress only that process while adopting a genuinely new tunnel.
    pub(crate) fn reconcile_snapshot(
        &mut self,
        snapshot: VpnState,
        gpclient_running: bool,
        tunnel: Option<ProcessIdentity>,
    ) -> ReconcileOutcome {
        let next = reconcile_state(self.state(), snapshot, gpclient_running);
        if snapshot == VpnState::Disconnected && tunnel.is_none() {
            self.stop_suppression = None;
        } else if self.stop_suppression.is_some() {
            let matches_stopped = match tunnel {
                Some(identity) => self
                    .stop_suppression
                    .as_ref()
                    .is_some_and(|suppression| suppression.tunnels.contains(&identity)),
                // Without an identity, treat Connecting/Connected as stale after a local stop.
                None => true,
            };
            if !matches_stopped {
                self.stop_suppression = None;
            } else if tunnel.is_none()
                && self
                    .stop_suppression
                    .as_ref()
                    .is_some_and(|suppression| suppression.started.elapsed() >= FALLBACK_STOP_GRACE)
            {
                // Do not ignore an external tunnel forever when the backend exposes no identity.
                self.stop_suppression = None;
            } else if matches!(self.state(), VpnState::Disconnected | VpnState::Error)
                && matches!(next, VpnState::Connecting | VpnState::Connected)
            {
                if let Some(identity) = tunnel {
                    let should_escalate = self.state() == VpnState::Disconnected
                        && self.stop_suppression.as_ref().is_some_and(|suppression| {
                            !suppression.escalated
                                && suppression.started.elapsed() >= STOP_CONFIRM_TIMEOUT
                        });
                    if should_escalate {
                        if let Some(suppression) = self.stop_suppression.as_mut() {
                            suppression.escalated = true;
                        }
                        self.last_tunnel = Some(identity);
                        self.phase = Phase::Failed;
                        self.next_generation();
                        return ReconcileOutcome::PersistentStoppedTunnel(identity);
                    }
                }
                if tunnel.is_some() {
                    self.last_tunnel = tunnel;
                }
                return ReconcileOutcome::Suppressed;
            }
        }

        if snapshot == VpnState::Disconnected {
            self.last_tunnel = None;
        } else if tunnel.is_some() {
            self.last_tunnel = tunnel;
        }
        if next == self.state() {
            return ReconcileOutcome::Normal;
        }
        self.phase = match next {
            VpnState::NoBackend => {
                self.terminate_child();
                Phase::NoBackend
            }
            VpnState::Unknown => Phase::Unknown,
            VpnState::Disconnected => {
                self.terminate_child();
                Phase::Disconnected
            }
            VpnState::WaitingBrowser => Phase::OfficialConnecting {
                control: Arc::new(AuthControl::new()),
                started: Instant::now(),
            },
            VpnState::WaitingSudo => Phase::WaitingSudo {
                action: SudoAction::Connect,
                cookie: None,
            },
            VpnState::Connecting => Phase::Connecting,
            VpnState::Connected => Phase::Connected,
            VpnState::Disconnecting => Phase::Disconnecting,
            VpnState::Error => Phase::Failed,
        };
        ReconcileOutcome::Normal
    }

    pub(crate) fn reap_child(&mut self) -> Option<ExitStatus> {
        let status = self.child.as_mut()?.try_wait().ok().flatten()?;
        self.child = None;
        if !status.success() {
            self.phase = Phase::Failed;
        } else if matches!(self.phase, Phase::Connecting) {
            self.phase = Phase::Disconnected;
        }
        // The process is gone. Snapshots from while it was alive must not restore it.
        self.next_generation();
        Some(status)
    }

    fn next_epoch(&mut self) {
        self.operation_epoch = self.operation_epoch.wrapping_add(1);
        self.next_generation();
    }

    fn next_generation(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }
}

fn phase_for(state: VpnState) -> Phase {
    match state {
        VpnState::NoBackend => Phase::NoBackend,
        VpnState::Unknown => Phase::Unknown,
        VpnState::Disconnected => Phase::Disconnected,
        VpnState::WaitingBrowser => Phase::OfficialConnecting {
            control: Arc::new(AuthControl::new()),
            started: Instant::now(),
        },
        VpnState::Connecting => Phase::Connecting,
        VpnState::Connected => Phase::Connected,
        VpnState::Disconnecting => Phase::Disconnecting,
        VpnState::WaitingSudo => Phase::WaitingSudo {
            action: SudoAction::Connect,
            cookie: None,
        },
        VpnState::Error => Phase::Failed,
    }
}
