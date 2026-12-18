use super::child_guard::{
    discover_tree, identity_alive, linux_platform, process_comm, process_state, protected_process,
    signal_group, signal_pid,
};
use super::*;
use crate::platform::{
    ProcessControl, ProcessInspector, ProcessLineage, ProcessState, Signal, SignalError,
};
use crate::platform::{ProcessError, ProcessInfo};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Arc;
use std::thread;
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
    let inspector = crate::backend::test_support::FakeProcessInspector::new(1000).with_scan_error(
        ProcessError::Unsupported {
            detail: "none".to_string(),
        },
    );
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
fn cancel_sudo_clears_pending_cookie_and_take_moves_it() {
    let mut connection = Connection::new(VpnState::Disconnected);
    connection.begin_waiting_sudo(SudoAction::Connect, Some("cookie".to_string()));
    let mut request = connection.take_sudo_request().expect("sudo request");
    assert_eq!(request.cookie.take().as_deref(), Some("cookie"));
    assert!(connection.take_sudo_request().is_none());

    connection.begin_waiting_sudo(SudoAction::Disconnect, Some("pending".to_string()));
    assert_eq!(connection.cancel_sudo(), Some(SudoAction::Disconnect));
    assert!(connection.take_sudo_request().is_none());
    assert_eq!(connection.state(), VpnState::Connected);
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

    let path = std::env::temp_dir().join(format!("portalis-group-member-{}", std::process::id()));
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

    let path = std::env::temp_dir().join(format!("portalis-reap-member-{}", std::process::id()));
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

    assert!(connection.cancel_connecting().is_some());

    assert_eq!(connection.state(), VpnState::Disconnected);
    assert!(!connection.has_child());
    assert!(exited(pid));
    assert_ne!(connection.epoch(), epoch);
    // A repeated cancel is a no-op and cannot resurrect the state.
    assert!(connection.cancel_connecting().is_none());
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
    assert!(connection.cancel_connecting().is_some());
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

    assert!(connection.cancel_connecting().is_none());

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
    let inspector = linux_platform().1;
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

    let path = std::env::temp_dir().join(format!(
        "portalis-session-descendant-{}",
        std::process::id()
    ));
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
    let lineage = linux_platform()
        .1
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
    let report = guard.terminate().expect("termination report");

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
        process_state(&*linux_platform().1, bystander_pid).is_some_and(ProcessState::is_alive),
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
        std::env::temp_dir().join(format!("portalis-orphan-descendant-{}", std::process::id()));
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
    let report = guard.terminate().expect("termination report");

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
    let identity = process_identity(&*linux_platform().1, child.id()).expect("child identity");
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    let report = connection.cancel_connecting().expect("owned cancel report");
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
    let identity = process_identity(&*linux_platform().1, child.id()).expect("child identity");
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    assert!(connection.cancel_connecting().is_some());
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
    /// When set, each recorded call is also forwarded to this control so a
    /// real child is actually signalled and can be reaped. `None` keeps the
    /// record-only behaviour used by the signal-wrapper unit test.
    inner: Option<Arc<dyn ProcessControl>>,
}

impl ProcessControl for RecordingControl {
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
        self.pid_calls.lock().unwrap().push((pid, signal));
        if self.fail_esrch {
            return Err(SignalError::Io {
                target: pid,
                raw_os_error: Some(libc::ESRCH),
                detail: "gone".to_string(),
            });
        }
        match &self.inner {
            Some(inner) => inner.signal_pid(pid, signal),
            None => Ok(()),
        }
    }

    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
        self.group_calls.lock().unwrap().push((pgid, signal));
        if self.fail_esrch {
            return Err(SignalError::Io {
                target: pgid,
                raw_os_error: Some(libc::ESRCH),
                detail: "gone".to_string(),
            });
        }
        match &self.inner {
            Some(inner) => inner.signal_group(pgid, signal),
            None => Ok(()),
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

    signal_pid(&control, 0, Signal::Term);
    signal_pid(&control, 1, Signal::Kill);
    signal_pid(&control, std::process::id(), Signal::Term);
    signal_group(&control, 0, Signal::Term);
    signal_group(&control, 1, Signal::Kill);
    assert!(control.pid_calls.lock().unwrap().is_empty());
    assert!(control.group_calls.lock().unwrap().is_empty());

    signal_pid(&control, 4242, Signal::Term);
    signal_group(&control, 4343, Signal::Kill);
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
    signal_pid(&esrch, 4242, Signal::Term);
    signal_group(&esrch, 4343, Signal::Kill);

    signal_pid(&DeniedControl, 4242, Signal::Term);
    signal_group(&DeniedControl, 4343, Signal::Kill);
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
    assert!(protected_process(
        &inspector,
        std::process::id(),
        "portalis"
    ));
}

