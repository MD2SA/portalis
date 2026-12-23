use super::*;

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

    connection.reconcile(VpnState::Connecting, true);
    assert_eq!(connection.state(), VpnState::Disconnected);
    connection.reconcile(VpnState::Connected, true);
    assert_eq!(connection.state(), VpnState::Disconnected);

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
    connection.reconcile(VpnState::Disconnected, true);
    assert_eq!(connection.state(), VpnState::WaitingBrowser);
    assert!(connection.is_authenticating(epoch));
    assert_eq!(connection.auth_cancelled(), Some(AuthCancelReason::Timeout));
    connection.reconcile(VpnState::Connecting, true);
    assert_eq!(connection.state(), VpnState::Disconnected);
}
