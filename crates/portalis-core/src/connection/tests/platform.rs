use super::*;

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
    let control = Arc::new(RecordingControl {
        inner: Some(linux_platform().0),
        ..Default::default()
    });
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
    let control = Arc::new(RecordingControl {
        inner: Some(linux_platform().0),
        ..Default::default()
    });
    let mut connection = Connection::with_process_platform(
        VpnState::Disconnected,
        control.clone(),
        linux_platform().1,
    );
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

    for _ in 0..3 {
        connection.reconcile(VpnState::Connecting, true);
        assert_eq!(connection.state(), VpnState::Disconnected);
        assert_eq!(
            connection.reconcile_snapshot(VpnState::Connected, true, Some(tunnel)),
            ReconcileOutcome::Suppressed
        );
        assert_eq!(connection.state(), VpnState::Disconnected);
    }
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
    let (child, descendant) = spawn_stubborn_tree("drop");
    let leader = child.id();
    drop(ChildGuard::new_group(managed_std_child(child, true)));
    assert_no_orphans(leader, descendant);

    let (child, descendant) = spawn_stubborn_tree("disc");
    let leader = child.id();
    let mut connection = Connection::new(VpnState::Disconnected);
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    connection.disconnected();
    assert_no_orphans(leader, descendant);
    assert_eq!(connection.state(), VpnState::Disconnected);

    let (child, descendant) = spawn_stubborn_tree("reset");
    let leader = child.id();
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    connection.reset(VpnState::Disconnected);
    assert_no_orphans(leader, descendant);

    let (child, descendant) = spawn_stubborn_tree("tchild");
    let leader = child.id();
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    connection.terminate_child();
    assert_no_orphans(leader, descendant);
}

#[test]
fn force_disconnect_stops_the_tracked_child_without_blocking() {
    let mut connection = Connection::new(VpnState::Disconnected);
    let child = sleeper();
    let pid = child.id();
    connection.start_gpclient(ChildGuard::new(managed_std_child(child, false)));
    connection.begin_disconnect();

    let started = Instant::now();
    connection.force_disconnected();

    assert!(started.elapsed() < Duration::from_millis(200));
    assert_eq!(connection.state(), VpnState::Disconnected);
    assert!(!connection.has_child());
    let mut gone = false;
    for _ in 0..200 {
        if exited(pid) {
            gone = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "force-stopped child is still running");
}
