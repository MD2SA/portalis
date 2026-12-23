use super::*;

#[test]
fn session_expiry_emits_ten_and_two_minute_warnings_once() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();

    engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(3600)));
    engine.sync_lifecycle_fields();
    assert!(engine.snapshot().session_expires_at.is_some());
    let expires_at = engine.lifecycle.session.as_ref().unwrap().expires_at;

    engine.check_session_expiry(expires_at - Duration::from_secs(11 * 60));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.check_session_expiry(expires_at - Duration::from_secs(9 * 60));
    let events = engine.take_events();
    assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);
    assert!(events.contains(&EngineEvent::SessionExpiring {
        warning: ExpiryWarning::TenMinutes,
        expires_at,
    }));
    engine.check_session_expiry(expires_at - Duration::from_secs(8 * 60));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.check_session_expiry(expires_at - Duration::from_secs(90));
    assert_eq!(
        session_expiring(&engine.take_events()),
        vec![ExpiryWarning::TwoMinutes]
    );
    engine.check_session_expiry(expires_at - Duration::from_secs(30));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.connection.disconnected();
    engine.sync_state();
    assert!(engine.lifecycle.session.is_none());
    assert!(engine.snapshot().session_expires_at.is_none());
}

#[test]
fn late_first_observation_emits_only_the_most_urgent_warning() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(60)));

    engine.check_session_expiry(SystemTime::now());
    assert_eq!(
        session_expiring(&engine.take_events()),
        vec![ExpiryWarning::TwoMinutes]
    );
    engine.check_session_expiry(SystemTime::now());
    assert!(session_expiring(&engine.take_events()).is_empty());
}

#[test]
fn refresh_reads_the_session_lifetime_for_an_owned_tunnel() {
    let (mut engine, official) = connected_official_engine();
    official.set_snapshot(Snapshot {
        backend: Backend::Official,
        ..client_snapshot("Connected", None)
    });
    official.set_session_info(Some(info_expiring_in(Duration::from_secs(5 * 60))));

    engine.refresh();
    let events = engine.take_events();

    assert!(engine.snapshot().session_expires_at.is_some());
    assert!(official.calls().contains(&FakeCall::SessionInfo));
    assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);

    let (mut stale, official) = connected_official_engine();
    official.set_snapshot(Snapshot {
        backend: Backend::Official,
        ..client_snapshot("Connected", None)
    });
    official.set_session_info(Some(SessionInfo {
        expires_at: SystemTime::now() - Duration::from_secs(1),
        ..info_expiring_in(Duration::ZERO)
    }));
    stale.refresh();
    assert!(stale.snapshot().session_expires_at.is_none());
}

#[test]
fn unexpected_drop_does_not_reconnect_unless_opted_in() {
    let (mut engine, official) = connected_official_engine();
    assert!(!engine.config.session.auto_reconnect);

    let events = drop_tunnel(&mut engine);

    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    assert!(official.calls().is_empty());
}

#[test]
fn retry_while_connected_disconnects_then_signs_in_again() {
    let (mut engine, official) = connected_official_engine();

    engine.retry();
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    let pending = engine
        .snapshot()
        .reconnect
        .expect("reconnect after teardown");
    assert_eq!(pending.reason, ReconnectReason::Retry);
    assert_eq!(pending.at, None);

    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Retry,
        attempt: 0,
    }));
    assert_eq!(
        official.calls(),
        vec![
            FakeCall::Disconnect,
            FakeCall::Connect {
                portal: "vpn.example.com".to_string(),
                username: "alice".to_string(),
            },
        ]
    );
}

#[test]
fn user_teardowns_are_marked_as_user_stops() {
    let (mut engine, _official) = connected_official_engine();
    engine.take_events();
    engine.disconnect();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    engine.take_events();
    engine.retry();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    engine.take_events();
    engine.extend_session();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    official.set_clear_credentials_result(Ok(CredentialClearReport::default()));
    engine.take_events();
    engine.clear_credentials_and_retry();
    assert_user_stop_precedes_teardown(&engine.take_events());
}

