use crate::model::VpnState;
use std::io;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// Why an in-flight authentication was asked to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthCancelReason {
    User,
    Timeout,
}

pub struct AuthControl {
    pid: AtomicU32,
    cancelled: AtomicBool,
    worker: AtomicBool,
}

impl AuthControl {
    pub(crate) fn new() -> Self {
        Self {
            pid: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            worker: AtomicBool::new(false),
        }
    }

    fn mark_worker(&self) {
        self.worker.store(true, Ordering::SeqCst);
    }

    fn has_worker(&self) -> bool {
        self.worker.load(Ordering::SeqCst)
    }

    pub fn register_child(&self, pid: u32) -> bool {
        self.pid.store(pid, Ordering::SeqCst);
        self.cancelled.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn pid(&self) -> u32 {
        self.pid.load(Ordering::Relaxed)
    }

    pub fn complete(&self) {
        self.pid.store(0, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) -> Option<u32> {
        self.cancelled.store(true, Ordering::SeqCst);
        let pid = self.pid.swap(0, Ordering::SeqCst);
        (pid > 0).then_some(pid)
    }
}

/// Owns a spawned tunnel process. `std::process::Child` does not terminate or
/// reap on drop, so every tunnel child is wrapped in this guard. Dropping the
/// guard kills and waits for the process, which keeps a live tunnel from being
/// silently orphaned by a phase transition or by quitting.
pub struct ChildGuard {
    child: Option<Child>,
    grouped: bool,
}

impl ChildGuard {
    pub fn new(child: Child) -> Self {
        Self {
            child: Some(child),
            grouped: false,
        }
    }

    /// Wraps a child that was spawned as the leader of its own process group.
    pub fn new_group(child: Child) -> Self {
        Self {
            child: Some(child),
            grouped: true,
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let Some(child) = self.child.as_ref() else {
            return Ok(None);
        };
        if self.grouped {
            let pid = child.id();
            match process_state(pid) {
                Some('Z') => {
                    // Do not let std reap the leader before the group has been
                    // signalled: a TERM-ignoring helper may still hold the
                    // pgid and outlive its parent.
                    return Ok(self.terminate());
                }
                Some(_) => return Ok(None),
                None => {}
            }
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let status = child.try_wait()?;
        if status.is_some() {
            self.child = None;
        }
        Ok(status)
    }

    /// Transfers the process back to the caller without terminating it.
    pub fn into_child(mut self) -> Option<Child> {
        self.child.take()
    }

    /// Stops the process (and its process group when it owns one) and waits for
    /// it, returning its exit status when it was still tracked.
    ///
    /// Grouped children get a short SIGTERM grace period so gpclient can tear
    /// down routes and DNS; then the whole group is SIGKILLed even when the
    /// direct leader already exited, because a helper may still be alive. The
    /// leader is kept as a zombie while we signal, so its pid/group id cannot
    /// have been reused.
    pub fn terminate(&mut self) -> Option<ExitStatus> {
        let mut child = self.child.take()?;
        let pid = child.id();
        if self.grouped {
            let initially_exited = matches!(process_state(pid), Some('Z') | None);
            if !initially_exited {
                signal_process_group(pid, "TERM");
                let deadline = Instant::now() + Duration::from_millis(500);
                while Instant::now() < deadline && !matches!(process_state(pid), Some('Z') | None) {
                    std::thread::sleep(Duration::from_millis(25));
                }
                signal_process_group(pid, "KILL");
            } else if matches!(process_state(pid), Some('Z')) {
                // The leader exited but is not reaped yet, so the pgid is still
                // allocated. Give any surviving group members a hard stop.
                signal_process_group(pid, "KILL");
            }
        } else {
            let _ = child.kill();
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        // Also signal the direct child as a fallback when group termination is
        // unavailable; otherwise wait() could block on a still-running tunnel.
        let _ = child.kill();
        child.wait().ok()
    }
}

impl From<Child> for ChildGuard {
    fn from(child: Child) -> Self {
        Self::new(child)
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

fn process_state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

fn signal_process_group(pid: u32, signal: &str) {
    // std's Child::kill only signals the direct child. Tunnel helpers may have
    // descendants, so terminate the whole group the child was started in.
    let _ = Command::new("kill")
        .args([format!("-{signal}"), format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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

/// Short window after a local cancel/disconnect during which a poll snapshot
/// captured before the stop cannot resurrect Connecting/Connected.
const LOCAL_STOP_POLL_GRACE: Duration = Duration::from_secs(5);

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
    /// Until when stale Connecting/Connected polls are ignored after a local
    /// cancellation or disconnect.
    poll_suppress_until: Option<Instant>,
}

impl Connection {
    pub fn new(initial: VpnState) -> Self {
        Self {
            phase: phase_for(initial),
            child: None,
            operation_epoch: 0,
            epoch: 0,
            poll_error: None,
            sudo_epoch: 0,
            auth_cancel: None,
            auth_cancel_started: None,
            poll_suppress_until: None,
        }
    }

    pub fn reset(&mut self, initial: VpnState) {
        self.next_epoch();
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.poll_suppress_until = None;
        self.poll_error = None;
        self.terminate_child();
        self.phase = phase_for(initial);
    }

    fn suppress_stale_polls(&mut self) {
        self.poll_suppress_until = Some(Instant::now() + LOCAL_STOP_POLL_GRACE);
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
        self.poll_suppress_until = None;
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
        self.poll_suppress_until = None;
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
            SudoAction::Disconnect | SudoAction::Quit => Phase::Connected,
        };
        Some(SudoRequest { action, cookie })
    }

    pub fn start_gpclient(&mut self, child: impl Into<ChildGuard>) {
        self.terminate_child();
        self.child = Some(child.into());
        self.phase = Phase::Connecting;
        self.poll_suppress_until = None;
        self.next_generation();
    }

    /// Cancels an owned tunnel startup. Returns `false` when the connection is
    /// not in [`Phase::Connecting`] or has no tracked child (for example a
    /// poll-derived Connecting state owned by an external backend).
    // Used by the shared engine library; the TUI binary compiles this module
    // without the engine module.
    #[allow(dead_code)]
    pub fn cancel_connecting(&mut self) -> bool {
        if !matches!(self.phase, Phase::Connecting) || self.child.is_none() {
            return false;
        }
        self.terminate_child();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.phase = Phase::Disconnected;
        self.suppress_stale_polls();
        // Invalidate stale poll snapshots and any completion from the
        // superseded connect operation.
        self.next_epoch();
        true
    }

    pub fn connected(&mut self) {
        self.phase = Phase::Connected;
        self.next_generation();
    }

    pub fn disconnected(&mut self) {
        self.terminate_child();
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.suppress_stale_polls();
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
            let _ = child.terminate();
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

    pub fn reconcile(&mut self, snapshot: VpnState, gpclient_running: bool) {
        let next = reconcile_state(self.state(), snapshot, gpclient_running);
        if let Some(until) = self.poll_suppress_until {
            if Instant::now() >= until || snapshot == VpnState::Disconnected {
                self.poll_suppress_until = None;
            } else if matches!(self.state(), VpnState::Disconnected | VpnState::Error)
                && matches!(next, VpnState::Connecting | VpnState::Connected)
            {
                // Ignore a poll captured before a local stop finished.
                return;
            }
        }
        if next == self.state() {
            return;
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

fn reconcile_state(current: VpnState, snapshot: VpnState, gpclient_running: bool) -> VpnState {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;

    fn sleeper() -> Child {
        Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn test child")
    }

    fn exited(pid: u32) -> bool {
        !Path::new(&format!("/proc/{pid}")).exists()
    }

    #[test]
    fn keeps_local_operations_when_snapshots_lag() {
        let mut connection = Connection::new(VpnState::Disconnected);
        connection.begin_auth();
        connection.reconcile(VpnState::Disconnected, false);
        assert_eq!(connection.state(), VpnState::WaitingBrowser);

        connection.begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
        let sudo_epoch = connection.begin_sudo_auth();
        connection.reconcile(VpnState::Connected, false);
        assert_eq!(connection.state(), VpnState::WaitingSudo);
        assert!(connection.is_current_sudo_auth(sudo_epoch));

        connection.connected();
        connection.begin_disconnect();
        connection.reconcile(VpnState::Disconnected, false);
        assert_eq!(connection.state(), VpnState::Disconnecting);

        connection.failed();
        connection.reconcile(VpnState::Disconnected, false);
        assert_eq!(connection.state(), VpnState::Error);
    }

    #[test]
    fn sudo_request_retains_cookie_and_restores_disconnect_child() {
        let mut connection = Connection::new(VpnState::Disconnected);
        connection.start_gpclient(ChildGuard::new(sleeper()));
        connection.begin_waiting_sudo(SudoAction::Disconnect, None);

        let request = connection.take_sudo_request().expect("sudo request");
        assert_eq!(request.action, SudoAction::Disconnect);
        assert_eq!(connection.state(), VpnState::Connected);
        assert!(connection.has_child());

        connection.begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
        let request = connection.take_sudo_request().expect("sudo request");
        assert_eq!(request.action, SudoAction::Connect);
        assert_eq!(request.cookie.as_deref(), Some("cookie"));
        assert_eq!(connection.state(), VpnState::Disconnected);

        connection.terminate_child();
    }

    #[test]
    fn take_sudo_request_outside_waiting_sudo_preserves_the_phase() {
        let mut connection = Connection::new(VpnState::Connected);
        let epoch = connection.epoch();

        assert!(connection.take_sudo_request().is_none());

        assert_eq!(connection.state(), VpnState::Connected);
        assert_eq!(connection.epoch(), epoch);
    }

    #[test]
    fn cancelling_auth_waits_for_the_worker_before_changing_state() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (epoch, control) = connection.begin_auth();
        assert!(!control.register_child(123));
        assert!(!connection.is_auth_cancelling());

        assert_eq!(connection.cancel_auth(), Some(123));
        assert!(connection.is_authenticating(epoch));
        assert_eq!(connection.state(), VpnState::WaitingBrowser);
        assert!(connection.is_auth_cancelling());
        assert_eq!(
            connection.auth_cancel_reason(),
            Some(AuthCancelReason::User)
        );

        // Cancelling again keeps the request without changing the epoch or
        // transition state.
        let epoch_after_cancel = connection.epoch();
        assert_eq!(connection.cancel_auth(), None);
        assert_eq!(connection.epoch(), epoch_after_cancel);
        assert_eq!(connection.state(), VpnState::WaitingBrowser);
        assert!(connection.is_auth_cancelling());

        assert_eq!(connection.auth_cancelled(), Some(AuthCancelReason::User));
        assert!(!connection.is_authenticating(epoch));
        assert!(!connection.is_auth_cancelling());
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    #[test]
    fn cancellation_before_child_spawn_is_observed_by_the_worker() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (epoch, control) = connection.begin_auth();

        assert_eq!(connection.cancel_auth(), None);
        assert!(control.register_child(456));
        control.complete();

        assert!(connection.is_authenticating(epoch));
        assert_eq!(
            connection.auth_cancel_reason(),
            Some(AuthCancelReason::User)
        );
        connection.auth_cancelled();
        assert!(!connection.is_authenticating(epoch));
        assert_eq!(control.pid(), 0);
    }

    #[test]
    fn cancelling_a_snapshot_only_browser_phase_is_immediate() {
        let mut connection = Connection::new(VpnState::WaitingBrowser);

        assert_eq!(connection.cancel_auth(), None);

        assert_eq!(connection.state(), VpnState::Disconnected);
        assert!(!connection.is_auth_cancelling());
    }

    #[test]
    fn a_new_auth_clears_a_previous_cancellation_request() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (_epoch, control) = connection.begin_auth();
        assert!(!control.register_child(123));
        connection.cancel_auth();
        assert!(connection.is_auth_cancelling());

        connection.begin_auth();

        assert!(!connection.is_auth_cancelling());
        assert_eq!(connection.auth_cancel_reason(), None);
    }

    #[test]
    fn official_connect_participates_in_the_auth_timeout() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let epoch = connection.begin_official_connect();
        let control = connection.auth_control().expect("auth control");

        assert!(connection.auth_started().is_some());
        assert!(connection.is_authenticating(epoch));

        assert_eq!(connection.request_auth_cancel(true), None);
        assert_eq!(
            connection.auth_cancel_reason(),
            Some(AuthCancelReason::Timeout)
        );
        assert_eq!(connection.auth_cancelled(), Some(AuthCancelReason::Timeout));
        assert_eq!(connection.state(), VpnState::Disconnected);
        assert!(control.is_cancelled());
    }

    #[test]
    fn transitions_advance_the_connection_generation() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let connect_epoch = connection.begin_official_connect();
        let disconnect_epoch = connection.begin_disconnect();

        assert_ne!(connect_epoch, disconnect_epoch);
        assert!(!connection.is_current_operation(connect_epoch));
        assert!(connection.is_current_operation(disconnect_epoch));
    }

    #[test]
    fn local_completions_advance_the_snapshot_generation_not_the_operation_epoch() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let epoch = connection.begin_official_connect();
        let generation = connection.epoch();

        connection.connected();

        assert_ne!(connection.epoch(), generation);
        // The completion remains the current operation; only snapshots from
        // before it are invalidated.
        assert_eq!(connection.operation_epoch(), epoch);
        assert!(connection.is_current_operation(epoch));

        let connected_generation = connection.epoch();
        connection.failed();
        assert_ne!(connection.epoch(), connected_generation);
        assert_eq!(connection.operation_epoch(), epoch);
    }

    #[test]
    fn dropping_a_child_guard_terminates_and_reaps_the_child() {
        let child = sleeper();
        let pid = child.id();
        {
            let _guard = ChildGuard::new(child);
        }
        assert!(exited(pid));
    }

    #[test]
    fn dropping_a_grouped_child_guard_terminates_the_group() {
        use std::os::unix::process::CommandExt;

        let child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        {
            let _guard = ChildGuard::new_group(child);
        }
        assert!(exited(pid));
    }

    #[test]
    fn grouped_termination_kills_members_after_the_leader_exits() {
        use std::os::unix::process::CommandExt;

        let path = std::env::temp_dir().join(format!("gp-tui-group-member-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!(
            "trap 'exit 0' TERM; sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; wait",
            path.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn grouped test child");
        let mut member = None;
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&path) {
                member = text.trim().parse::<u32>().ok();
                if member.is_some() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let member = member.expect("background group member pid");

        let mut guard = ChildGuard::new_group(child);
        guard.terminate();

        let mut gone = false;
        for _ in 0..100 {
            if exited(member) {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(gone, "background group member survived termination");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn grouped_reap_kills_members_after_the_leader_exits() {
        use std::os::unix::process::CommandExt;

        let path = std::env::temp_dir().join(format!("gp-tui-reap-member-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!(
            "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 0",
            path.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn grouped test child");
        let mut member = None;
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&path) {
                member = text.trim().parse::<u32>().ok();
                if member.is_some() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let member = member.expect("background group member pid");

        let mut connection = Connection::new(VpnState::Disconnected);
        connection.start_gpclient(ChildGuard::new_group(child));
        let mut status = None;
        for _ in 0..100 {
            status = connection.reap_child();
            if status.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(status.expect("leader should be reaped").success());

        let mut gone = false;
        for _ in 0..100 {
            if exited(member) {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(gone, "background group member survived reap");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cancelling_connecting_terminates_the_owned_child() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = sleeper();
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new(child));
        assert_eq!(connection.state(), VpnState::Connecting);
        assert!(connection.has_child());
        let epoch = connection.epoch();

        assert!(connection.cancel_connecting());

        assert_eq!(connection.state(), VpnState::Disconnected);
        assert!(!connection.has_child());
        assert!(exited(pid));
        assert_ne!(connection.epoch(), epoch);
        // A repeated cancel is a no-op and cannot resurrect the state.
        assert!(!connection.cancel_connecting());
        assert_eq!(connection.state(), VpnState::Disconnected);
        assert_eq!(connection.reap_child(), None);
        connection.reconcile(VpnState::Disconnected, connection.has_child());
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    #[test]
    fn stale_connecting_or_connected_poll_after_cancel_is_suppressed() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = sleeper();
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new(child));
        assert!(connection.cancel_connecting());
        assert!(exited(pid));

        // A poll captured before the child died cannot resurrect the tunnel.
        connection.reconcile(VpnState::Connecting, true);
        assert_eq!(connection.state(), VpnState::Disconnected);
        connection.reconcile(VpnState::Connected, true);
        assert_eq!(connection.state(), VpnState::Disconnected);

        // A clean Disconnected poll ends the grace window and later real
        // state is adopted normally.
        connection.reconcile(VpnState::Disconnected, false);
        connection.reconcile(VpnState::Connected, false);
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn auth_cancellation_also_suppresses_a_stale_connected_poll() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (_epoch, control) = connection.begin_auth();
        assert!(!control.register_child(123));
        assert_eq!(connection.cancel_auth(), Some(123));
        assert_eq!(connection.auth_cancelled(), Some(AuthCancelReason::User));
        assert_eq!(connection.state(), VpnState::Disconnected);

        connection.reconcile(VpnState::Connected, false);
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    #[test]
    fn cancelling_connecting_without_an_owned_child_is_not_claimed() {
        let mut connection = Connection::new(VpnState::Connecting);

        assert!(!connection.cancel_connecting());

        assert_eq!(connection.state(), VpnState::Connecting);
        assert!(!connection.has_child());
    }

    #[test]
    fn failed_and_reset_keep_child_ownership_explicit() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = sleeper();
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new(child));
        connection.failed();
        assert!(connection.has_child());
        assert!(!exited(pid));

        connection.reset(VpnState::Disconnected);
        assert!(!connection.has_child());
        assert!(exited(pid));
    }

    #[test]
    fn successful_disconnect_reaps_the_tracked_child() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = sleeper();
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new(child));
        connection.connected();

        connection.disconnected();

        assert!(!connection.has_child());
        assert!(exited(pid));
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    #[test]
    fn reconcile_does_not_lose_a_live_child() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = sleeper();
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new(child));
        connection.reconcile(VpnState::Connected, true);

        assert_eq!(connection.state(), VpnState::Connected);
        assert!(connection.has_child());
        assert!(!exited(pid));

        connection.reconcile(VpnState::Disconnected, false);
        assert!(!connection.has_child());
        assert!(exited(pid));
    }

    #[test]
    fn reaping_a_finished_child_updates_connecting_state() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = Command::new("true").spawn().expect("spawn test child");
        connection.start_gpclient(ChildGuard::new(child));

        let mut status = None;
        for _ in 0..100 {
            status = connection.reap_child();
            if status.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(status.expect("child should exit").success());
        assert!(!connection.has_child());
        assert_eq!(connection.state(), VpnState::Disconnected);
    }
}
