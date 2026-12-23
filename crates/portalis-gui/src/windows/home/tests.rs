use portalis_core::backend_api::{BackendPreference, Details};
use portalis_core::config::ClientOs;
use portalis_core::failure::{Failure, FailureAction, FailureKind};

use super::profile::profile_option_label;
use super::status::{orb_label, status_live_label};
use super::*;
use crate::components::text_field::scroll_offset_for_caret;
use crate::windows::home::details::format_error_report;

fn report_snapshot() -> EngineSnapshot {
    EngineSnapshot {
        state: VpnState::Error,
        backend_label: "gpclient (openconnect)",
        preference: BackendPreference::Auto,
        installed: true,
        active_profile: "Work".to_string(),
        portal: "vpn.example.com".to_string(),
        mode: ConnectMode::Gateway,
        gateway: "gw.example.com".to_string(),
        selected_gateway: String::new(),
        client_os: ClientOs::Linux,
        username: "alice".to_string(),
        details: Details {
            ip: "10.20.30.40".to_string(),
            gateway: "live-gw.example.com".to_string(),
            gateway_ip: "203.0.113.10".to_string(),
            protocol: "ESP".to_string(),
            uptime: "00:12:34".to_string(),
            ..Details::default()
        },
        gpa_active: false,
        error: Some(Failure::unknown("gateway refused the session")),
        has_child: true,
        auth_cancelling: false,
        session_expires_at: None,
        reconnect: None,
        known_gateways: Vec::new(),
        can_switch_gateway: false,
        can_clear_credentials: false,
    }
}

fn connection_draft(portal: &str, gateway: &str, mode: ConnectMode) -> ConnectionDraft {
    ConnectionDraft {
        portal: portal.to_string(),
        username: String::new(),
        gateway: gateway.to_string(),
        mode,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Auto,
        options: Default::default(),
    }
}

#[test]
fn primary_action_maps_every_state() {
    let connect = primary_action(VpnState::Disconnected, false, false);
    assert_eq!(connect.command, Some(PrimaryCommand::Connect));
    assert!(connect.enabled);
    assert_eq!(connect.label, "Connect");

    let retry = primary_action(VpnState::Error, false, false);
    assert_eq!(retry.command, Some(PrimaryCommand::Connect));
    assert!(retry.enabled);
    assert_eq!(retry.label, "Retry");
    assert_eq!(
        primary_action(VpnState::Unknown, false, false).command,
        Some(PrimaryCommand::Connect)
    );

    let no_backend = primary_action(VpnState::NoBackend, false, false);
    assert_eq!(no_backend.command, Some(PrimaryCommand::Connect));
    assert!(!no_backend.enabled);
    assert_eq!(no_backend.label, "Connect");

    let disconnect = primary_action(VpnState::Connected, false, false);
    assert_eq!(disconnect.command, Some(PrimaryCommand::Disconnect));
    assert!(disconnect.enabled);

    let cancel = primary_action(VpnState::WaitingBrowser, false, false);
    assert_eq!(cancel.command, Some(PrimaryCommand::CancelAuth));
    assert!(cancel.enabled);
    assert_eq!(cancel.label, "Cancel sign-in");

    let cancelling = primary_action(VpnState::WaitingBrowser, false, true);
    assert_eq!(cancelling.command, None);
    assert!(!cancelling.enabled);
    assert_eq!(cancelling.label, "Cancelling…");

    let connecting = primary_action(VpnState::Connecting, false, false);
    assert_eq!(connecting.command, Some(PrimaryCommand::CancelAuth));
    assert!(connecting.enabled);
    assert_eq!(connecting.label, "Cancel");

    let sudo = primary_action(VpnState::WaitingSudo, false, false);
    assert_eq!(sudo.command, None);
    assert!(!sudo.enabled);

    let disconnecting = primary_action(VpnState::Disconnecting, false, false);
    assert_eq!(disconnecting.command, None);
    assert!(!disconnecting.enabled);
}

#[test]
fn tracked_child_offers_disconnect_even_in_error_or_stale_states() {
    for state in [
        VpnState::Error,
        VpnState::Disconnected,
        VpnState::Unknown,
        VpnState::NoBackend,
    ] {
        let action = primary_action(state, true, false);
        assert_eq!(
            action.command,
            Some(PrimaryCommand::Disconnect),
            "{state:?} with a tracked child must disconnect"
        );
        assert!(action.enabled);
        assert_eq!(action.label, "Disconnect");
    }

    assert_eq!(
        primary_action(VpnState::Connected, true, false).command,
        Some(PrimaryCommand::Disconnect)
    );
    assert_eq!(
        primary_action(VpnState::WaitingBrowser, true, false).command,
        Some(PrimaryCommand::CancelAuth)
    );
    assert_eq!(
        primary_action(VpnState::Connecting, true, false).command,
        Some(PrimaryCommand::CancelAuth)
    );
    assert_eq!(
        primary_action(VpnState::WaitingBrowser, true, true).command,
        None
    );
    assert_eq!(
        primary_action(VpnState::WaitingSudo, true, false).command,
        None
    );
}

