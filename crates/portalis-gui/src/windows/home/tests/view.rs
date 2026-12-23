use super::*;

#[test]
fn home_address_resolves_from_the_current_mode() {
    let portal_only = connection_draft("vpn.example.com", "", ConnectMode::Portal);
    assert_eq!(displayed_address(&portal_only), "vpn.example.com");

    let gateway_falls_back = connection_draft("vpn.example.com", "", ConnectMode::Gateway);
    assert_eq!(displayed_address(&gateway_falls_back), "vpn.example.com");

    let gateway_explicit =
        connection_draft("vpn.example.com", "gw.example.com", ConnectMode::Gateway);
    assert_eq!(displayed_address(&gateway_explicit), "gw.example.com");

    let empty = connection_draft("", "", ConnectMode::Portal);
    assert_eq!(displayed_address(&empty), "");
}

#[test]
fn address_dirty_check_normalizes_scheme_and_slash() {
    assert!(!address_is_dirty("vpn.example.com", "vpn.example.com"));
    assert!(!address_is_dirty(
        " https://vpn.example.com/ ",
        "vpn.example.com"
    ));
    assert!(address_is_dirty("gw.example.com", "vpn.example.com"));
    assert!(address_is_dirty("", "vpn.example.com"));
    assert_eq!(
        empty_address_message(ConnectMode::Portal),
        "Portal cannot be empty. Enter a portal host."
    );
    assert_eq!(
        empty_address_message(ConnectMode::Gateway),
        "Gateway cannot be empty. Enter a gateway host."
    );
}

#[test]
fn address_scroll_keeps_the_caret_inside_the_card() {
    assert_eq!(scroll_offset_for_caret(20.0, 40.0, 100.0), 0.0);
    assert_eq!(scroll_offset_for_caret(0.0, 100.0, 100.0), 0.0);
    assert!(scroll_offset_for_caret(100.0, 160.0, 80.0) > 0.0);
}

#[test]
fn quit_confirmation_only_when_a_tunnel_or_operation_exists() {
    for state in [
        VpnState::Connected,
        VpnState::WaitingBrowser,
        VpnState::WaitingSudo,
        VpnState::Connecting,
        VpnState::Disconnecting,
    ] {
        assert!(quit_needs_confirmation(state, false), "{state:?}");
    }
    assert!(quit_needs_confirmation(VpnState::Error, true));
    assert!(quit_needs_confirmation(VpnState::Disconnected, true));
    assert!(!quit_needs_confirmation(VpnState::Disconnected, false));
    assert!(!quit_needs_confirmation(VpnState::Error, false));
    assert!(!quit_needs_confirmation(VpnState::NoBackend, false));
    assert!(!quit_needs_confirmation(VpnState::Unknown, false));
}

#[test]
fn details_button_shows_only_for_live_or_failed_sessions() {
    for state in [VpnState::Connected, VpnState::Connecting, VpnState::Error] {
        assert!(details_button_visible(state), "{state:?}");
    }
    for state in [
        VpnState::NoBackend,
        VpnState::Disconnected,
        VpnState::WaitingBrowser,
        VpnState::WaitingSudo,
        VpnState::Disconnecting,
        VpnState::Unknown,
    ] {
        assert!(!details_button_visible(state), "{state:?}");
    }
}

#[test]
fn view_logs_action_shows_only_for_errors() {
    assert!(view_logs_action_visible(VpnState::Error));
    for state in [
        VpnState::NoBackend,
        VpnState::Disconnected,
        VpnState::WaitingBrowser,
        VpnState::WaitingSudo,
        VpnState::Connecting,
        VpnState::Connected,
        VpnState::Disconnecting,
        VpnState::Unknown,
    ] {
        assert!(!view_logs_action_visible(state), "{state:?}");
    }
}

#[test]
fn error_report_includes_connection_context_and_recent_logs() {
    let snapshot = report_snapshot();
    let logs = "10:00:00 Browser sign-in started\n10:00:05 gateway refused the session";
    let report = format_error_report(&snapshot, logs);

    assert!(report.starts_with(&format!(
        "portalis v{} connection error report\n",
        portalis_core::VERSION
    )));
    assert!(report.contains("Error: gateway refused the session"));
    assert!(report.contains("State: Error"));
    assert!(report.contains("Profile: Work"));
    assert!(report.contains("Mode: Gateway"));
    assert!(report.contains("Portal: vpn.example.com"));
    assert!(report.contains("Gateway: gw.example.com"));
    assert!(report.contains("Backend: gpclient (openconnect) · auto"));
    assert!(report.contains("Client OS: Linux"));
    assert!(report.contains("User: alice"));
    assert!(report.contains("Live gateway: live-gw.example.com"));
    assert!(report.contains("Gateway IP: 203.0.113.10"));
    assert!(report.contains("IP: 10.20.30.40"));
    assert!(report.contains("Protocol: ESP"));
    assert!(report.contains("Active for: 00:12:34"));
    assert!(report.contains("Tracked tunnel: yes"));
    assert!(report.contains("--- Recent engine log ---"));
    assert!(report.contains("10:00:00 Browser sign-in started"));
    assert!(report.contains("10:00:05 gateway refused the session"));
    assert!(!report.contains('\x1b'));
}

