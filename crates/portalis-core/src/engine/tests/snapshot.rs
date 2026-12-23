use super::*;

#[test]
fn maps_client_snapshot_and_config() {
    let config = config_with("gpclient");
    let mapped =
        EngineSnapshot::from_client_snapshot(&config, BackendPreference::Gpclient, &snapshot());

    assert_eq!(mapped.state, VpnState::Connected);
    assert_eq!(mapped.backend_label, "gpclient (openconnect)");
    assert_eq!(mapped.preference, BackendPreference::Gpclient);
    assert!(mapped.installed);
    assert_eq!(mapped.active_profile, "work");
    assert_eq!(mapped.portal, "vpn.example.com");
    assert_eq!(mapped.mode, ConnectMode::Gateway);
    assert_eq!(mapped.gateway, "gw.example.com");
    assert_eq!(mapped.client_os, ClientOs::Windows);
    assert_eq!(mapped.username, "alice");
    assert_eq!(mapped.details.ip, "10.0.0.5");
    assert_eq!(mapped.details.gateway, "gw.example.com");
    assert_eq!(mapped.details.gateway_ip, "203.0.113.9");
    assert_eq!(mapped.details.protocol, "ESP");
    assert_eq!(mapped.details.uptime, "01:02:03");
    assert!(mapped.gpa_active);
    assert_eq!(mapped.error, None);
    assert!(!mapped.auth_cancelling);
}

#[test]
fn maps_missing_backend_and_error_text() {
    let config = config_with("auto");
    let mut client_snapshot = snapshot();
    client_snapshot.backend = Backend::None;
    client_snapshot.installed = false;
    client_snapshot.status = "Not installed".to_string();
    client_snapshot.gpa_active = false;
    client_snapshot.error = Some(Failure::unknown("no usable backend"));

    let mapped =
        EngineSnapshot::from_client_snapshot(&config, BackendPreference::Auto, &client_snapshot);

    assert_eq!(mapped.state, VpnState::NoBackend);
    assert_eq!(mapped.backend_label, "none");
    assert!(!mapped.installed);
    assert_eq!(
        mapped.error.as_ref().map(Failure::technical_text),
        Some("no usable backend")
    );
}

#[test]
fn config_only_snapshot_depends_on_detected_backend() {
    let config = config_with("official");

    let missing = EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::None);
    assert_eq!(missing.state, VpnState::NoBackend);
    assert!(!missing.installed);
    assert_eq!(missing.backend_label, "none");
    assert_eq!(missing.active_profile, "work");
    assert_eq!(missing.mode, ConnectMode::Gateway);

    let detected =
        EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::Official);
    assert_eq!(detected.state, VpnState::Unknown);
    assert!(detected.installed);
    assert_eq!(detected.backend_label, "official globalprotect CLI");
}

#[test]
fn engine_exposes_and_replaces_config_without_commands() {
    let mut engine = test_engine(Backend::Gpclient);
    assert_eq!(engine.preference(), BackendPreference::Gpclient);
    assert_eq!(engine.snapshot().active_profile, "work");
    assert_eq!(engine.snapshot().portal, "vpn.example.com");
    assert_eq!(engine.snapshot().mode, ConnectMode::Gateway);
    assert_eq!(engine.snapshot().gateway, "gw.example.com");
    assert_eq!(engine.snapshot().client_os, ClientOs::Windows);
    assert_eq!(engine.snapshot().username, "alice");
    assert_eq!(engine.snapshot().preference, BackendPreference::Gpclient);
    assert_eq!(engine.config().active_profile().unwrap().name, "work");

    let mut next = Config::default();
    next.add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    next.set_mode(ConnectMode::Portal);
    next.set_client_os(ClientOs::Linux);
    next.set_username("bob".to_string());
    next.set_backend("auto".to_string());

    engine.replace_config(next);

    let snapshot = engine.snapshot();
    assert_eq!(engine.preference(), BackendPreference::Auto);
    assert_eq!(engine.config().active_profile().unwrap().name, "home");
    assert_eq!(snapshot.active_profile, "home");
    assert_eq!(snapshot.portal, "home.example.com");
    assert_eq!(snapshot.mode, ConnectMode::Portal);
    assert_eq!(snapshot.gateway, "");
    assert_eq!(snapshot.client_os, ClientOs::Linux);
    assert_eq!(snapshot.username, "bob");
    assert_eq!(snapshot.preference, BackendPreference::Auto);
    assert!(!snapshot.auth_cancelling);
}

