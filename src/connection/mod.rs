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

use crate::model::VpnState;
use crate::platform::{ProcessControl, ProcessInspector};
use child_guard::{default_process_control, default_process_inspector};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};
use suppression::{reconcile_state, StopSuppression, FALLBACK_STOP_GRACE, STOP_CONFIRM_TIMEOUT};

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

#[allow(dead_code)]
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

pub struct Connection {
    phase: Phase,
    child: Option<ChildGuard>,
    /// Generation of the current deliberate operation. Completion messages are
    /// matched against this value, so a late reply from a superseded operation
    /// is ignored.
    operation_epoch: u64,
    /// Generation used to tag snapshots and request results. It advances for
    /// every operation transition *and* every local completion, so a snapshot
    /// captured before a completion can never regress that completion.
    epoch: u64,
    /// Last error adopted from a poll snapshot, if it is the one currently
    /// shown. This lets a successful poll clear its own transient error without
    /// discarding an error produced by a local connect/disconnect action.
    poll_error: Option<String>,
    sudo_epoch: u64,
    auth_cancel: Option<AuthCancelReason>,
    /// When auth cancellation was requested, for the engine watchdog.
    auth_cancel_started: Option<Instant>,
    /// Last tunnel process identity verified by a poll snapshot.
    last_tunnel: Option<ProcessIdentity>,
    /// Local stop suppression tied to verified process identities rather than
    /// only a fixed time window.
    stop_suppression: Option<StopSuppression>,
    /// Platform signal adapters used by the owned child process trees.
    process_control: Arc<dyn ProcessControl>,
    /// Platform process inspection adapter used by the owned child trees.
    process_inspector: Arc<dyn ProcessInspector>,
}

impl Connection {
    pub fn new(initial: VpnState) -> Self {
        Self::with_process_platform(
            initial,
            default_process_control(),
            default_process_inspector(),
        )
    }

