use super::*;

#[test]
fn cancelling_a_snapshot_only_browser_phase_is_immediate() {
    let mut engine = test_engine(Backend::Official);
    engine.connection.reset(VpnState::WaitingBrowser);
    engine.snapshot.state = VpnState::WaitingBrowser;
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
}

#[test]
fn stalled_auth_cancellation_times_out_and_ignores_the_late_worker() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();
    assert!(engine.snapshot().auth_cancelling);
    engine
        .connection
        .backdate_auth_cancel(AUTH_CANCEL_TIMEOUT + Duration::from_millis(50));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.pending_connect_target.is_none());
    assert!(events.contains(&EngineEvent::Log(
        "Cancellation timed out, connection reset".to_string()
    )));
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Err(BackendError::Cancelled),
    ));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
}

#[test]
fn cancelling_auth_sets_the_snapshot_flag_until_the_worker_confirms() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();
    assert!(!engine.snapshot().auth_cancelling);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log(
        "Cancelling authentication...".to_string()
    )));
    assert!(events.contains(&EngineEvent::UserStop));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::StateChanged(_))));

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert!(engine.snapshot().auth_cancelling);
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

    engine.replace_config(config_with("gpclient"));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.snapshot().auth_cancelling);

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Err(BackendError::Cancelled),
    ));

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.pending_connect_target.is_none());
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
}

#[test]
fn cancelling_connecting_terminates_the_owned_child_without_poll_resurrection() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    engine.pending_connect_target = Some(target);
    engine.sudo_inflight = Some(7);
    let child = sleeper();
    let pid = child.pid();
    engine.connection.start_gpclient(ChildGuard::new(child));
    engine.sync_state();
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(engine.snapshot().has_child);
    assert!(!engine.snapshot().auth_cancelling);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(!engine.snapshot().has_child);
    assert!(!engine.connection.has_child());
    assert!(stopped_process(pid));
    assert!(engine.pending_connect_target.is_none());
    assert!(engine.sudo_inflight.is_none());
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

#[test]
fn cancelling_poll_derived_connecting_without_backend_clears_state() {
    let mut engine = test_engine(Backend::None);
    engine.connection.reconcile(VpnState::Connecting, false);
    engine.sync_state();
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(!engine.snapshot().has_child);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

#[test]
fn cancel_while_already_disconnecting_is_a_no_op() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.take_events().is_empty());
}

#[test]
fn cancelling_owned_connecting_kills_a_new_session_descendant() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let pid_file = std::env::temp_dir().join(format!(
        "portalis-engine-session-descendant-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&pid_file);
    let script = format!(
        "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
        pid_file.display()
    );
    let child = spawn_child(
        SpawnSpec::new("sh")
            .args(["-c", &script])
            .process_group(true),
    );
    let leader = child.pid();
    let descendant = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                break pid;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(child)));
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    engine.pending_connect_target = Some(target);
    engine.start_gpclient("cookie".to_string());
    assert!(gpclient.calls().contains(&FakeCall::GpclientStart {
        host: "gw.example.com".to_string(),
    }));
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(engine.snapshot().has_child);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);
    assert!(stopped_process(leader));
    assert!(stopped_process(descendant));
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    let _ = std::fs::remove_file(&pid_file);
}

#[test]
fn cancelling_an_auto_reconnect_sign_in_stops_the_cycle() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    official.set_connect_result(Err(BackendError::Cancelled));
    drop_tunnel(&mut engine);

    engine.check_reconnect(Instant::now() + Duration::from_secs(6));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    engine.cancel_auth();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Disconnected))
    });

    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    assert!(!engine.lifecycle.armed);
}

#[test]
fn turning_auto_reconnect_off_drops_a_pending_attempt() {
    let (mut engine, _official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    drop_tunnel(&mut engine);
    assert!(engine.snapshot().reconnect.is_some());

    let config = config_with("official");
    engine.replace_config(config);

    assert!(engine.snapshot().reconnect.is_none());
}

#[test]
fn user_cancel_drops_a_pending_reconnect() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    drop_tunnel(&mut engine);
    assert!(engine.snapshot().reconnect.is_some());

    engine.cancel_auth();
    let events = engine.take_events();

    assert!(events.contains(&EngineEvent::ReconnectCancelled));
    assert!(engine.snapshot().reconnect.is_none());
    engine.check_reconnect(Instant::now() + Duration::from_secs(120));
    assert!(official.calls().is_empty());
}
