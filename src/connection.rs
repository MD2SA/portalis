use crate::model::VpnState;
use crate::platform::{
    LinuxProcessControl, LinuxProcessInspector, ManagedChild, ProcessControl, ProcessInspector,
    ProcessLineage, ProcessState, Signal, SignalError,
};
use std::collections::HashSet;
use std::io;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

fn default_process_control() -> Arc<dyn ProcessControl> {
    static CONTROL: OnceLock<Arc<dyn ProcessControl>> = OnceLock::new();
    Arc::clone(CONTROL.get_or_init(|| Arc::new(LinuxProcessControl::new())))
}

fn default_process_inspector() -> Arc<dyn ProcessInspector> {
    static INSPECTOR: OnceLock<Arc<dyn ProcessInspector>> = OnceLock::new();
    Arc::clone(INSPECTOR.get_or_init(|| Arc::new(LinuxProcessInspector::new())))
}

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

/// Stable identity of a process: its PID plus the start time reported by the
/// platform inspector (Linux: `/proc/<pid>/stat`). Comparing both prevents a
/// recycled PID from matching an older tunnel process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_ticks: u64,
}

#[derive(Debug, Clone, Default)]
pub struct TerminationReport {
    /// Exit status of the directly spawned child when it was reaped in time.
    pub status: Option<ExitStatus>,
    /// Every process that was identified as part of the owned process tree.
    pub tracked: Vec<ProcessIdentity>,
    /// Tracked processes that were still alive after termination attempts.
    pub survivors: Vec<ProcessIdentity>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct CancelReport {
    pub survivors: Vec<ProcessIdentity>,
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

/// Owns a spawned tunnel process. The platform [`ManagedChild`] is held
/// end-to-end (never downgraded to `std::process::Child`), and every tunnel
/// child is wrapped in this guard. Dropping the
/// guard kills and waits for the whole owned process tree, which keeps a live
/// tunnel from being silently orphaned by a phase transition or by quitting.
pub struct ChildGuard {
    child: Option<Box<dyn ManagedChild>>,
    grouped: bool,
    /// Process identities discovered while the leader was alive. This keeps
    /// track of descendants even when a wrapper such as sudo puts them in a
    /// new session/process group or the leader exits before cleanup finishes.
    tracked: Vec<ProcessIdentity>,
    process_control: Arc<dyn ProcessControl>,
    process_inspector: Arc<dyn ProcessInspector>,
}

impl ChildGuard {
    pub fn new(child: Box<dyn ManagedChild>) -> Self {
        Self::with_process_platform(
            child,
            false,
            default_process_control(),
            default_process_inspector(),
        )
    }

    /// Wraps a child that was spawned as the leader of its own process group.
    pub fn new_group(child: Box<dyn ManagedChild>) -> Self {
        let mut guard = Self::with_process_platform(
            child,
            true,
            default_process_control(),
            default_process_inspector(),
        );
        // Seed descendant tracking as early as possible while the leader is
        // guaranteed to be alive (some wrappers fork a monitor/session leader).
        guard.refresh_tracked();
        guard
    }

    /// Wraps a child with explicit platform process adapters (useful for tests
    /// and future engine wiring).
    pub fn with_process_platform(
        child: Box<dyn ManagedChild>,
        grouped: bool,
        process_control: Arc<dyn ProcessControl>,
        process_inspector: Arc<dyn ProcessInspector>,
    ) -> Self {
        Self {
            child: Some(child),
            grouped,
            tracked: Vec::new(),
            process_control,
            process_inspector,
        }
    }

    fn with_platform_from(
        mut self,
        process_control: Arc<dyn ProcessControl>,
        process_inspector: Arc<dyn ProcessInspector>,
    ) -> Self {
        self.process_control = process_control;
        self.process_inspector = process_inspector;
        self
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.child.is_none() {
            return Ok(None);
        }
        if self.grouped {
            self.refresh_tracked();
            let pid = self.child.as_ref().map(|child| child.pid()).unwrap_or(0);
            let leader_alive =
                process_state(&*self.process_inspector, pid).is_some_and(ProcessState::is_alive);
            if leader_alive {
                return Ok(None);
            }
            // Do not let std reap the leader before the group has been
            // signalled: a TERM-ignoring helper may still hold the pgid and
            // outlive its parent.
            let report = self.terminate_tracked();
            return Ok(report.and_then(|report| report.status));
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
    pub fn into_child(mut self) -> Option<Box<dyn ManagedChild>> {
        self.child.take()
    }

    fn refresh_tracked(&mut self) {
        if !self.grouped {
            return;
        }
        let Some(pid) = self.child.as_ref().map(|child| child.pid()) else {
            return;
        };
        self.refresh_tracked_for(pid);
    }

    fn refresh_tracked_for(&mut self, leader_pid: u32) {
        if !self.grouped {
            return;
        }
        let discovered = discover_tree(&*self.process_inspector, leader_pid, true, &self.tracked);
        merge_identities(&mut self.tracked, discovered);
    }

    /// Stops the process (and its whole owned process tree when it owns one)
    /// and waits for it. Returns its exit status when it was still tracked.
    ///
    /// Direct `sudo` children are especially important here: sudo 1.9.x
    /// defaults to `use_pty`, which starts a monitor in a new session and runs
    /// the real command in yet another process group. Signalling only the
    /// original group therefore misses the actual `gpclient` process. This
    /// method discovers descendants, sessions and process groups of the owned
    /// tree before signalling, escalates TERM to KILL, and does not return
    /// while the identified tree is still alive (unless a wrapper is truly
    /// unkillable, in which case survivors are reported).
    pub fn terminate(&mut self) -> Option<ExitStatus> {
        self.terminate_tracked().and_then(|report| report.status)
    }

    /// Like [`Self::terminate`], but also returns the identities of the tree
    /// and any processes that survived termination.
    pub fn terminate_tracked(&mut self) -> Option<TerminationReport> {
        let mut child = self.child.take()?;
        let pid = child.pid();
        if !self.grouped {
            // TERM, grace, KILL and reap through the platform child.
            let status = child.terminate().ok().flatten();
            return Some(TerminationReport {
                status,
                tracked: Vec::new(),
                survivors: Vec::new(),
            });
        }

        // Capture the tree while the leader is still present. Include any
        // previously discovered descendants so a leader that exits early does
        // not make its reparented children disappear from our view.
        let discovered = discover_tree(&*self.process_inspector, pid, true, &self.tracked);
        merge_identities(&mut self.tracked, discovered);

        // Phase 1: polite SIGTERM to the leader's process group (sudo forwards
        // it to its monitor/command) and to non-sudo descendants that moved to
        // another session/process group (or crossed a wrapper).
        let leader_running =
            process_state(&*self.process_inspector, pid).is_some_and(ProcessState::is_alive);
        signal_group(&*self.process_control, pid, Signal::Term);
        if leader_running {
            signal_pid(&*self.process_control, pid, Signal::Term);
        }
        for identity in self.tracked.clone() {
            if identity.pid == pid || !identity_alive(&*self.process_inspector, identity) {
                continue;
            }
            let comm = process_comm(&*self.process_inspector, identity.pid);
            if comm == "sudo" || protected_process(&*self.process_inspector, identity.pid, &comm) {
                continue;
            }
            signal_pid(&*self.process_control, identity.pid, Signal::Term);
        }

        // Phase 2: give gpclient time to tear down its tunnel/DNS/routes.
        let term_deadline = Instant::now() + Duration::from_millis(500);
        loop {
            self.refresh_tracked_for(pid);
            let leader_done =
                !process_state(&*self.process_inspector, pid).is_some_and(ProcessState::is_alive);
            let live_descendants = self.tracked.iter().copied().any(|identity| {
                identity.pid != pid && identity_alive(&*self.process_inspector, identity)
            });
            if leader_done && !live_descendants {
                break;
            }
            if Instant::now() >= term_deadline {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        // Phase 3: force-stop. Kill the leader/group first: the sudo monitor
        // detects EOF on its backchannel and tears down the command even when
        // that command runs as root and cannot be signalled by our uid.
        if process_state(&*self.process_inspector, pid).is_some_and(ProcessState::is_alive) {
            signal_pid(&*self.process_control, pid, Signal::Kill);
        }
        // Even when the leader is a zombie its pgid is still reserved and
        // helpers in that group must not survive.
        signal_group(&*self.process_control, pid, Signal::Kill);
        self.refresh_tracked_for(pid);
        for identity in self.tracked.clone() {
            if identity.pid == pid || !identity_alive(&*self.process_inspector, identity) {
                continue;
            }
            let comm = process_comm(&*self.process_inspector, identity.pid);
            // Do not kill a sudo monitor directly while non-wrapper children
            // may still be alive; it is what cleans up a root-owned gpclient.
            if comm == "sudo" || protected_process(&*self.process_inspector, identity.pid, &comm) {
                continue;
            }
            signal_pid(&*self.process_control, identity.pid, Signal::Kill);
        }

        // Wait for wrapper cleanup. sudo's monitor uses a 2s sleep before its
        // final SIGKILL when its leader dies, so allow enough time for the
        // actual gateway process to disappear.
        let cleanup_deadline = Instant::now() + Duration::from_millis(3000);
        loop {
            self.refresh_tracked_for(pid);
            let survivors: Vec<ProcessIdentity> = self
                .tracked
                .iter()
                .copied()
                .filter(|identity| identity_alive(&*self.process_inspector, *identity))
                .collect();
            if survivors.is_empty() {
                break;
            }
            // Once only wrapper processes remain, no tunnel command can be
            // orphaned by stopping the lingering monitor.
            let has_non_wrapper = survivors.iter().any(|identity| {
                let comm = process_comm(&*self.process_inspector, identity.pid);
                comm != "sudo" && !protected_process(&*self.process_inspector, identity.pid, &comm)
            });
            if !has_non_wrapper {
                for identity in survivors {
                    if identity.pid != pid
                        && !protected_process(
                            &*self.process_inspector,
                            identity.pid,
                            &process_comm(&*self.process_inspector, identity.pid),
                        )
                    {
                        signal_pid(&*self.process_control, identity.pid, Signal::Kill);
                    }
                }
            }
            if Instant::now() >= cleanup_deadline {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        let tracked = self.tracked.clone();
        let survivors: Vec<ProcessIdentity> = tracked
            .iter()
            .copied()
            .filter(|identity| identity_alive(&*self.process_inspector, *identity))
            .collect();

        let (status, remaining_child) = reap_with_timeout(child, Duration::from_millis(300));
        if let Some(mut child) = remaining_child {
            // Never block the engine thread on an unkillable process; a
            // detached reaper avoids leaking a zombie if it exits later.
            thread::spawn(move || {
                let _ = child.wait();
            });
        }

        Some(TerminationReport {
            status,
            tracked,
            survivors,
        })
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.terminate_tracked();
    }
}

fn reap_with_timeout(
    mut child: Box<dyn ManagedChild>,
    timeout: Duration,
) -> (Option<ExitStatus>, Option<Box<dyn ManagedChild>>) {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return (Some(status), None),
            Ok(None) => {}
            Err(_) => return (None, Some(child)),
        }
        if Instant::now() >= deadline {
            return (None, Some(child));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Stable identity of `pid` from the platform inspector (`None` when the
/// process is gone or the inspector does not expose process lineage).
pub(crate) fn process_identity(
    inspector: &dyn ProcessInspector,
    pid: u32,
) -> Option<ProcessIdentity> {
    let lineage = inspector.lineage(pid).ok()?;
    Some(ProcessIdentity {
        pid,
        start_ticks: lineage.start_ticks,
    })
}

fn identity_alive(inspector: &dyn ProcessInspector, identity: ProcessIdentity) -> bool {
    let Some(current) = process_identity(inspector, identity.pid) else {
        return false;
    };
    current.start_ticks == identity.start_ticks
        && process_state(inspector, identity.pid).is_some_and(ProcessState::is_alive)
}

fn merge_identities(
    target: &mut Vec<ProcessIdentity>,
    incoming: impl IntoIterator<Item = ProcessIdentity>,
) {
    for identity in incoming {
        if !target.contains(&identity) {
            target.push(identity);
        }
    }
}

fn discover_tree(
    inspector: &dyn ProcessInspector,
    leader_pid: u32,
    grouped: bool,
    tracked: &[ProcessIdentity],
) -> Vec<ProcessIdentity> {
    // An unreadable process table yields no discoveries; the leader itself is
    // still signalled by pid/group.
    let entries = inspector.list_lineage().unwrap_or_default();
    select_tree_identities(leader_pid, grouped, tracked, &entries)
}

fn select_tree_identities(
    leader_pid: u32,
    grouped: bool,
    tracked: &[ProcessIdentity],
    entries: &[ProcessLineage],
) -> Vec<ProcessIdentity> {
    use std::collections::HashMap;
    let by_pid: HashMap<u32, &ProcessLineage> =
        entries.iter().map(|entry| (entry.pid, entry)).collect();
    let leader_session = by_pid
        .get(&leader_pid)
        .map(|entry| entry.session)
        .unwrap_or(0);
    let self_pid = std::process::id();
    let mut selected: HashSet<u32> = HashSet::new();
    if leader_pid > 1 && leader_pid != self_pid && by_pid.contains_key(&leader_pid) {
        selected.insert(leader_pid);
    }
    if grouped {
        for entry in entries {
            if entry.pgrp == leader_pid && entry.pid > 1 && entry.pid != self_pid {
                selected.insert(entry.pid);
            }
        }
    }
    for identity in tracked {
        if let Some(entry) = by_pid.get(&identity.pid) {
            if entry.start_ticks == identity.start_ticks && entry.pid > 1 && entry.pid != self_pid {
                selected.insert(entry.pid);
            }
        }
    }
    loop {
        let mut changed = false;
        for entry in entries {
            if selected.contains(&entry.pid) || entry.pid <= 1 || entry.pid == self_pid {
                continue;
            }
            let child_of_selected = selected.contains(&entry.ppid);
            let session_owned = entry.session != 0
                && entry.session != leader_session
                && selected.contains(&entry.session);
            let group_owned = entry.pgrp != 0 && selected.contains(&entry.pgrp);
            if child_of_selected || session_owned || group_owned {
                selected.insert(entry.pid);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    selected
        .into_iter()
        .filter_map(|pid| {
            by_pid.get(&pid).map(|entry| ProcessIdentity {
                pid,
                start_ticks: entry.start_ticks,
            })
        })
        .collect()
}

fn process_comm(inspector: &dyn ProcessInspector, pid: u32) -> String {
    inspector
        .inspect(pid)
        .map(|info| info.name)
        .unwrap_or_default()
}

fn protected_process(inspector: &dyn ProcessInspector, pid: u32, comm: &str) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return true;
    }
    if comm == "gpservice" || comm == "gpgui" {
        return true;
    }
    inspector
        .inspect(pid)
        .is_ok_and(|info| info.argv.iter().any(|arg| arg == "launch-gui"))
}

fn signal_succeeded(result: Result<(), SignalError>) -> bool {
    match result {
        Ok(()) => true,
        // Process already gone is idempotent. The Linux adapter maps ESRCH to
        // Ok already; keep this guard for injected/alternative controllers.
        Err(SignalError::Io {
            raw_os_error: Some(code),
            ..
        }) if code == libc::ESRCH => true,
        Err(_) => false,
    }
}

fn signal_pid(control: &dyn ProcessControl, pid: u32, signal: Signal) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    signal_succeeded(control.signal_pid(pid, signal))
}

fn signal_group(control: &dyn ProcessControl, pgid: u32, signal: Signal) -> bool {
    if pgid <= 1 {
        return false;
    }
    signal_succeeded(control.signal_group(pgid, signal))
}

/// Process state from the platform inspector. Any inspection error is treated
/// as an unknown/missing process, matching the previous procfs read behavior.
fn process_state(inspector: &dyn ProcessInspector, pid: u32) -> Option<ProcessState> {
    inspector.inspect(pid).ok().map(|info| info.state)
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

/// How long a local stop waits for a poll to confirm that a remembered
/// tunnel process has exited before surfacing an explicit Error.
const STOP_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);
/// Bounded suppression for backends that do not expose a tunnel process
/// identity (for example the official CLI). Verified gpclient identities use
/// the longer identity-based suppression below instead.
const FALLBACK_STOP_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
struct StopSuppression {
    /// Tunnel process identities involved in the local stop. A poll that still
    /// reports one of these must not resurrect Connecting/Connected.
    tunnels: Vec<ProcessIdentity>,
    started: Instant,
    escalated: bool,
}

/// Result of reconciling one backend poll with local connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Normal,
    /// A stale/stopping poll was ignored.
    Suppressed,
    /// The same stopped tunnel process is still reported after the
    /// confirmation timeout; the state was moved to Error and the frontend
    /// should surface an explicit error.
    PersistentStoppedTunnel(ProcessIdentity),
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

/// Wraps a test-spawned `std::process::Child` as the platform child type.
#[cfg(test)]
pub(crate) fn managed_std_child(
    child: std::process::Child,
    grouped: bool,
) -> Box<dyn ManagedChild> {
    Box::new(crate::platform::LinuxChild::from_std_child(child, grouped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{ProcessError, ProcessInfo};
    use std::path::Path;
    use std::process::{Child, Command};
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

    fn fake_tree() -> crate::backend::test_support::FakeProcessInspector {
        use crate::backend::test_support::{fake_process, FakeProcessInspector};
        let live =
            |pid, name, argv: &[&str]| fake_process(pid, name, 1000, ProcessState::Running, argv);
        FakeProcessInspector::new(1000)
            // Leader (sudo) with its own group.
            .with_process(live(5000, "sudo", &["sudo", "gpclient"]), 100)
            .with_lineage(5000, 1, 5000, 5000)
            // Monitor in a new session/group, child of the leader.
            .with_process(live(5001, "sudo", &["sudo"]), 101)
            .with_lineage(5001, 5000, 5001, 5001)
            // Real tunnel: child of the monitor in yet another group.
            .with_process(live(5002, "gpclient", &["gpclient", "connect"]), 102)
            .with_lineage(5002, 5001, 5002, 5001)
            // Unrelated bystander.
            .with_process(live(6000, "sleep", &["sleep", "30"]), 200)
            .with_lineage(6000, 1, 6000, 6000)
    }

    #[test]
    fn discover_tree_walks_descendants_through_the_platform_inspector() {
        let inspector = fake_tree();
        let mut pids: Vec<u32> = discover_tree(&inspector, 5000, true, &[])
            .into_iter()
            .map(|identity| identity.pid)
            .collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![5000, 5001, 5002]);

        let identities = discover_tree(&inspector, 5000, true, &[]);
        assert!(identities.contains(&ProcessIdentity {
            pid: 5002,
            start_ticks: 102,
        }));
    }

    #[test]
    fn tracked_identity_with_recycled_pid_is_not_adopted() {
        let inspector = fake_tree();
        // 6000 was tracked with a different start time (pid recycled): the
        // stale identity must not pull in the bystander or count as alive.
        let stale = ProcessIdentity {
            pid: 6000,
            start_ticks: 199,
        };
        let pids: Vec<u32> = discover_tree(&inspector, 5000, true, &[stale])
            .into_iter()
            .map(|identity| identity.pid)
            .collect();
        assert!(!pids.contains(&6000));
        assert!(!identity_alive(&inspector, stale));
        assert!(identity_alive(
            &inspector,
            ProcessIdentity {
                pid: 6000,
                start_ticks: 200,
            }
        ));
    }

    #[test]
    fn discover_tree_is_empty_when_the_inspector_cannot_list_processes() {
        let inspector = crate::backend::test_support::FakeProcessInspector::new(1000)
            .with_scan_error(ProcessError::Unsupported {
                detail: "none".to_string(),
            });
        assert!(discover_tree(&inspector, 5000, true, &[]).is_empty());
        assert_eq!(process_identity(&inspector, 5000), None);
        // An inspector that exposes no lineage at all behaves the same.
        assert_eq!(process_identity(&FakeInspector, 10), None);
        assert!(discover_tree(&FakeInspector, 10, true, &[]).is_empty());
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(sleeper(), false)));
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
            let _guard = ChildGuard::new(managed_std_child(child, false));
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
            let _guard = ChildGuard::new_group(managed_std_child(child, true));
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

        let mut guard = ChildGuard::new_group(managed_std_child(child, true));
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
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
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
        connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));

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

    fn grouped_sleeper() -> Child {
        use std::os::unix::process::CommandExt;
        Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn grouped test child")
    }

    fn stopped(pid: u32) -> bool {
        let inspector = default_process_inspector();
        let mut gone = false;
        for _ in 0..200 {
            if !process_state(&*inspector, pid).is_some_and(ProcessState::is_alive) {
                gone = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        gone
    }

    fn wait_for_pid_file(path: &Path) -> u32 {
        for _ in 0..200 {
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    return pid;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("pid file was not written: {}", path.display());
    }

    #[test]
    fn grouped_termination_kills_descendant_in_a_new_session() {
        use std::os::unix::process::CommandExt;

        let path =
            std::env::temp_dir().join(format!("gp-tui-session-descendant-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!(
            "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
            path.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn grouped test child");
        let leader = child.id();
        let descendant = wait_for_pid_file(&path);
        let lineage = default_process_inspector()
            .lineage(descendant)
            .expect("descendant lineage");
        let (pgrp, session) = (lineage.pgrp, lineage.session);
        assert_ne!(pgrp, leader);
        assert_eq!(session, descendant);

        let mut bystander = Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn bystander");
        let bystander_pid = bystander.id();

        let mut guard = ChildGuard::new_group(managed_std_child(child, true));
        let report = guard.terminate_tracked().expect("termination report");

        assert!(
            report.survivors.is_empty(),
            "survivors: {:?}",
            report.survivors
        );
        assert!(
            stopped(descendant),
            "new-session descendant survived termination"
        );
        assert!(stopped(leader));
        assert!(
            process_state(&*default_process_inspector(), bystander_pid)
                .is_some_and(ProcessState::is_alive),
            "unrelated bystander was killed"
        );

        let _ = bystander.kill();
        let _ = bystander.wait();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn grouped_termination_kills_descendant_that_outlives_its_leader() {
        use std::os::unix::process::CommandExt;

        let path =
            std::env::temp_dir().join(format!("gp-tui-orphan-descendant-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!(
            "trap 'exit 0' TERM; setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
            path.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn grouped test child");
        let leader = child.id();
        let descendant = wait_for_pid_file(&path);

        let mut guard = ChildGuard::new_group(managed_std_child(child, true));
        let report = guard.terminate_tracked().expect("termination report");

        assert!(
            report.survivors.is_empty(),
            "survivors: {:?}",
            report.survivors
        );
        assert!(stopped(leader), "leader survived termination");
        assert!(
            stopped(descendant),
            "descendant outlived leader termination"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn stopped_tunnel_identity_is_suppressed_until_clean_or_new_process() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = grouped_sleeper();
        let identity =
            process_identity(&*default_process_inspector(), child.id()).expect("child identity");
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        let report = connection
            .cancel_connecting_with_report()
            .expect("owned cancel report");
        assert!(report.survivors.is_empty());
        assert_eq!(connection.state(), VpnState::Disconnected);

        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Disconnected);

        // A different verified process is a real external tunnel and is adopted.
        let other = ProcessIdentity {
            pid: identity.pid.wrapping_add(100_000),
            start_ticks: identity.start_ticks.wrapping_add(1),
        };
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connected, false, Some(other)),
            ReconcileOutcome::Normal
        );
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn persistent_stopped_tunnel_escalates_to_error_instead_of_bouncing() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let child = grouped_sleeper();
        let identity =
            process_identity(&*default_process_inspector(), child.id()).expect("child identity");
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        assert!(connection.cancel_connecting());
        connection.backdate_stop_suppression(STOP_CONFIRM_TIMEOUT + Duration::from_millis(50));

        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity)),
            ReconcileOutcome::PersistentStoppedTunnel(identity)
        );
        assert_eq!(connection.state(), VpnState::Error);

        // The same stale process remains suppressed; it never bounces back.
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Error);
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connected, false, Some(identity)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Error);
    }

    #[test]
    fn local_disconnect_remembers_the_tunnel_process_identity() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let identity = ProcessIdentity {
            pid: 43210,
            start_ticks: 777,
        };
        connection.reconcile_snapshot(VpnState::Connected, false, Some(identity));
        assert_eq!(connection.state(), VpnState::Connected);

        connection.begin_disconnect();
        connection.disconnected();
        assert_eq!(connection.state(), VpnState::Disconnected);

        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Disconnected);
        // A clean Disconnected poll ends suppression and later real state is
        // adopted normally.
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Disconnected, false, None),
            ReconcileOutcome::Normal
        );
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connected, false, Some(identity)),
            ReconcileOutcome::Normal
        );
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn fallback_stop_suppression_expires_for_unidentified_tunnels() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (_epoch, control) = connection.begin_auth();
        assert!(!control.register_child(123));
        connection.cancel_auth();
        connection.auth_cancelled();
        connection.backdate_stop_suppression(FALLBACK_STOP_GRACE + Duration::from_millis(50));
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connected, false, None),
            ReconcileOutcome::Normal
        );
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn poll_derived_stop_remembers_last_tunnel_identity() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let identity = ProcessIdentity {
            pid: 4567,
            start_ticks: 99,
        };
        connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity));
        assert_eq!(connection.state(), VpnState::Connecting);
        connection.suppress_stale_polls();
        connection.begin_disconnect();
        connection.disconnected();
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connecting, false, Some(identity)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    #[derive(Default)]
    struct RecordingControl {
        pid_calls: std::sync::Mutex<Vec<(u32, Signal)>>,
        group_calls: std::sync::Mutex<Vec<(u32, Signal)>>,
        fail_esrch: bool,
    }