#[test]
fn switch_gateway_teardown_is_marked_as_a_user_stop() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();

    engine.switch_gateway("gw2.example.com");
    assert_user_stop_precedes_teardown(&engine.take_events());
}

#[test]
fn tunnel_drops_and_automatic_reconnects_are_not_user_stops() {
    let (mut engine, _official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    engine.take_events();

    let events = drop_tunnel(&mut engine);
    assert!(!events.contains(&EngineEvent::UserStop));
    assert!(engine.snapshot().reconnect.is_some());
}

#[test]
fn extend_session_reauthenticates_and_a_failed_teardown_abandons_it() {
    let (mut engine, official) = connected_official_engine();
    official.set_disconnect_result(Err(BackendError::failed("busy")));

    engine.extend_session();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });

    assert!(events.contains(&EngineEvent::Log(
        "reconnect abandoned: the tunnel could not be stopped".to_string()
    )));
    assert!(engine.snapshot().reconnect.is_none());
    assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
}

#[test]
fn switch_gateway_signs_in_directly_to_the_chosen_gateway() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.config.set_mode(ConnectMode::Portal);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    gpclient.set_known_gateways(vec![GatewayInfo {
        name: "Backup".to_string(),
        host: "gw2.example.com".to_string(),
    }]);
    engine.refresh();
    let hosts: Vec<String> = engine
        .snapshot()
        .known_gateways
        .iter()
        .map(|gateway| gateway.host.clone())
        .collect();
    assert_eq!(
        hosts,
        vec!["gw2.example.com", "gw.example.com", "vpn.example.com"]
    );
    assert!(engine.snapshot().can_switch_gateway);
    engine.take_events();

    engine.switch_gateway("https://gw2.example.com/");
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::SwitchGateway,
        attempt: 0,
    }));
    assert!(gpclient.calls().contains(&FakeCall::GpclientAuth {
        host: "gw2.example.com".to_string(),
    }));

    engine.retry();
    wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    engine.connect();
    wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    let hosts: Vec<String> = gpclient
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::GpclientAuth { host } => Some(host),
            _ => None,
        })
        .collect();
    assert_eq!(
        hosts,
        vec!["gw2.example.com", "gw2.example.com", "vpn.example.com"]
    );
}

#[test]
fn switch_gateway_is_refused_for_the_official_backend() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.switch_gateway("gw2.example.com");
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(
        failure.summary,
        "Switching gateways needs the gpclient backend"
    );
    assert_eq!(failure.detail, None);
    assert!(official.calls().is_empty());
    assert!(!engine.snapshot().can_switch_gateway);
}

#[test]
fn clear_credentials_and_retry_clears_then_reconnects() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_clear_credentials_result(Ok(CredentialClearReport {
        removed: vec![std::path::PathBuf::from(
            "/home/u/.local/share/com.yuezk.gpauth",
        )],
        failed: Vec::new(),
        notes: Vec::new(),
    }));
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));

    engine.clear_credentials_and_retry();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });

    assert!(events.contains(&EngineEvent::CredentialsCleared {
        removed: 1,
        failed: 0,
    }));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::ClearCredentials,
        attempt: 0,
    }));
    let calls = gpclient.calls();
    let cleared = calls
        .iter()
        .position(|call| *call == FakeCall::ClearCredentials)
        .unwrap();
    let auth = calls
        .iter()
        .position(|call| matches!(call, FakeCall::GpclientAuth { .. }))
        .unwrap();
    assert!(cleared < auth);
}

#[test]
fn clear_credentials_discards_a_held_cookie_and_failures_do_not_retry() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.clear_credentials_and_retry();
    assert!(official.calls().contains(&FakeCall::ClearCredentials));
    assert!(!official
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::Connect { .. })));

    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_clear_credentials_result(Ok(CredentialClearReport::default()));
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    engine.clear_credentials().expect("cleared");
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.connection.sudo_action().is_none());
}