#[test]
fn error_report_falls_back_for_empty_context_and_logs() {
    let mut snapshot = report_snapshot();
    snapshot.mode = ConnectMode::Portal;
    snapshot.gateway = "ignored.example.com".to_string();
    snapshot.active_profile.clear();
    snapshot.portal.clear();
    snapshot.username.clear();
    snapshot.details = Details::default();
    snapshot.error = None;
    snapshot.has_child = false;

    let report = format_error_report(&snapshot, "");
    assert!(report.contains("Error: No error recorded"));
    assert!(report.contains("Profile: No profile"));
    assert!(report.contains("Portal: Not configured"));
    assert!(report.contains("Gateway: Auto select"));
    assert!(report.contains("Live gateway: —"));
    assert!(report.contains("Gateway IP: —"));
    assert!(report.contains("IP: —"));
    assert!(report.contains("Protocol: —"));
    assert!(report.contains("Active for: —"));
    assert!(report.contains("Tracked tunnel: no"));
    assert!(report.contains("No engine events buffered"));
    assert!(!report.contains("User:"));

    snapshot.mode = ConnectMode::Gateway;
    snapshot.portal = "portal.example.com".to_string();
    snapshot.gateway.clear();
    let report = format_error_report(&snapshot, "");
    assert!(report.contains("Gateway: portal.example.com"));
}

#[test]
fn connected_server_row_uses_direct_gateway_in_gateway_mode() {
    let mut snapshot = report_snapshot();
    snapshot.mode = ConnectMode::Gateway;
    snapshot.portal.clear();
    snapshot.gateway = "vpn.iscte-iul.pt".to_string();
    assert_eq!(server_label_for(&snapshot), "vpn.iscte-iul.pt");

    snapshot.gateway.clear();
    snapshot.portal = "portal.example.com".to_string();
    assert_eq!(server_label_for(&snapshot), "portal.example.com");

    snapshot.mode = ConnectMode::Portal;
    snapshot.portal = "portal.example.com".to_string();
    assert_eq!(server_label_for(&snapshot), "portal.example.com");

    snapshot.portal.clear();
    assert_eq!(server_label_for(&snapshot), "Not configured");
}

#[test]
fn error_report_keeps_only_the_recent_log_tail() {
    let snapshot = report_snapshot();
    let logs = (0..40)
        .map(|index| format!("10:00:{index:02} entry-{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let report = format_error_report(&snapshot, &logs);

    assert!(!report.contains("entry-0\n"));
    assert!(!report.contains("entry-9\n"));
    assert!(report.contains("entry-10\n"));
    assert!(report.contains("entry-39\n"));
}

#[test]
fn error_report_does_not_truncate_long_errors() {
    let mut snapshot = report_snapshot();
    let long_error = format!("backend failed: {}", "detail ".repeat(100));
    snapshot.error = Some(Failure::unknown(long_error.clone()));
    let report = format_error_report(&snapshot, "");

    assert!(report.contains(&format!("Error: {long_error}\n")));
}

#[test]
fn error_and_logs_are_available_untruncated_for_details() {
    let error = "A long backend failure: ".to_string() + &"detail ".repeat(80);
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    events.apply_update(
        VpnState::Error,
        None,
        &[
            EngineEvent::Error(Failure::unknown(error.clone())),
            EngineEvent::Log("gpclient exited with status 1".to_string()),
            EngineEvent::Log("gateway refused the session".to_string()),
        ],
        &mut logs,
    );

    assert_eq!(logs.merged().len(), 3);
    let text = logs.text();
    assert!(text.contains(&error));
    assert!(text.contains("gpclient exited with status 1"));
    assert!(text.contains("gateway refused the session"));
    assert!(error.len() > 200);
}

#[test]
fn compact_backend_label_maps_known_backends() {
    assert_eq!(
        compact_backend_label_for(true, "gpclient (openconnect)"),
        "gpclient"
    );
    assert_eq!(
        compact_backend_label_for(true, "official globalprotect CLI"),
        "official"
    );
    assert_eq!(compact_backend_label_for(false, "none"), "no backend");
    assert_eq!(
        compact_backend_label_for(false, "gpclient (openconnect)"),
        "no backend"
    );
}

#[test]
fn choose_organisation_link_needs_a_disconnected_idle_empty_address() {
    assert!(choose_organisation_visible(
        VpnState::Disconnected,
        false,
        ""
    ));
    assert!(choose_organisation_visible(
        VpnState::Disconnected,
        false,
        "  https://  "
    ));
    for state in [
        VpnState::Unknown,
        VpnState::NoBackend,
        VpnState::Connected,
        VpnState::Connecting,
        VpnState::Error,
        VpnState::WaitingBrowser,
        VpnState::WaitingSudo,
        VpnState::Disconnecting,
    ] {
        assert!(!choose_organisation_visible(state, false, ""), "{state:?}");
    }
    assert!(!choose_organisation_visible(
        VpnState::Disconnected,
        true,
        ""
    ));
    assert!(!choose_organisation_visible(
        VpnState::Disconnected,
        false,
        "vpn.example.com"
    ));
}

#[test]
fn status_labels_include_state_and_available_action() {
    assert_eq!(
        orb_label("Connected", Some("Disconnect")),
        "Connected. Disconnect"
    );
    assert_eq!(orb_label("Waiting for sudo", None), "Waiting for sudo");
    assert_eq!(status_live_label("Connected"), "VPN status: Connected");
}

#[test]
fn notification_and_profile_labels_join_name_and_context() {
    let notification = HomeNotification {
        tone: NotificationTone::Error,
        title: "Connection failed",
        failure: Failure::unknown("gateway refused the session"),
    };
    assert_eq!(
        notification_label(&notification),
        "Connection failed. Could not connect to the VPN."
    );
    assert_eq!(
        profile_option_label("Work", "vpn.example.com · Portal"),
        "Work. vpn.example.com · Portal"
    );
}
