use super::*;

#[test]
fn password_mode_without_username_errors_without_spawning_gpauth() {
    let (mut engine, gpclient) = password_engine();
    engine.config.set_username(String::new());

    engine.connect();

    let events = engine.take_events();
    let message = "Password sign-in needs a username. Set it in the server's Connection tab.";
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(failure.summary, message);
    assert_eq!(failure.detail, None);
    assert!(events.contains(&EngineEvent::Error(Failure::local(message))));
    assert!(engine.password_pending.is_none());
    assert!(gpclient.calls().is_empty());
}

#[test]
fn password_mode_asks_for_the_password_and_starts_gpclient_with_it() {
    let (mut engine, gpclient) = password_engine();
    gpclient.set_sudo_connect_ready(true);
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.connect();
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::AuthStarted));
    assert!(events.contains(&EngineEvent::PasswordRequired));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.password_pending.is_some());
    assert!(!gpclient
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::GpclientAuth { .. })));

    engine
        .submit_vpn_password(b"secret".to_vec())
        .expect("submit password");
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::StateChanged(VpnState::Connecting)))
    });

    assert!(events.contains(&EngineEvent::Log(
        "gpclient started in the background".to_string()
    )));
    assert!(gpclient.calls().contains(&FakeCall::SudoConnectReady));
    assert!(gpclient.calls().contains(&FakeCall::GpclientStart {
        host: "gw.example.com".to_string(),
    }));
    assert_eq!(gpclient.last_gpclient_stdin(), b"secret");
    assert!(!gpclient
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::GpclientAuth { .. })));
    assert!(engine.password_pending.is_none());
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
}

#[test]
fn password_submission_rejects_empty_and_non_utf8_passwords() {
    let (mut engine, gpclient) = password_engine();
    assert_eq!(
        engine.submit_vpn_password(b"secret".to_vec()),
        Err("no password prompt is active".to_string())
    );

    engine.connect();
    engine.take_events();
    assert_eq!(
        engine.submit_vpn_password(Vec::new()),
        Err("password cannot be empty".to_string())
    );
    assert_eq!(
        engine.submit_vpn_password(vec![0xff, 0xfe]),
        Err("password must be valid UTF-8".to_string())
    );
    assert!(engine.password_pending.is_some());
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(gpclient.calls().is_empty());
}

#[test]
fn send_gpclient_auth_result_zeroes_cookie_on_closed_channel() {
    let (tx, rx) = mpsc::channel();
    drop(rx);
    send_gpclient_auth_result(
        &tx,
        7,
        Ok(AuthResult {
            cookie: "secret-password".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    );

    let (tx, rx) = mpsc::channel();
    send_gpclient_auth_result(
        &tx,
        8,
        Ok(AuthResult {
            cookie: "secret-password".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    );
    match rx.recv().expect("auth result") {
        WorkerMessage::GpclientAuth(epoch, Ok(auth)) => {
            assert_eq!(epoch, 8);
            assert_eq!(auth.cookie, "secret-password");
        }
        _ => panic!("expected a gpclient auth result"),
    }
}

#[test]
fn dropping_engine_clears_pending_sudo_cookie() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    drop(engine);
}

#[test]
fn cancelling_a_pending_password_returns_to_disconnected_and_asks_again() {
    let (mut engine, gpclient) = password_engine();
    engine.connect();
    engine.take_events();
    assert!(engine.password_pending.is_some());

    engine.cancel_auth();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.password_pending.is_none());
    assert!(engine.pending_connect_target.is_none());
    assert!(!engine.snapshot().auth_cancelling);
    assert!(events.contains(&EngineEvent::UserStop));
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(gpclient.calls().is_empty());

    engine.connect();
    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(events.contains(&EngineEvent::PasswordRequired));
    assert!(engine.password_pending.is_some());
    assert!(gpclient.calls().is_empty());
}

#[test]
fn free_auth_result_requests_sudo_without_starting_a_tunnel() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Ok(AuthResult {
            cookie: "cookie".to_string(),
            logs: vec!["gpauth log".to_string()],
            sudo_ready: false,
        }),
    ));

    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("gpauth log".to_string())));
    assert!(events.contains(&EngineEvent::Log("SSO complete".to_string())));
    assert!(events.contains(&EngineEvent::SudoRequired {
        purpose: SudoPurpose::Connect,
    }));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Connect));
    assert!(engine.pending_connect_target.is_some());
}

#[test]
fn sudo_failure_stays_waiting_and_reports_the_error() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    let epoch = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(epoch);
    engine.handle_worker(WorkerMessage::SudoAuth(
        epoch,
        Err("incorrect password".to_string()),
    ));

    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::SudoAuthFailed(
        "incorrect password".to_string()
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(failure.summary, "Incorrect password");
    assert_eq!(failure.detail, None);
    assert!(engine.sudo_inflight.is_none());
}

#[test]
fn stale_sudo_result_does_not_clear_a_newer_attempt() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    let old = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(old);
    let current = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(current);

    engine.handle_worker(WorkerMessage::SudoAuth(old, Err("old".to_string())));

    assert_eq!(engine.sudo_inflight, Some(current));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert!(engine.take_events().is_empty());
}

#[test]
fn submit_sudo_validates_without_spawning_a_worker() {
    let mut engine = test_engine(Backend::Gpclient);
    assert_eq!(
        engine.submit_sudo(b"secret".to_vec()),
        Err("no sudo prompt is active".to_string())
    );

    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    assert_eq!(
        engine.submit_sudo(Vec::new()),
        Err("password cannot be empty".to_string())
    );
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert!(engine.sudo_inflight.is_none());
}

#[test]
fn cancelling_sudo_restores_the_previous_state() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    engine.cancel_auth();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.pending_connect_target.is_none());
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine
        .connection
        .begin_waiting_sudo(SudoAction::Disconnect, None);
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(engine
        .take_events()
        .contains(&EngineEvent::StateChanged(VpnState::Connected)));
}

#[test]
fn expired_sudo_on_disconnect_requests_the_password_again() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed("sudo: a password is required")),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Disconnect));
    assert!(events.contains(&EngineEvent::SudoRequired {
        purpose: SudoPurpose::Disconnect,
    }));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
}
