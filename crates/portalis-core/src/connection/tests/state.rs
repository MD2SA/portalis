use super::*;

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
fn immediate_auth_cancel_signals_the_registered_child_once() {
    let recording = Arc::new(RecordingControl::default());
    let process_control: Arc<dyn ProcessControl> = recording.clone();
    let control = AuthControl::with_process_control(process_control);
    assert!(!control.register_child(4321));

    assert_eq!(control.cancel_now(), Some(4321));
    assert!(control.is_cancelled());
    assert_eq!(control.pid(), 0);
    assert_eq!(
        *recording.pid_calls.lock().unwrap(),
        vec![(4321, Signal::Term)]
    );

    assert_eq!(control.cancel_now(), None);
    assert_eq!(recording.pid_calls.lock().unwrap().len(), 1);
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
    assert_eq!(connection.operation_epoch(), epoch);
    assert!(connection.is_current_operation(epoch));

    let connected_generation = connection.epoch();
    connection.failed();
    assert_ne!(connection.epoch(), connected_generation);
    assert_eq!(connection.operation_epoch(), epoch);
}
