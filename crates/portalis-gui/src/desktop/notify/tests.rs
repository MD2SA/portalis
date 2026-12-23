use super::*;

fn connected(tracker: &mut NoticeTracker) {
    let notices = tracker.observe(
        VpnState::Connected,
        &[EngineEvent::Connected],
        "vpn.example.com",
    );
    assert_eq!(
        notices,
        vec![Notice::Connected {
            target: "vpn.example.com".to_string()
        }]
    );
}

const STOP: EngineEvent = EngineEvent::UserStop;

#[test]
fn retry_teardown_is_silent_and_a_later_drop_is_reported() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    // Retry, gateway switch and credential clears all emit UserStop before tearing down.
    assert!(tracker
        .observe(VpnState::Disconnecting, &[STOP], "vpn")
        .is_empty());
    assert!(tracker
        .observe(VpnState::Disconnected, &[EngineEvent::Disconnected], "vpn")
        .is_empty());
    assert!(tracker.observe(VpnState::Connecting, &[], "vpn").is_empty());
    connected(&mut tracker);
    let notices = tracker.observe(VpnState::Disconnected, &[], "vpn");
    assert!(matches!(notices.as_slice(), [Notice::Dropped { .. }]));
}

#[test]
fn a_poll_still_showing_connected_does_not_forget_the_user_stop() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    assert!(tracker
        .observe(VpnState::Connected, &[STOP], "vpn")
        .is_empty());
    assert!(tracker.observe(VpnState::Connected, &[], "vpn").is_empty());
    assert!(tracker
        .observe(VpnState::Disconnecting, &[], "vpn")
        .is_empty());
    assert!(tracker
        .observe(VpnState::Disconnected, &[], "vpn")
        .is_empty());
}

#[test]
fn failure_after_a_retry_teardown_is_notified() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    assert!(tracker
        .observe(VpnState::Disconnecting, &[STOP], "vpn")
        .is_empty());
    assert!(tracker
        .observe(VpnState::Disconnected, &[EngineEvent::Disconnected], "vpn")
        .is_empty());
    assert!(tracker.observe(VpnState::Connecting, &[], "vpn").is_empty());
    let error = [EngineEvent::Error(Failure::unknown("auth failed"))];
    assert_eq!(
        tracker.observe(VpnState::Error, &error, "vpn"),
        vec![Notice::Failed {
            message: "Could not connect to the VPN.".to_string()
        }]
    );
    let later = [EngineEvent::Error(Failure::unknown("timeout"))];
    assert_eq!(tracker.observe(VpnState::Error, &later, "vpn").len(), 1);
}

#[test]
fn failure_after_a_teardown_that_skips_disconnected_is_notified() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    tracker.observe(VpnState::Disconnecting, &[STOP], "vpn");
    assert!(tracker
        .observe(VpnState::WaitingBrowser, &[], "vpn")
        .is_empty());
    let error = [EngineEvent::Error(Failure::unknown("auth failed"))];
    assert_eq!(tracker.observe(VpnState::Error, &error, "vpn").len(), 1);
}

#[test]
fn connect_notifies_once() {
    let mut tracker = NoticeTracker::default();
    assert!(tracker.observe(VpnState::Connecting, &[], "vpn").is_empty());
    connected(&mut tracker);
    assert!(tracker.observe(VpnState::Connected, &[], "vpn").is_empty());
}

#[test]
fn user_disconnect_is_silent() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    assert!(tracker
        .observe(VpnState::Disconnecting, &[STOP], "vpn")
        .is_empty());
    assert!(tracker
        .observe(VpnState::Disconnected, &[EngineEvent::Disconnected], "vpn")
        .is_empty());
}

#[test]
fn unexpected_drop_notifies_with_the_reason() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    let notices = tracker.observe(
        VpnState::Error,
        &[
            EngineEvent::Error(Failure::wrong_credentials("gpclient exited")),
            EngineEvent::Disconnected,
        ],
        "vpn",
    );
    assert_eq!(
        notices,
        vec![Notice::Dropped {
            reason: Some("Wrong username or password. Check both and try again.".to_string())
        }]
    );
    assert!(tracker
        .observe(
            VpnState::Error,
            &[EngineEvent::Error(Failure::wrong_credentials(
                "gpclient exited"
            ))],
            "vpn"
        )
        .is_empty());
}

