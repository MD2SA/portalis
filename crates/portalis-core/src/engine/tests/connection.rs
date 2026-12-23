use super::*;

#[test]
fn free_disconnect_success_queues_disconnected() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(events.contains(&EngineEvent::Log("gpclient: disconnected".to_string())));
}

#[test]
fn official_connect_and_disconnect_results_queue_semantic_events() {
    let mut engine = test_engine(Backend::Official);
    let epoch = engine.connection.begin_official_connect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::OfficialConnect(
        epoch,
        Ok(vec!["connected".to_string()]),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(events.contains(&EngineEvent::Log("connected".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Connected)));
    assert!(events.contains(&EngineEvent::Connected));

    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::OfficialDisconnect(
        epoch,
        Ok(vec!["disconnected".to_string()]),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events.contains(&EngineEvent::Log("disconnected".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
}

#[test]
fn official_connect_and_disconnect_run_through_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Official);
    official.set_connect_result(Ok(vec!["fake connected".to_string()]));
    official.set_disconnect_result(Ok(vec!["fake disconnected".to_string()]));

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::AuthStarted));
    assert!(events.contains(&EngineEvent::Log("fake connected".to_string())));
    assert_eq!(engine.snapshot().state, VpnState::Connected);

    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);

    assert_eq!(
        official.calls(),
        vec![
            FakeCall::Connect {
                portal: "vpn.example.com".to_string(),
                username: "alice".to_string(),
            },
            FakeCall::Disconnect,
        ]
    );
    assert!(gpclient.calls().is_empty());
}

#[test]
fn official_connect_warns_about_unsupported_profile_options() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    official.set_connect_result(Ok(Vec::new()));
    let mut config = engine.config.clone();
    config.set_options(crate::config::ConnectionOptions {
        hip: true,
        mtu: Some(1300),
        ..Default::default()
    });
    engine.config = config;

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Log(
        "warning: not supported by the official backend, ignored: HIP report, MTU".to_string()
    )));
}

#[test]
fn gpclient_auth_failure_and_disconnect_use_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    gpclient.set_gpclient_disconnect_result(Ok(()));

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    assert!(events.contains(&EngineEvent::Log(
        "> fake-gpauth gw.example.com".to_string()
    )));
    assert!(events.contains(&EngineEvent::Error(Failure::unknown("no browser"))));

    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });

    let calls = gpclient.calls();
    assert!(calls.contains(&FakeCall::GpclientAuth {
        host: "gw.example.com".to_string(),
    }));
    assert!(calls.contains(&FakeCall::GpclientDisconnect));
    assert!(official.calls().is_empty());
}

#[test]
fn poll_for_a_stopped_tunnel_escalates_to_explicit_error() {
    let mut engine = test_engine(Backend::Gpclient);
    let identity = ProcessIdentity {
        pid: 4242,
        start_ticks: 99,
    };
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    engine.take_events();

    engine.connection.suppress_stale_polls();
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    let epoch = engine.connection.operation_epoch();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    engine.take_events();

    for _ in 0..3 {
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    }
    engine.take_events();

    engine
        .connection
        .backdate_stop_suppression(Duration::from_secs(11));
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert!(failure
        .summary
        .starts_with("Gpclient process 4242 is still running after stop."));
    assert_eq!(failure.detail, None);
    let events = engine.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Error(failure) if failure.technical_text().contains("4242")
    )));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Error)));

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    assert!(engine.take_events().is_empty());

    let other = ProcessIdentity {
        pid: 4243,
        start_ticks: 100,
    };
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(other)));
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
}

#[test]
fn failed_poll_derived_disconnect_stays_error_without_bouncing() {
    let mut engine = test_engine(Backend::Gpclient);
    let identity = ProcessIdentity {
        pid: 5151,
        start_ticks: 12,
    };
    engine.take_events();
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    engine.take_events();

    engine.connection.suppress_stale_polls();
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    let epoch = engine.connection.operation_epoch();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed(
            "gpclient process 5151 is running without a valid lock file",
        )),
    ));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert!(failure
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("without a valid lock file")));
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    assert!(engine.take_events().is_empty());
}

#[test]
fn disconnect_failures_use_a_disconnect_summary_unless_a_specific_kind_applies() {
    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed("socket closed")),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert_eq!(failure.detail.as_deref(), Some("socket closed"));

    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::OfficialDisconnect(
        epoch,
        Err(BackendError::failed("cli failed")),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert_eq!(failure.detail.as_deref(), Some("cli failed"));

    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::timeout(
            "gpclient disconnect timed out after 30s",
        )),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ClientNotResponding);
    assert_eq!(
        failure.summary,
        "The VPN client is not responding. Try again or restart the computer."
    );
}