    /// Constructs a connection with explicit platform process adapters.
    #[allow(dead_code)]
    pub fn with_process_platform(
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
            process_control,
            process_inspector,
        }
    }

    pub fn reset(&mut self, initial: VpnState) {
        self.next_epoch();
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.poll_error = None;
        self.terminate_child();
        self.phase = phase_for(initial);
    }

    fn add_identity(tunnels: &mut Vec<ProcessIdentity>, identity: ProcessIdentity) {
        if !tunnels.contains(&identity) {
            tunnels.push(identity);
        }
    }

    fn install_stop_suppression(&mut self, mut tunnels: Vec<ProcessIdentity>) {
        if let Some(last) = self.last_tunnel {
            Self::add_identity(&mut tunnels, last);
        }
        self.stop_suppression = Some(StopSuppression {
            tunnels,
            started: Instant::now(),
            escalated: false,
        });
    }

    /// Records a local stop and suppresses stale Connecting/Connected polls.
    /// `last_tunnel` (if known) is included automatically so the real tunnel
    /// process can be verified rather than relying on a short time window.
    pub fn suppress_stale_polls(&mut self) {
        let tunnels = self
            .stop_suppression
            .take()
            .map(|suppression| suppression.tunnels)
            .unwrap_or_default();
        self.install_stop_suppression(tunnels);
    }

    /// Adds explicit owned-tree process identities to the local stop
    /// suppression. A poll reporting a different tunnel process is still
    /// adopted as a real external tunnel.
    pub fn suppress_tunnels(&mut self, identities: impl IntoIterator<Item = ProcessIdentity>) {
        let mut tunnels = self
            .stop_suppression
            .take()
            .map(|suppression| suppression.tunnels)
            .unwrap_or_default();
        for identity in identities {
            Self::add_identity(&mut tunnels, identity);
        }
        self.install_stop_suppression(tunnels);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn backdate_stop_suppression(&mut self, by: Duration) {
        if let Some(suppression) = self.stop_suppression.as_mut() {
            suppression.started = suppression
                .started
                .checked_sub(by)
                .unwrap_or(suppression.started);
        }
    }

    pub fn state(&self) -> VpnState {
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

    pub fn is_active(&self) -> bool {
        self.state().is_active()
    }

    pub fn has_child(&self) -> bool {
        self.child.is_some()
    }

    pub fn auth_started(&self) -> Option<Instant> {
        match self.phase {
            Phase::OfficialConnecting { started, .. } | Phase::Authenticating { started, .. } => {
                Some(started)
            }
            _ => None,
        }
    }

    pub fn auth_control(&self) -> Option<Arc<AuthControl>> {
        match &self.phase {
            Phase::OfficialConnecting { control, .. } | Phase::Authenticating { control, .. } => {
                Some(Arc::clone(control))
            }
            _ => None,
        }
    }

    pub fn is_authenticating(&self, epoch: u64) -> bool {
        self.operation_epoch == epoch
            && matches!(
                self.phase,
                Phase::OfficialConnecting { .. } | Phase::Authenticating { .. }
            )
    }

    pub fn begin_auth(&mut self) -> (u64, Arc<AuthControl>) {
        self.next_epoch();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        let control = Arc::new(AuthControl::new());
        control.mark_worker();
        self.phase = Phase::Authenticating {
            control: Arc::clone(&control),
            started: Instant::now(),
        };
        (self.operation_epoch, control)
    }

    pub fn cancel_auth(&mut self) -> Option<u32> {
        self.request_auth_cancel(false)
    }

    /// Requests cancellation of the current authentication. The phase is kept
    /// until the worker confirms that the child has exited, so the UI never
    /// reports a cancellation while the process is still running.
    pub fn request_auth_cancel(&mut self, timeout: bool) -> Option<u32> {
        let control = match &self.phase {
            Phase::OfficialConnecting { control, .. } | Phase::Authenticating { control, .. } => {
                Arc::clone(control)
            }
            _ => return None,
        };
        if !control.has_worker() {
            // A snapshot-derived "waiting for browser" phase has no process to
            // cancel; moving back to disconnected is safe immediately.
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

    pub fn auth_cancel_reason(&self) -> Option<AuthCancelReason> {
        self.auth_cancel
    }

    /// True while a requested authentication cancellation is waiting for the
    /// worker to confirm that the auth process has exited.
    // Used by the shared engine library; the TUI binary compiles this module
    // without the engine module.
    #[allow(dead_code)]
    pub fn is_auth_cancelling(&self) -> bool {
        self.auth_cancel.is_some()
            && matches!(
                self.phase,
                Phase::OfficialConnecting { .. } | Phase::Authenticating { .. }
            )
    }

    /// Time elapsed since authentication cancellation was requested, if one
    /// is currently pending.
    #[allow(dead_code)]
    pub fn auth_cancel_elapsed(&self) -> Option<Duration> {
        self.auth_cancel?;
        self.auth_cancel_started.map(|started| started.elapsed())
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn backdate_auth_cancel(&mut self, by: Duration) {
        if let Some(started) = self.auth_cancel_started {
            self.auth_cancel_started = Some(started.checked_sub(by).unwrap_or(started));
        }
    }

    /// Completes a requested cancellation after the worker reports that the
    /// authentication process is gone.
    pub fn auth_cancelled(&mut self) -> Option<AuthCancelReason> {
        let reason = self.auth_cancel.take()?;
        self.auth_cancel_started = None;
        self.next_epoch();
        self.phase = Phase::Disconnected;
        self.suppress_stale_polls();
        Some(reason)
    }

    pub fn begin_official_connect(&mut self) -> u64 {
        self.next_epoch();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.stop_suppression = None;
        self.last_tunnel = None;
        let control = Arc::new(AuthControl::new());
        control.mark_worker();
        self.phase = Phase::OfficialConnecting {
            control,
            started: Instant::now(),
        };
        self.operation_epoch
    }

    pub fn begin_disconnect(&mut self) -> u64 {
        self.next_epoch();
        self.phase = Phase::Disconnecting;
        self.operation_epoch
    }

    pub fn begin_waiting_sudo(&mut self, action: SudoAction, cookie: Option<String>) {
        self.next_epoch();
        self.phase = Phase::WaitingSudo { action, cookie };
    }

    pub fn begin_sudo_auth(&mut self) -> u64 {
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.sudo_epoch
    }

    pub fn is_current_sudo_auth(&self, epoch: u64) -> bool {
        self.sudo_epoch == epoch && matches!(self.phase, Phase::WaitingSudo { .. })
    }

    pub fn sudo_action(&self) -> Option<SudoAction> {
        match self.phase {
            Phase::WaitingSudo { action, .. } => Some(action),
            _ => None,
        }
    }

    pub fn cancel_sudo(&mut self) -> Option<SudoAction> {
        let action = self.take_sudo_request()?.action;
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        Some(action)
    }

    pub fn take_sudo_request(&mut self) -> Option<SudoRequest> {
        let Phase::WaitingSudo { action, cookie } = &self.phase else {
            return None;
        };
        let action = *action;
        let cookie = cookie.clone();
        self.next_epoch();
        self.phase = match action {
            SudoAction::Connect => {
                self.suppress_stale_polls();
                Phase::Disconnected
            }
            SudoAction::Disconnect | SudoAction::Quit => {
                // A restored tunnel is live; do not keep suppressing its
                // polls after the disconnect prompt was abandoned.
                self.stop_suppression = None;
                Phase::Connected
            }
        };
        Some(SudoRequest { action, cookie })
    }

    pub fn start_gpclient(&mut self, child: ChildGuard) {
        self.terminate_child();
        let child = child.with_platform_from(
            Arc::clone(&self.process_control),
            Arc::clone(&self.process_inspector),
        );
        self.child = Some(child);
        self.phase = Phase::Connecting;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.next_generation();
    }

    /// Cancels an owned tunnel startup and drains its complete process tree.
    /// Returns `None` when the connection is not in [`Phase::Connecting`] or
    /// has no tracked child (for example a poll-derived Connecting state owned
    /// by an external backend).
    pub fn cancel_connecting_with_report(&mut self) -> Option<CancelReport> {
        if !matches!(self.phase, Phase::Connecting) || self.child.is_none() {
            return None;
        }
        let report = self
            .child
            .take()
            .and_then(|mut child| child.terminate_tracked());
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
        // Invalidate stale poll snapshots and any completion from the
        // superseded connect operation.
        self.next_epoch();
        Some(CancelReport { survivors })
    }

    /// Cancels an owned tunnel startup. Returns `false` when the connection is
    /// not in [`Phase::Connecting`] or has no tracked child (for example a
    /// poll-derived Connecting state owned by an external backend).
    // Used by the shared engine library; the TUI binary compiles this module
    // without the engine module.
    #[allow(dead_code)]
    pub fn cancel_connecting(&mut self) -> bool {
        self.cancel_connecting_with_report().is_some()
    }

    pub fn connected(&mut self) {
        self.phase = Phase::Connected;
        self.next_generation();
    }

    pub fn disconnected(&mut self) {
        let report = self
            .child
            .take()
            .and_then(|mut child| child.terminate_tracked());
        let tracked = report.map(|report| report.tracked).unwrap_or_default();
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.suppress_tunnels(tracked);
        self.next_generation();
    }

    pub fn failed(&mut self) {
        // Keep the child tracked. A failed disconnect must not silently discard
        // a tunnel that may still be alive; the user can retry or quit.
        self.phase = Phase::Failed;
        self.next_generation();
    }

    /// Records the error currently shown from a poll snapshot. `None` means the
    /// last snapshot succeeded and its transient error (if any) may be cleared.
    pub fn set_poll_error(&mut self, error: Option<String>) {
        self.poll_error = error;
    }

    pub fn poll_error(&self) -> Option<&str> {
        self.poll_error.as_deref()
    }

    pub fn terminate_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.terminate_tracked();
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Generation of the current deliberate operation. Prefer this when
    /// matching completion messages; [`Self::epoch`] is the snapshot/request
    /// generation and also advances on local completions.
    pub fn operation_epoch(&self) -> u64 {
        self.operation_epoch
    }

    pub fn is_current_operation(&self, epoch: u64) -> bool {
        self.operation_epoch == epoch
    }

    // Used by tests and simple callers that do not have a tunnel identity.
    #[allow(dead_code)]
    pub fn reconcile(&mut self, snapshot: VpnState, gpclient_running: bool) {
        let _ = self.reconcile_snapshot(snapshot, gpclient_running, None);
    }

    /// Reconciles a poll snapshot. `tunnel` is the verified tunnel process
    /// identity from the snapshot (when available). Remembering that identity
    /// lets a local stop suppress only the process that was asked to stop,
    /// while still adopting a genuinely new external tunnel.
    pub fn reconcile_snapshot(
        &mut self,
        snapshot: VpnState,
        gpclient_running: bool,
        tunnel: Option<ProcessIdentity>,
    ) -> ReconcileOutcome {
        let next = reconcile_state(self.state(), snapshot, gpclient_running);
        if snapshot == VpnState::Disconnected && tunnel.is_none() {
            // A clean snapshot confirms the stop completed.
            self.stop_suppression = None;
        } else if self.stop_suppression.is_some() {
            let matches_stopped = match tunnel {
                Some(identity) => self
                    .stop_suppression
                    .as_ref()
                    .is_some_and(|suppression| suppression.tunnels.contains(&identity)),
                // Without process identity (tests or a backend that does not
                // expose it) treat Connecting/Connected as stale while a local
                // stop is awaiting a clean snapshot.
                None => true,
            };
            if !matches_stopped {
                // A different verified process is a real external tunnel.
                self.stop_suppression = None;
            } else if tunnel.is_none()
                && self
                    .stop_suppression
                    .as_ref()
                    .is_some_and(|suppression| suppression.started.elapsed() >= FALLBACK_STOP_GRACE)
            {
                // Do not permanently ignore an external tunnel on backends
                // that cannot provide a process identity.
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

    pub fn reap_child(&mut self) -> Option<ExitStatus> {
        let status = self.child.as_mut()?.try_wait().ok().flatten()?;
        self.child = None;
        if !status.success() {
            self.phase = Phase::Failed;
        } else {
            match self.phase {
                Phase::Connecting => self.phase = Phase::Disconnected,
                Phase::Connected | Phase::Disconnecting | Phase::Failed => {}
                Phase::WaitingSudo { .. } => {}
                _ => {}
            }
        }
        // The tunnel process is gone for good. Snapshots captured while it was
        // alive must not restore a stale Connected/Connecting view.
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