#[test]
fn desktop_notifications_use_only_the_summary() {
    let mut tracker = NoticeTracker::default();
    let failure = Failure::tls_certificate("certificate verify failed: secret.example");
    let notices = tracker.observe(
        VpnState::Error,
        &[EngineEvent::Error(failure.clone())],
        "vpn",
    );
    assert_eq!(
        notices,
        vec![Notice::Failed {
            message: failure.summary.clone()
        }]
    );
    assert!(!notices[0].body().contains("secret.example"));
    assert!(!notices[0].body().contains("certificate verify failed"));
}

#[test]
fn poll_detected_drop_without_events_still_notifies() {
    let mut tracker = NoticeTracker::default();
    connected(&mut tracker);
    assert_eq!(
        tracker.observe(VpnState::Disconnected, &[], "vpn"),
        vec![Notice::Dropped { reason: None }]
    );
}

#[test]
fn connection_errors_notify_once_per_message_and_attempt() {
    let mut tracker = NoticeTracker::default();
    let error = [EngineEvent::Error(Failure::unknown("auth failed"))];
    assert_eq!(
        tracker.observe(VpnState::Error, &error, "vpn"),
        vec![Notice::Failed {
            message: "Could not connect to the VPN.".to_string()
        }]
    );
    assert!(tracker.observe(VpnState::Error, &error, "vpn").is_empty());
    tracker.begin_attempt();
    assert_eq!(tracker.observe(VpnState::Error, &error, "vpn").len(), 1);
}

#[test]
fn cancelling_sign_in_is_silent() {
    let mut tracker = NoticeTracker::default();
    assert!(tracker
        .observe(
            VpnState::Disconnected,
            &[
                STOP,
                EngineEvent::Error(Failure::unknown("authentication cancelled"))
            ],
            "vpn"
        )
        .is_empty());
}

#[test]
fn cancelling_the_password_prompt_clears_user_stop_after_disconnected() {
    let mut tracker = NoticeTracker::default();
    assert!(tracker
        .observe(
            VpnState::WaitingBrowser,
            &[EngineEvent::PasswordRequired],
            "vpn"
        )
        .is_empty());
    assert!(tracker
        .observe(
            VpnState::Disconnected,
            &[
                STOP,
                EngineEvent::StateChanged(VpnState::Disconnected),
                EngineEvent::Disconnected,
            ],
            "vpn"
        )
        .is_empty());
    let error = [EngineEvent::Error(Failure::unknown("auth failed"))];
    assert_eq!(
        tracker.observe(VpnState::Error, &error, "vpn"),
        vec![Notice::Failed {
            message: "Could not connect to the VPN.".to_string()
        }]
    );
}

#[test]
fn a_new_attempt_reports_failures_again_after_a_user_stop() {
    let mut tracker = NoticeTracker::default();
    tracker.observe(VpnState::Disconnected, &[STOP], "vpn");
    tracker.begin_attempt();
    let error = [EngineEvent::Error(Failure::unknown("auth failed"))];
    assert_eq!(tracker.observe(VpnState::Error, &error, "vpn").len(), 1);
}

#[test]
fn a_wrong_sudo_password_is_not_a_desktop_error() {
    let mut tracker = NoticeTracker::default();
    let rejected = [EngineEvent::SudoAuthFailed(
        "incorrect password".to_string(),
    )];
    assert!(tracker
        .observe(VpnState::WaitingSudo, &rejected, "vpn")
        .is_empty());
    assert!(tracker
        .observe(VpnState::WaitingSudo, &rejected, "vpn")
        .is_empty());
}

#[test]
fn password_prompt_event_is_ignored_by_desktop_notifications() {
    let mut tracker = NoticeTracker::default();
    assert!(tracker
        .observe(
            VpnState::WaitingBrowser,
            &[EngineEvent::PasswordRequired],
            "vpn"
        )
        .is_empty());
    assert!(tracker
        .observe(VpnState::WaitingBrowser, &[], "vpn")
        .is_empty());
}

#[test]
fn session_expiring_rounds_up_minutes() {
    let notice = Notice::session_expiring(Duration::from_secs(61));
    assert_eq!(notice, Notice::SessionExpiring { minutes: 2 });
    assert!(notice.body().contains("2 min"));
}