#[test]
fn exited_gpclient_is_classified_from_its_log_tail() {
    fn reap_with_log(log: &str, path: &str) -> (Failure, Vec<EngineEvent>) {
        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_gpclient_log_path(Some(std::path::PathBuf::from(path)));
        gpclient.set_gpclient_log_tail(Ok(vec![log.to_string()]));
        let child = spawn_child(SpawnSpec::new("sh").args(["-c", "exit 1"]));
        engine.connection.reset(VpnState::Connecting);
        engine
            .connection
            .start_gpclient(ChildGuard::new_group(child));
        engine.sync_state();
        engine.events.clear();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            engine.reap_child();
            if let Some(failure) = engine.snapshot().error.clone() {
                return (failure, engine.take_events());
            }
            assert!(Instant::now() < deadline, "child did not exit in time");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let (failure, events) = reap_with_log(
        "Invalid username or password",
        "/tmp/portalis-gpclient-test.log",
    );
    assert_eq!(failure.kind, FailureKind::WrongCredentials);
    assert_eq!(
        failure.summary,
        "Wrong username or password. Check both and try again."
    );
    let detail = failure.detail.as_deref().unwrap();
    assert!(detail.contains("gpclient exited with"));
    assert!(detail.contains("/tmp/portalis-gpclient-test.log"));
    assert!(
        events.contains(&EngineEvent::Error(failure.clone())),
        "{events:?}"
    );

    let (failure, _) = reap_with_log(
        "Could not resolve host: vpn.example.com",
        "/tmp/portalis-gpclient-test.log",
    );
    assert_eq!(failure.kind, FailureKind::ServerUnavailable);
    assert_eq!(
        failure.summary,
        "Could not reach the VPN server. Check the server address and your network."
    );
}

#[test]
fn disconnect_without_a_backend_is_not_a_user_stop() {
    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::None);
    engine.take_events();
    engine.disconnect();
    let events = engine.take_events();
    assert!(!events.contains(&EngineEvent::UserStop));
    assert!(!events.contains(&EngineEvent::StateChanged(VpnState::Disconnecting)));
}

#[test]
fn disconnect_without_confirmation_reaches_disconnected_after_deadline() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_snapshot(client_snapshot("Connected", None));
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    engine.take_events();

    gpclient.set_gpclient_disconnect_result(Ok(()));
    engine.disconnect();
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    let epoch = engine.connection.operation_epoch();

    engine
        .connection
        .backdate_disconnect(DISCONNECT_TIMEOUT + Duration::from_millis(1));
    engine.check_disconnect_timeout();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);
    assert_ne!(engine.connection.operation_epoch(), epoch);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

#[test]
fn blocking_backend_disconnect_does_not_freeze_the_timeout() {
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let gpclient = Arc::new(BlockingDisconnectBackend {
        snapshot: Mutex::new(client_snapshot("Connected", None)),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let official = Arc::new(FakeBackend::new(Backend::Official).with_installed(false));
    let mut engine =
        Engine::with_backends(config_with("gpclient"), BackendSet::new(official, gpclient));
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    let started = Instant::now();
    engine.disconnect();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);

    let deadline = Instant::now() + Duration::from_secs(1);
    while !entered.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(entered.load(Ordering::SeqCst));

    engine
        .connection
        .backdate_disconnect(DISCONNECT_TIMEOUT + Duration::from_millis(1));
    engine.check_disconnect_timeout();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);

    {
        let (lock, ready) = &*release;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        ready.notify_all();
    }
}

#[test]
fn stop_for_quit_stops_helper_child_without_backend_disconnect() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let stops = start_stop_controlled_child(&mut engine, &gpclient);

    engine.stop_for_quit();
    engine.stop_for_quit();

    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(!gpclient.calls().iter().any(|call| matches!(
        call,
        FakeCall::GpclientDisconnect | FakeCall::DisconnectDetached
    )));
    assert!(official.calls().is_empty());
}

#[test]
fn stop_for_quit_cancels_active_authentication() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let (_epoch, control) = engine.connection.begin_auth();
    // u32::MAX is rejected by the signal guard, so this only checks the control state.
    assert!(!control.register_child(u32::MAX));
    engine.sync_state();
    engine.take_events();

    engine.stop_for_quit();
    engine.stop_for_quit();

    assert!(control.is_cancelled());
    assert_eq!(control.pid(), 0);
    assert!(gpclient.calls().contains(&FakeCall::DisconnectDetached));
}

#[test]
fn stop_for_quit_spawns_detached_disconnect_without_the_helper() {
    for backend in [Backend::Gpclient, Backend::Official] {
        let (mut engine, official, gpclient) = test_engine_with_fakes(backend);
        official.set_disconnect_detached_result(Ok(()));
        gpclient.set_disconnect_detached_result(Ok(()));

        engine.stop_for_quit();

        let called = if backend == Backend::Gpclient {
            gpclient.calls().contains(&FakeCall::DisconnectDetached)
                && !official.calls().contains(&FakeCall::DisconnectDetached)
        } else {
            official.calls().contains(&FakeCall::DisconnectDetached)
                && !gpclient.calls().contains(&FakeCall::DisconnectDetached)
        };
        assert!(called, "{backend:?}");
        assert!(!gpclient.calls().contains(&FakeCall::GpclientDisconnect));
        assert!(!gpclient.calls().contains(&FakeCall::Disconnect));
        assert!(!official.calls().contains(&FakeCall::Disconnect));
    }
}

#[test]
fn quit_stop_handle_does_not_wait_for_the_engine() {
    let (engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_disconnect_detached_result(Ok(()));
    let handle = engine.quit_stop_handle();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = release_rx.recv();
        drop(engine);
    });

    let started = Instant::now();
    handle.stop();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(gpclient.calls().contains(&FakeCall::DisconnectDetached));

    release_tx.send(()).expect("release engine thread");
    worker.join().expect("engine thread");
}
