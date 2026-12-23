use super::*;

#[test]
fn auto_reconnect_backs_off_and_gives_up() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    official.set_connect_result(Err(BackendError::failed("gateway unreachable")));

    let events = drop_tunnel(&mut engine);
    assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
    let status = engine.snapshot().reconnect.expect("pending reconnect");
    assert_eq!(status.reason, ReconnectReason::AutoReconnect);
    assert_eq!((status.attempt, status.max_attempts), (1, 5));

    engine.check_reconnect(Instant::now());
    assert!(official.calls().is_empty());

    let expected = [10, 20, 40, 60];
    for (index, delay) in expected.iter().enumerate() {
        let attempt = index as u32 + 1;
        engine.check_reconnect(Instant::now() + Duration::from_secs(61));
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::ReconnectScheduled { .. }))
        });
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::AutoReconnect,
            attempt,
        }));
        assert_eq!(
            scheduled(&events),
            vec![(attempt + 1, Duration::from_secs(*delay))]
        );
    }

    engine.check_reconnect(Instant::now() + Duration::from_secs(61));
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::ReconnectGaveUp { .. }))
    });
    assert!(events.contains(&EngineEvent::ReconnectGaveUp { attempts: 5 }));
    assert!(engine.snapshot().reconnect.is_none());
    let connects = official
        .calls()
        .iter()
        .filter(|call| matches!(call, FakeCall::Connect { .. }))
        .count();
    assert_eq!(connects, 5);
}

#[test]
fn successful_auto_reconnect_resets_the_backoff() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;

    drop_tunnel(&mut engine);
    engine.check_reconnect(Instant::now() + Duration::from_secs(6));
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert_eq!(engine.lifecycle.attempt, 0);

    official.set_connect_result(Err(BackendError::failed("down")));
    let events = drop_tunnel(&mut engine);
    assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
}

#[test]
fn user_disconnect_never_auto_reconnects() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;

    engine.disconnect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });

    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    engine.check_reconnect(Instant::now() + Duration::from_secs(120));
    assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
}

#[test]
fn network_up_reconnects_only_a_dropped_session_when_enabled() {
    let (mut engine, official) = connected_official_engine();

    engine.config.session.reconnect_on_network_change = true;
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());

    drop_tunnel(&mut engine);
    engine.config.session.reconnect_on_network_change = false;
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());

    engine.config.session.reconnect_on_network_change = true;
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::NetworkChanged,
        attempt: 0,
    }));
}

#[test]
fn network_up_after_a_user_disconnect_does_nothing() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.reconnect_on_network_change = true;
    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });
    official.clear_calls();

    engine.handle_system_event(SystemEvent::Resumed);
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());
}

#[test]
fn a_drop_right_after_resume_reconnects_immediately() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.reconnect_on_network_change = true;

    engine.handle_system_event(SystemEvent::Suspending);
    engine.handle_system_event(SystemEvent::Resumed);
    assert!(official.calls().is_empty(), "tunnel still up after resume");

    let mut events = drop_tunnel(&mut engine);
    events.extend(wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    }));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Resumed,
        attempt: 0,
    }));
}

#[test]
fn network_down_then_up_restarts_a_connected_tunnel_once() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    let down = engine.take_events();
    assert!(down.contains(&EngineEvent::Log("network lost".to_string())));

    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::NetworkChanged,
        attempt: 0,
    }));
}

#[test]
fn network_up_without_a_prior_down_while_connected_does_nothing() {
    let (mut engine, gpclient) = connected_gpclient_engine();

    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = engine.take_events();

    assert!(gpclient.calls().is_empty());
    assert!(!events.iter().any(|event| matches!(
        event,
        EngineEvent::Reconnecting { .. } | EngineEvent::UserStop
    )));
    assert!(events.contains(&EngineEvent::Log(
        "network changed: tunnel still up".to_string()
    )));
    assert_eq!(engine.snapshot().state, VpnState::Connected);
}

#[test]
fn network_change_does_nothing_when_the_setting_is_off() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    engine.config.session.reconnect_on_network_change = false;

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = engine.take_events();

    assert!(gpclient.calls().is_empty());
    assert!(events.is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Connected);
}

#[test]
fn network_up_during_a_pending_reconnect_is_ignored() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == EngineEvent::UserStop)
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                EngineEvent::Reconnecting {
                    reason: ReconnectReason::NetworkChanged,
                    ..
                }
            ))
            .count(),
        1
    );
}

#[test]
fn resumed_with_a_live_child_restarts_the_tunnel() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::Suspending);
    engine.take_events();
    engine.handle_system_event(SystemEvent::Resumed);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Resumed,
        attempt: 0,
    }));
    assert!(engine.lifecycle.resumed_at.is_some());
}

#[test]
fn expected_restart_teardown_is_not_reported_as_a_loss_or_error() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    let stop = events
        .iter()
        .position(|event| *event == EngineEvent::UserStop)
        .expect("expected teardown is marked");
    let teardown = events
        .iter()
        .position(|event| *event == EngineEvent::StateChanged(VpnState::Disconnecting))
        .expect("teardown starts");
    assert!(stop < teardown);
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert_eq!(engine.snapshot().error, None);
}