#[test]
fn cancelling_sign_in_replaces_waiting_browser_feedback() {
    assert_eq!(
        state_title_label(VpnState::WaitingBrowser, true),
        "Cancelling…"
    );
    assert_eq!(
        state_title_label(VpnState::WaitingBrowser, false),
        VpnState::WaitingBrowser.label()
    );
    assert_eq!(
        state_title_label(VpnState::Connecting, true),
        VpnState::Connecting.label()
    );
}

#[test]
fn error_events_create_and_replace_the_notification() {
    let mut notification = None;
    let mut last_error = None;
    let failure = Failure::unknown("gateway refused the session");

    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&failure),
        Some(&failure),
        false,
        false,
    );
    let shown = notification.as_ref().unwrap();
    assert_eq!(shown.tone, NotificationTone::Error);
    assert_eq!(shown.title, "Connection failed");
    assert_eq!(shown.failure.summary, "Could not connect to the VPN.");
    assert_eq!(
        shown.failure.detail.as_deref(),
        Some("gateway refused the session")
    );

    let timed_out = Failure::sign_in_timed_out("authentication timed out");
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::WaitingBrowser,
        Some(&timed_out),
        Some(&timed_out),
        false,
        false,
    );
    let shown = notification.as_ref().unwrap();
    assert_eq!(shown.tone, NotificationTone::Warning);
    assert_eq!(shown.title, "Alert");
    assert_eq!(shown.failure.summary, "Sign-in timed out. Try again.");
    assert_eq!(shown.failure.kind, FailureKind::SignInTimedOut);
    assert_eq!(
        shown.failure.detail.as_deref(),
        Some("authentication timed out")
    );
}

#[test]
fn session_conflict_notification_matches_the_action_choice() {
    let with_gpclient = HomeNotification::from_failure(
        VpnState::Error,
        Failure::session_conflict("official CLI output", true),
    );
    assert_eq!(
        with_gpclient.failure.summary,
        "The VPN client is already in use on this computer, maybe by another user."
    );
    assert_eq!(
        with_gpclient.failure.action,
        Some(FailureAction::SwitchToGpclient)
    );
    assert_eq!(
        with_gpclient.failure.action.unwrap().label(),
        "Switch to gpclient"
    );

    let without_gpclient = HomeNotification::from_failure(
        VpnState::Error,
        Failure::session_conflict("official CLI output", false),
    );
    assert_eq!(
        without_gpclient.failure.summary,
        "The VPN client is already in use on this computer, maybe by another user. Ask other users to sign out, or restart the computer."
    );
    assert_eq!(without_gpclient.failure.action, None);
}

#[test]
fn notification_copy_includes_summary_detail_and_redaction() {
    let failure = Failure::wrong_credentials("auth failed with cookie=secret-token");
    let notification = HomeNotification::from_failure(VpnState::Error, failure);
    let copied = super::details_actions::notification_copy_text(&notification);

    assert!(copied.starts_with("Wrong username or password."));
    assert!(copied.contains(&notification.failure.summary));
    assert!(copied.contains("auth failed with cookie="));
    assert!(!copied.contains("secret-token"));
    assert!(copied.contains("[REDACTED]"));
}

#[test]
fn dismissed_notification_stays_hidden_for_a_persistent_error() {
    let mut notification = None;
    let mut last_error = None;
    let connect_failed = Failure::unknown("connect failed");
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&connect_failed),
        Some(&connect_failed),
        false,
        false,
    );
    assert!(notification.is_some());

    notification = None;
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&connect_failed),
        None,
        false,
        false,
    );
    assert!(notification.is_none());

    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Disconnected,
        None,
        None,
        false,
        false,
    );
    assert!(notification.is_none());
    assert!(last_error.is_none());

    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&connect_failed),
        None,
        false,
        false,
    );
    assert_eq!(
        notification
            .as_ref()
            .map(|notice| notice.failure.summary.as_str()),
        Some("Could not connect to the VPN.")
    );

    notification = None;
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&connect_failed),
        None,
        false,
        false,
    );
    assert!(notification.is_none());
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&connect_failed),
        Some(&connect_failed),
        false,
        false,
    );
    assert!(notification.is_some());
}

#[test]
fn cleared_error_hides_the_visible_notification() {
    let mut notification = None;
    let mut last_error = None;
    let failure = Failure::unknown("ip timed out");
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&failure),
        Some(&failure),
        false,
        false,
    );
    assert!(notification.is_some());

    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Disconnected,
        None,
        None,
        false,
        false,
    );
    assert!(notification.is_none());
}