#[test]
fn sudo_purpose_maps_disconnect_and_quit_to_the_gui_actions() {
    assert_eq!(SudoPurpose::from(SudoAction::Connect), SudoPurpose::Connect);
    assert_eq!(
        SudoPurpose::from(SudoAction::Disconnect),
        SudoPurpose::Disconnect
    );
    assert_eq!(SudoPurpose::from(SudoAction::Quit), SudoPurpose::Disconnect);
    assert_eq!(SudoPurpose::Connect.label(), "connect");
    assert_eq!(SudoPurpose::Disconnect.label(), "disconnect");
}

#[test]
fn state_changes_queue_semantic_events() {
    let mut engine = test_engine(Backend::Gpclient);

    engine.connection.begin_auth();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![EngineEvent::StateChanged(VpnState::WaitingBrowser)]
    );

    engine.connection.connected();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::StateChanged(VpnState::Connected),
            EngineEvent::Connected,
        ]
    );

    engine.connection.begin_disconnect();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![EngineEvent::StateChanged(VpnState::Disconnecting)]
    );

    engine.connection.disconnected();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::StateChanged(VpnState::Disconnected),
            EngineEvent::Disconnected,
        ]
    );
}

#[test]
fn take_events_drains_and_splits_log_lines() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.push_log("first\nsecond");
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::Log("first".to_string()),
            EngineEvent::Log("second".to_string()),
        ]
    );
    assert!(engine.take_events().is_empty());
}

#[test]
fn replacing_config_while_connected_keeps_the_connection_state() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    engine.replace_config(config_with("official"));

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert_eq!(engine.snapshot().active_profile, "work");
}

#[test]
fn replacing_config_never_starts_a_connection() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.take_events();

    engine.replace_config(config_with("gpclient"));

    let events = engine.take_events();
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::AuthStarted | EngineEvent::Connected)));
    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    let events = engine.take_events();
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::AuthStarted)));
    assert!(!engine.snapshot().auth_cancelling);
}

#[test]
fn connecting_requires_a_configured_target_and_runs_nothing() {
    let (set, _official, _gpclient) = fake_backends(Backend::Gpclient);
    let mut engine = Engine::with_backends(Config::default(), set);
    engine.backend = Backend::Gpclient;
    engine.preference = BackendPreference::Gpclient;
    engine.connection.reset(VpnState::Disconnected);
    engine.snapshot =
        EngineSnapshot::from_config(&engine.config, engine.preference, Backend::Gpclient);
    engine.snapshot.state = VpnState::Disconnected;
    engine.events.clear();

    engine.connect();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert!(!events.contains(&EngineEvent::AuthStarted));
}

#[test]
fn connect_while_busy_is_only_logged() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_auth();
    engine.sync_state();
    engine.take_events();

    engine.connect();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert_eq!(
        events,
        vec![EngineEvent::Log("already connected or busy".to_string())]
    );
}

#[test]
fn refresh_and_detection_use_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::None);
    assert_eq!(engine.backend(), Backend::None);
    assert_eq!(engine.snapshot().state, VpnState::NoBackend);
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::NoBackend);
    assert!(official.calls().is_empty() && gpclient.calls().is_empty());

    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_snapshot(client_snapshot("Connected", None));
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert_eq!(
        gpclient.calls(),
        vec![FakeCall::Snapshot, FakeCall::KnownGateways]
    );
}

#[test]
fn stale_worker_results_are_ignored() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(42, Ok(())));
    engine.handle_worker(WorkerMessage::GpclientAuth(
        42,
        Ok(AuthResult {
            cookie: "cookie".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    ));
    engine.handle_worker(WorkerMessage::SudoAuth(42, Err("old".to_string())));

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(engine.take_events().is_empty());
}

#[test]
fn busy_state_cannot_be_regressed_by_a_stale_snapshot() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_auth();
    engine.sync_state();
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

    engine
        .connection
        .begin_waiting_sudo(SudoAction::Connect, None);
    engine.sync_state();
    engine.take_events();
    engine.apply_client_snapshot(client_snapshot("Connected", None));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
}

#[test]
fn a_successful_poll_clears_only_its_own_error() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.set_error("connect failed");
    engine
        .connection
        .set_poll_error(Some(Failure::unknown("pgrep timed out")));
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Unknown", Some("pgrep timed out")));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("Connect failed")
    );

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("Connect failed")
    );
}

#[test]
fn polling_errors_are_reported_and_clear_again() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Disconnected);
    engine.snapshot.state = VpnState::Disconnected;
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Unknown", Some("ip timed out")));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("ip timed out")
    );
    assert!(engine
        .take_events()
        .contains(&EngineEvent::Error(Failure::unknown("ip timed out"))));

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert!(engine.snapshot().error.is_none());
}