    impl ProcessControl for RecordingControl {
        fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
            self.pid_calls.lock().unwrap().push((pid, signal));
            if self.fail_esrch {
                Err(SignalError::Io {
                    target: pid,
                    raw_os_error: Some(libc::ESRCH),
                    detail: "gone".to_string(),
                })
            } else {
                Ok(())
            }
        }

        fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
            self.group_calls.lock().unwrap().push((pgid, signal));
            if self.fail_esrch {
                Err(SignalError::Io {
                    target: pgid,
                    raw_os_error: Some(libc::ESRCH),
                    detail: "gone".to_string(),
                })
            } else {
                Ok(())
            }
        }
    }

    struct DeniedControl;

    impl ProcessControl for DeniedControl {
        fn signal_pid(&self, pid: u32, _signal: Signal) -> Result<(), SignalError> {
            Err(SignalError::PermissionDenied {
                target: pid,
                detail: "denied".to_string(),
            })
        }

        fn signal_group(&self, pgid: u32, _signal: Signal) -> Result<(), SignalError> {
            Err(SignalError::PermissionDenied {
                target: pgid,
                detail: "denied".to_string(),
            })
        }
    }

    struct FakeInspector;

    impl FakeInspector {
        fn info(pid: u32, name: &str, state: ProcessState, argv: &[&str]) -> ProcessInfo {
            ProcessInfo {
                pid,
                name: name.to_string(),
                uid: 1000,
                state,
                argv: argv.iter().map(|arg| (*arg).to_string()).collect(),
            }
        }
    }

    impl ProcessInspector for FakeInspector {
        fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
            match pid {
                10 => Ok(Self::info(
                    pid,
                    "gpclient",
                    ProcessState::Running,
                    &["gpclient", "connect"],
                )),
                11 => Ok(Self::info(pid, "gpclient", ProcessState::Zombie, &[])),
                12 => Ok(Self::info(pid, "gpclient", ProcessState::Dead, &[])),
                13 => Ok(Self::info(pid, "gpclient", ProcessState::Stopped, &[])),
                14 => Ok(Self::info(
                    pid,
                    "gpservice",
                    ProcessState::Sleeping,
                    &["gpservice"],
                )),
                15 => Ok(Self::info(
                    pid,
                    "gpclient",
                    ProcessState::Running,
                    &["gpclient", "launch-gui"],
                )),
                16 => Err(ProcessError::NotFound { pid }),
                17 => Err(ProcessError::PermissionDenied {
                    pid: Some(pid),
                    path: std::path::PathBuf::from("/proc/17"),
                    detail: "denied".to_string(),
                }),
                _ => Err(ProcessError::Io {
                    pid: Some(pid),
                    path: std::path::PathBuf::from("/proc"),
                    detail: "io".to_string(),
                }),
            }
        }

        fn list_named(&self, _name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
            Ok(Vec::new())
        }

        fn current_uid(&self) -> u32 {
            1000
        }
    }

    #[test]
    fn platform_signal_wrappers_guard_targets_and_ignore_esrch() {
        let control = RecordingControl::default();

        assert!(!signal_pid(&control, 0, Signal::Term));
        assert!(!signal_pid(&control, 1, Signal::Kill));
        assert!(!signal_pid(&control, std::process::id(), Signal::Term));
        assert!(!signal_group(&control, 0, Signal::Term));
        assert!(!signal_group(&control, 1, Signal::Kill));
        assert!(control.pid_calls.lock().unwrap().is_empty());
        assert!(control.group_calls.lock().unwrap().is_empty());

        assert!(signal_pid(&control, 4242, Signal::Term));
        assert!(signal_group(&control, 4343, Signal::Kill));
        assert_eq!(
            *control.pid_calls.lock().unwrap(),
            vec![(4242, Signal::Term)]
        );
        assert_eq!(
            *control.group_calls.lock().unwrap(),
            vec![(4343, Signal::Kill)]
        );

        let esrch = RecordingControl {
            fail_esrch: true,
            ..Default::default()
        };
        assert!(signal_pid(&esrch, 4242, Signal::Term));
        assert!(signal_group(&esrch, 4343, Signal::Kill));

        assert!(!signal_pid(&DeniedControl, 4242, Signal::Term));
        assert!(!signal_group(&DeniedControl, 4343, Signal::Kill));
    }

    #[test]
    fn process_inspector_maps_states_errors_and_protected_processes() {
        let inspector = FakeInspector;

        assert_eq!(process_state(&inspector, 10), Some(ProcessState::Running));
        assert!(process_state(&inspector, 10).is_some_and(ProcessState::is_alive));
        assert_eq!(process_state(&inspector, 11), Some(ProcessState::Zombie));
        assert!(!process_state(&inspector, 11).is_some_and(ProcessState::is_alive));
        assert_eq!(process_state(&inspector, 12), Some(ProcessState::Dead));
        assert!(!process_state(&inspector, 12).is_some_and(ProcessState::is_alive));
        assert_eq!(process_state(&inspector, 13), Some(ProcessState::Stopped));
        assert!(process_state(&inspector, 13).is_some_and(ProcessState::is_alive));
        assert_eq!(process_state(&inspector, 16), None);
        assert_eq!(process_state(&inspector, 17), None);
        assert_eq!(process_state(&inspector, 99), None);

        assert_eq!(process_comm(&inspector, 10), "gpclient");
        assert_eq!(process_comm(&inspector, 16), "");
        assert!(protected_process(&inspector, 15, "gpclient"));
        assert!(protected_process(&inspector, 14, "gpservice"));
        assert!(!protected_process(&inspector, 10, "gpclient"));
        assert!(protected_process(&inspector, 1, "init"));
        assert!(protected_process(&inspector, std::process::id(), "gp-tui"));
    }

    #[test]
    fn child_guard_uses_injected_process_control() {
        use std::os::unix::process::CommandExt;

        let control = Arc::new(RecordingControl::default());
        let child = Command::new("sleep")
            .arg("0.15")
            .process_group(0)
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        let mut guard = ChildGuard::with_process_platform(
            managed_std_child(child, true),
            true,
            control.clone(),
            default_process_inspector(),
        );

        let report = guard.terminate_tracked().expect("termination report");

        assert!(report.status.is_some(), "child should exit naturally");
        let group_calls = control.group_calls.lock().unwrap().clone();
        let pid_calls = control.pid_calls.lock().unwrap().clone();
        assert_eq!(group_calls.first().copied(), Some((pid, Signal::Term)));
        assert_eq!(pid_calls.first().copied(), Some((pid, Signal::Term)));
        assert!(group_calls.contains(&(pid, Signal::Kill)));
    }

    #[test]
    fn connection_propagates_platform_adapters_to_owned_children() {
        use std::os::unix::process::CommandExt;

        let control = Arc::new(RecordingControl::default());
        let mut connection = Connection::with_process_platform(
            VpnState::Disconnected,
            control.clone(),
            default_process_inspector(),
        );
        let child = Command::new("sleep")
            .arg("0.15")
            .process_group(0)
            .spawn()
            .expect("spawn test child");
        let pid = child.id();
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));

        assert!(connection.cancel_connecting());
        assert_eq!(connection.state(), VpnState::Disconnected);
        let group_calls = control.group_calls.lock().unwrap().clone();
        let pid_calls = control.pid_calls.lock().unwrap().clone();
        assert_eq!(group_calls.first().copied(), Some((pid, Signal::Term)));
        assert_eq!(pid_calls.first().copied(), Some((pid, Signal::Term)));
    }

    // ---- Characterization tests: pin the cancel / stale-poll / protection
    // behaviour that fixed the phantom auto-connect loop.

    /// Spawns a grouped `sh` leader whose descendant moves to a new session
    /// and ignores TERM. Returns the leader and the descendant pid.
    fn spawn_stubborn_tree(tag: &str) -> (Child, u32) {
        use std::os::unix::process::CommandExt;
        let path = std::env::temp_dir().join(format!("gp-tui-char-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!(
            "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
            path.display()
        );
        let child = Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .expect("spawn tree");
        let descendant = wait_for_pid_file(&path);
        let _ = std::fs::remove_file(&path);
        (child, descendant)
    }

    fn assert_no_orphans(leader: u32, descendant: u32) {
        assert!(stopped(leader), "leader {leader} survived");
        assert!(
            stopped(descendant),
            "orphan descendant {descendant} survived"
        );
    }

    #[test]
    fn cancel_while_connecting_leaves_no_orphans_and_stale_polls_cannot_resurrect() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (child, descendant) = spawn_stubborn_tree("cancel");
        let leader = child.id();
        let tunnel = process_identity(&*default_process_inspector(), descendant)
            .expect("descendant identity");
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        assert_eq!(connection.state(), VpnState::Connecting);

        let report = connection.cancel_connecting_with_report().expect("report");
        assert!(report.survivors.is_empty());
        assert_no_orphans(leader, descendant);
        assert_eq!(connection.state(), VpnState::Disconnected);

        // The phantom auto-connect loop: a poll that still sees the dead
        // tunnel (or a gpclient process) must never re-adopt Connecting.
        for _ in 0..3 {
            connection.reconcile(VpnState::Connecting, true);
            assert_eq!(connection.state(), VpnState::Disconnected);
            assert_eq!(
                connection.reconcile_snapshot(VpnState::Connected, true, Some(tunnel)),
                ReconcileOutcome::Suppressed
            );
            assert_eq!(connection.state(), VpnState::Disconnected);
        }
        // A clean poll ends suppression; a genuinely new tunnel is adopted.
        connection.reconcile(VpnState::Disconnected, false);
        connection.reconcile(VpnState::Connected, false);
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn a_different_verified_tunnel_is_adopted_after_cancel() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (child, descendant) = spawn_stubborn_tree("other");
        let leader = child.id();
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        assert!(connection.cancel_connecting());
        assert_no_orphans(leader, descendant);

        let other = ProcessIdentity {
            pid: descendant,
            start_ticks: u64::MAX,
        };
        connection.reconcile_snapshot(VpnState::Connected, true, Some(other));
        assert_eq!(connection.state(), VpnState::Connected);
    }

    #[test]
    fn every_teardown_path_leaves_no_orphan_descendants() {
        // Drop.
        let (child, descendant) = spawn_stubborn_tree("drop");
        let leader = child.id();
        drop(ChildGuard::new_group(managed_std_child(child, true)));
        assert_no_orphans(leader, descendant);

        // disconnected().
        let (child, descendant) = spawn_stubborn_tree("disc");
        let leader = child.id();
        let mut connection = Connection::new(VpnState::Disconnected);
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        connection.disconnected();
        assert_no_orphans(leader, descendant);
        assert_eq!(connection.state(), VpnState::Disconnected);

        // reset().
        let (child, descendant) = spawn_stubborn_tree("reset");
        let leader = child.id();
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        connection.reset(VpnState::Disconnected);
        assert_no_orphans(leader, descendant);

        // terminate_child().
        let (child, descendant) = spawn_stubborn_tree("tchild");
        let leader = child.id();
        connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
        connection.terminate_child();
        assert_no_orphans(leader, descendant);
    }

    #[test]
    fn auth_cancel_keeps_phase_until_worker_confirms_then_suppresses_polls() {
        let mut connection = Connection::new(VpnState::Disconnected);
        let (epoch, control) = connection.begin_auth();
        control.register_child(4242);
        assert_eq!(connection.request_auth_cancel(true), Some(4242));
        assert_eq!(
            connection.auth_cancel_reason(),
            Some(AuthCancelReason::Timeout)
        );
        // Polls cannot complete or restart the authenticating phase.
        connection.reconcile(VpnState::Disconnected, true);
        assert_eq!(connection.state(), VpnState::WaitingBrowser);
        assert!(connection.is_authenticating(epoch));
        assert_eq!(connection.auth_cancelled(), Some(AuthCancelReason::Timeout));
        connection.reconcile(VpnState::Connecting, true);
        assert_eq!(connection.state(), VpnState::Disconnected);
    }

    /// Forwards to the real controller while recording every signal target.
    struct SpyControl {
        inner: Arc<dyn ProcessControl>,
        pids: std::sync::Mutex<Vec<u32>>,
        groups: std::sync::Mutex<Vec<u32>>,
    }

    impl ProcessControl for SpyControl {
        fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
            self.pids.lock().unwrap().push(pid);
            self.inner.signal_pid(pid, signal)
        }
        fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
            self.groups.lock().unwrap().push(pgid);
            self.inner.signal_group(pgid, signal)
        }
    }

    /// Real inspector, but reports chosen pids under a different name/argv.
    struct RenamingInspector {
        inner: Arc<dyn ProcessInspector>,
        renamed: Vec<(u32, String, Vec<String>)>,
    }

    impl ProcessInspector for RenamingInspector {
        fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
            let mut info = self.inner.inspect(pid)?;
            if let Some((_, name, argv)) = self.renamed.iter().find(|(p, _, _)| *p == pid) {
                info.name = name.clone();
                info.argv = argv.clone();
            }
            Ok(info)
        }
        fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
            self.inner.list_named(name)
        }
        fn current_uid(&self) -> u32 {
            self.inner.current_uid()
        }
        fn lineage(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
            self.inner.lineage(pid)
        }
        fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
            self.inner.list_lineage()
        }
    }

    #[test]
    fn protected_processes_in_the_tree_are_never_signalled() {
        for (name, argv) in [
            ("gpservice", vec!["gpservice"]),
            ("gpgui", vec!["gpgui"]),
            ("gpclient", vec!["gpclient", "launch-gui"]),
        ] {
            let (child, descendant) = spawn_stubborn_tree("protected");
            let leader = child.id();
            let inspector = Arc::new(RenamingInspector {
                inner: default_process_inspector(),
                renamed: vec![(
                    descendant,
                    name.to_string(),
                    argv.iter().map(|arg| (*arg).to_string()).collect(),
                )],
            });
            let control = Arc::new(SpyControl {
                inner: default_process_control(),
                pids: Default::default(),
                groups: Default::default(),
            });
            let mut guard = ChildGuard::with_process_platform(
                managed_std_child(child, true),
                true,
                control.clone(),
                inspector,
            );
            guard.refresh_tracked();
            let _ = guard.terminate_tracked();

            assert!(stopped(leader));
            assert!(
                !control.pids.lock().unwrap().contains(&descendant),
                "{name} was signalled by pid"
            );
            assert!(!control.groups.lock().unwrap().contains(&descendant));
            assert!(
                process_state(&*default_process_inspector(), descendant)
                    .is_some_and(ProcessState::is_alive),
                "protected {name} was killed"
            );
            // Test cleanup only.
            let _ = std::process::Command::new("kill")
                .args(["-9", &descendant.to_string()])
                .status();
            assert!(stopped(descendant));
        }
    }

    #[test]
    fn a_recycled_pid_in_the_tracked_set_is_never_signalled() {
        let mut bystander = sleeper();
        let bystander_pid = bystander.id();
        let real = process_identity(&*default_process_inspector(), bystander_pid)
            .expect("bystander identity");
        let (child, descendant) = spawn_stubborn_tree("recycle");
        let leader = child.id();
        let control = Arc::new(SpyControl {
            inner: default_process_control(),
            pids: Default::default(),
            groups: Default::default(),
        });
        let mut guard = ChildGuard::with_process_platform(
            managed_std_child(child, true),
            true,
            control.clone(),
            default_process_inspector(),
        );
        guard.tracked.push(ProcessIdentity {
            pid: bystander_pid,
            start_ticks: real.start_ticks.wrapping_add(1),
        });
        let report = guard.terminate_tracked().expect("report");

        assert_no_orphans(leader, descendant);
        assert!(report.survivors.is_empty());
        assert!(!control.pids.lock().unwrap().contains(&bystander_pid));
        assert!(!exited(bystander_pid) && bystander.try_wait().unwrap().is_none());
        let _ = bystander.kill();
        let _ = bystander.wait();
    }
}