#[test]
fn sudo_errors_stay_in_the_prompt_notification() {
    let mut notification = None;
    let mut last_error = None;
    let failure = Failure::local("incorrect password");
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::WaitingSudo,
        Some(&failure),
        Some(&failure),
        true,
        true,
    );
    assert!(notification.is_none());

    // Closing the prompt while the snapshot still carries the local error
    // must not surface it later as a stale toast.
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::WaitingSudo,
        Some(&failure),
        None,
        false,
        false,
    );
    assert!(notification.is_none());

    let next = Failure::local("next failure");
    reconcile_notification(
        &mut notification,
        &mut last_error,
        VpnState::Error,
        Some(&next),
        Some(&next),
        false,
        false,
    );
    let shown = notification.as_ref().expect("local failure notification");
    assert_eq!(shown.failure.summary, "Next failure");
    assert_eq!(shown.failure.detail, None);
}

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
fn sudo_required_opens_the_prompt_and_errors_keep_it_open() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        }],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Opened);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.kind, PromptKind::Sudo);
    assert_eq!(prompt.purpose, SudoPurpose::Connect);
    assert!(prompt.password.is_empty());
    assert!(!prompt.busy);

    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoAuthFailed(
            "incorrect password".to_string(),
        )],
        &mut logs,
    );
    assert_eq!(change, PromptChange::None);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.error.as_deref(), Some("incorrect password"));
    assert!(!prompt.busy);

    assert_eq!(
        events.apply_update(
            VpnState::WaitingSudo,
            Some(SudoPurpose::Connect),
            &[],
            &mut logs,
        ),
        PromptChange::None
    );
    assert_eq!(
        events.prompt.as_ref().unwrap().error.as_deref(),
        Some("incorrect password")
    );
}

#[test]
fn password_required_opens_the_vpn_password_prompt() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    let change = events.apply_update(
        VpnState::WaitingBrowser,
        None,
        &[
            EngineEvent::AuthStarted,
            EngineEvent::PasswordRequired,
            EngineEvent::StateChanged(VpnState::WaitingBrowser),
        ],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Opened);
    let prompt = events.prompt.as_ref().unwrap();
    assert_eq!(prompt.kind, PromptKind::VpnPassword);
    assert!(prompt.password.is_empty());
    assert!(!prompt.busy);
    assert_eq!(
        events.apply_update(
            VpnState::WaitingBrowser,
            None,
            &[],
            &mut LogBuffer::default(),
        ),
        PromptChange::None
    );
    assert_eq!(
        events.prompt.as_ref().unwrap().kind,
        PromptKind::VpnPassword
    );

    let change = events.apply_update(
        VpnState::Disconnected,
        None,
        &[
            EngineEvent::StateChanged(VpnState::Disconnected),
            EngineEvent::Disconnected,
        ],
        &mut logs,
    );
    assert_eq!(change, PromptChange::Closed);
    assert!(events.prompt.is_none());
}

#[test]
fn vpn_password_prompt_titles_browser_waiting_as_password() {
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, false, true),
        "Waiting for password"
    );
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, false, false),
        VpnState::WaitingBrowser.label()
    );
    assert_eq!(
        state_title_label_for(VpnState::WaitingBrowser, true, true),
        "Cancelling…"
    );
    assert_eq!(
        state_title_label_for(VpnState::Connecting, false, true),
        "Connecting"
    );
}

#[test]
fn poll_only_waiting_sudo_opens_a_prompt() {
    let mut events = HomeEvents::default();
    let change = events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Disconnect),
        &[],
        &mut LogBuffer::default(),
    );

    assert_eq!(change, PromptChange::Opened);
    assert_eq!(
        events.prompt.as_ref().unwrap().purpose,
        SudoPurpose::Disconnect
    );
}

#[test]
fn leaving_waiting_sudo_closes_the_prompt() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    events.apply_update(
        VpnState::WaitingSudo,
        Some(SudoPurpose::Connect),
        &[EngineEvent::SudoRequired {
            purpose: SudoPurpose::Connect,
        }],
        &mut logs,
    );

    let change = events.apply_update(
        VpnState::Connected,
        None,
        &[
            EngineEvent::StateChanged(VpnState::Connected),
            EngineEvent::Connected,
        ],
        &mut logs,
    );

    assert_eq!(change, PromptChange::Closed);
    assert!(events.prompt.is_none());
    assert_eq!(
        logs.merged().last().map(|entry| entry.text.as_str()),
        Some("Tunnel connected")
    );
}

#[test]
fn home_events_append_engine_logs_and_local_notices() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    events.apply_update(
        VpnState::WaitingBrowser,
        None,
        &[
            EngineEvent::AuthStarted,
            EngineEvent::Log("gpclient: waiting for callback".to_string()),
        ],
        &mut logs,
    );

    let texts: Vec<&str> = logs
        .merged()
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["Browser sign-in started", "gpclient: waiting for callback"]
    );
    assert!(logs.merged().iter().all(|entry| entry.at.len() == 8));
}

#[test]
fn semantic_events_append_to_logs() {
    let mut events = HomeEvents::default();
    let mut logs = LogBuffer::default();
    events.apply_update(
        VpnState::WaitingBrowser,
        None,
        &[EngineEvent::AuthStarted],
        &mut logs,
    );
    assert_eq!(
        logs.merged().last().map(|entry| entry.text.as_str()),
        Some("Browser sign-in started")
    );

    events.apply_update(
        VpnState::Disconnected,
        None,
        &[EngineEvent::Disconnected],
        &mut logs,
    );
    assert_eq!(
        logs.merged().last().map(|entry| entry.text.as_str()),
        Some("Disconnected")
    );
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