#[test]
fn child_guard_uses_injected_process_control() {
    // Forward recorded signals to the real control so the child is actually
    // terminated and reaped; a record-only control never kills the child, so
    // `report.status` would depend on the child exiting on its own.
    let control = Arc::new(RecordingControl {
        inner: Some(linux_platform().0),
        ..Default::default()
    });
    // A long-lived child guarantees it is still alive when `terminate` sends
    // the initial TERM; a short-lived child (e.g. `sleep 0.15`) can exit
    // first, which legitimately skips the per-pid TERM and drops the record.
    let child = grouped_sleeper();
    let pid = child.id();
    let mut guard = ChildGuard::with_process_platform(
        managed_std_child(child, true),
        true,
        control.clone(),
        linux_platform().1,
    );

    let report = guard.terminate().expect("termination report");

    assert!(report.status.is_some(), "terminated child should be reaped");
    let group_calls = control.group_calls.lock().unwrap().clone();
    let pid_calls = control.pid_calls.lock().unwrap().clone();
    assert_eq!(group_calls.first().copied(), Some((pid, Signal::Term)));
    assert_eq!(pid_calls.first().copied(), Some((pid, Signal::Term)));
    assert!(group_calls.contains(&(pid, Signal::Kill)));
}

#[test]
fn connection_propagates_platform_adapters_to_owned_children() {
    // Forward recorded signals to the real control so the child is actually
    // terminated and reaped; a record-only control never kills the child.
    let control = Arc::new(RecordingControl {
        inner: Some(linux_platform().0),
        ..Default::default()
    });
    let mut connection = Connection::with_process_platform(
        VpnState::Disconnected,
        control.clone(),
        linux_platform().1,
    );
    // A long-lived child guarantees it is still alive when `terminate` sends
    // the initial TERM; a short-lived child (e.g. `sleep 0.15`) can exit
    // first, which legitimately skips the per-pid TERM and drops the record.
    let child = grouped_sleeper();
    let pid = child.id();
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));

    assert!(connection.cancel_connecting().is_some());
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
    let path = std::env::temp_dir().join(format!("portalis-char-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "setsid sh -c 'echo $$ > {}; trap \"\" TERM; exec sleep 30' & wait",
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
    let tunnel = process_identity(&*linux_platform().1, descendant).expect("descendant identity");
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    assert_eq!(connection.state(), VpnState::Connecting);

    let report = connection.cancel_connecting().expect("report");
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
    assert!(connection.cancel_connecting().is_some());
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
        ("gpgui-helper", vec!["gpgui-helper"]),
        ("gpclient", vec!["gpclient", "launch-gui"]),
    ] {
        let (child, descendant) = spawn_stubborn_tree("protected");
        let leader = child.id();
        let inspector = Arc::new(RenamingInspector {
            inner: linux_platform().1,
            renamed: vec![(
                descendant,
                name.to_string(),
                argv.iter().map(|arg| (*arg).to_string()).collect(),
            )],
        });
        let control = Arc::new(SpyControl {
            inner: linux_platform().0,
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
        let _ = guard.terminate();

        assert!(stopped(leader));
        assert!(
            !control.pids.lock().unwrap().contains(&descendant),
            "{name} was signalled by pid"
        );
        assert!(!control.groups.lock().unwrap().contains(&descendant));
        assert!(
            process_state(&*linux_platform().1, descendant).is_some_and(ProcessState::is_alive),
            "protected {name} was killed"
        );
        // Test cleanup only.
        // SAFETY: plain kill(2) on a pid this test spawned.
        unsafe { libc::kill(descendant as libc::pid_t, libc::SIGKILL) };
        assert!(stopped(descendant));
    }
}

#[test]
fn a_recycled_pid_in_the_tracked_set_is_never_signalled() {
    let mut bystander = sleeper();
    let bystander_pid = bystander.id();
    let real = process_identity(&*linux_platform().1, bystander_pid).expect("bystander identity");
    let (child, descendant) = spawn_stubborn_tree("recycle");
    let leader = child.id();
    let control = Arc::new(SpyControl {
        inner: linux_platform().0,
        pids: Default::default(),
        groups: Default::default(),
    });
    let mut guard = ChildGuard::with_process_platform(
        managed_std_child(child, true),
        true,
        control.clone(),
        linux_platform().1,
    );
    guard.tracked.push(ProcessIdentity {
        pid: bystander_pid,
        start_ticks: real.start_ticks.wrapping_add(1),
    });
    let report = guard.terminate().expect("report");

    assert_no_orphans(leader, descendant);
    assert!(report.survivors.is_empty());
    assert!(!control.pids.lock().unwrap().contains(&bystander_pid));
    assert!(!exited(bystander_pid) && bystander.try_wait().unwrap().is_none());
    let _ = bystander.kill();
    let _ = bystander.wait();
}
