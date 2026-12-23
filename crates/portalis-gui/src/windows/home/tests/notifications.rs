use super::*;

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
