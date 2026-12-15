use crate::platform::{
    LinuxProcessControl, LinuxProcessInspector, ManagedChild, ProcessControl, ProcessInspector,
    ProcessLineage, ProcessState, Signal, SignalError,
};
use std::collections::HashSet;
use std::io;
use std::process::ExitStatus;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub(super) fn default_process_control() -> Arc<dyn ProcessControl> {
    static CONTROL: OnceLock<Arc<dyn ProcessControl>> = OnceLock::new();
    Arc::clone(CONTROL.get_or_init(|| Arc::new(LinuxProcessControl::new())))
}

pub(super) fn default_process_inspector() -> Arc<dyn ProcessInspector> {
    static INSPECTOR: OnceLock<Arc<dyn ProcessInspector>> = OnceLock::new();
    Arc::clone(INSPECTOR.get_or_init(|| Arc::new(LinuxProcessInspector::new())))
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
    pub(super) tracked: Vec<ProcessIdentity>,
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

    pub(super) fn with_platform_from(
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

    pub(super) fn refresh_tracked(&mut self) {
        if !self.grouped {
            return;
        }
        let Some(pid) = self.child.as_ref().map(|child| child.pid()) else {
            return;
        };
        self.refresh_tracked_for(pid);
    }

    pub(super) fn refresh_tracked_for(&mut self, leader_pid: u32) {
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

pub(super) fn reap_with_timeout(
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

pub(super) fn identity_alive(inspector: &dyn ProcessInspector, identity: ProcessIdentity) -> bool {
    let Some(current) = process_identity(inspector, identity.pid) else {
        return false;
    };
    current.start_ticks == identity.start_ticks
        && process_state(inspector, identity.pid).is_some_and(ProcessState::is_alive)
}

pub(super) fn merge_identities(
    target: &mut Vec<ProcessIdentity>,
    incoming: impl IntoIterator<Item = ProcessIdentity>,
) {
    for identity in incoming {
        if !target.contains(&identity) {
            target.push(identity);
        }
    }
}

pub(super) fn discover_tree(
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

pub(super) fn select_tree_identities(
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

pub(super) fn process_comm(inspector: &dyn ProcessInspector, pid: u32) -> String {
    inspector
        .inspect(pid)
        .map(|info| info.name)
        .unwrap_or_default()
}

pub(super) fn protected_process(inspector: &dyn ProcessInspector, pid: u32, comm: &str) -> bool {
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

pub(super) fn signal_succeeded(result: Result<(), SignalError>) -> bool {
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

pub(super) fn signal_pid(control: &dyn ProcessControl, pid: u32, signal: Signal) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    signal_succeeded(control.signal_pid(pid, signal))
}

pub(super) fn signal_group(control: &dyn ProcessControl, pgid: u32, signal: Signal) -> bool {
    if pgid <= 1 {
        return false;
    }
    signal_succeeded(control.signal_group(pgid, signal))
}

/// Process state from the platform inspector. Any inspection error is treated
/// as an unknown/missing process, matching the previous procfs read behavior.
pub(super) fn process_state(inspector: &dyn ProcessInspector, pid: u32) -> Option<ProcessState> {
    inspector.inspect(pid).ok().map(|info| info.state)
}

/// Wraps a test-spawned `std::process::Child` as the platform child type.
#[cfg(test)]
pub(crate) fn managed_std_child(
    child: std::process::Child,
    grouped: bool,
) -> Box<dyn ManagedChild> {
    Box::new(crate::platform::LinuxChild::from_std_child(child, grouped))
}
