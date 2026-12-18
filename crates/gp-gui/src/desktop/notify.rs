//! Native desktop notifications (`org.freedesktop.Notifications`).
//!

use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use portalis_vpn::engine::EngineEvent;
use portalis_vpn::model::VpnState;

/// Something worth telling the user while the window may be hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Connected { target: String },
    Dropped { reason: Option<String> },
    Failed { message: String },
    SessionExpiring { minutes: u64 },
}

impl Notice {
    pub fn session_expiring(remaining: Duration) -> Self {
        Notice::SessionExpiring {
            minutes: remaining.as_secs().div_ceil(60),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Notice::Connected { .. } => "VPN connected".to_string(),
            Notice::Dropped { .. } => "VPN connection lost".to_string(),
            Notice::Failed { .. } => "VPN connection error".to_string(),
            Notice::SessionExpiring { .. } => "VPN session expiring soon".to_string(),
        }
    }

    pub fn body(&self) -> String {
        match self {
            Notice::Connected { target } if target.is_empty() => "Tunnel is up.".to_string(),
            Notice::Connected { target } => format!("Connected to {target}."),
            Notice::Dropped {
                reason: Some(reason),
            } => reason.clone(),
            Notice::Dropped { reason: None } => {
                "The tunnel closed unexpectedly. Reconnect from portalis.".to_string()
            }
            Notice::Failed { message } => message.clone(),
            Notice::SessionExpiring { minutes } => {
                format!("The session ends in about {minutes} min. Reconnect to extend it.")
            }
        }
    }

    fn is_problem(&self) -> bool {
        matches!(self, Notice::Dropped { .. } | Notice::Failed { .. })
    }
}

/// Turns engine updates into notices.
#[derive(Debug, Default)]
pub struct NoticeTracker {
    connected: bool,
    // A persistent error repeated by consecutive updates is reported once.
    last_failure: Option<String>,
    // Set by the engine's `UserStop` event and kept only for the teardown itself: the resulting
    // disconnect or cancellation error is expected and must stay silent. It ends once the state
    // reaches Disconnected or a new attempt starts after the teardown, because Retry, gateway
    // switch and credential clears start a new sign-in without a Connect click.
    user_stop: bool,
    // Disconnecting or Disconnected was observed since the stop.
    teardown_seen: bool,
}

impl NoticeTracker {
    pub fn observe(
        &mut self,
        state: VpnState,
        events: &[EngineEvent],
        target: &str,
    ) -> Vec<Notice> {
        let mut notices = Vec::new();
        let stop_requested = events
            .iter()
            .any(|event| matches!(event, EngineEvent::UserStop));
        self.user_stop |= stop_requested;
        let new_attempt = matches!(
            state,
            VpnState::Connecting | VpnState::WaitingBrowser | VpnState::WaitingSudo
        );
        if self.user_stop && !stop_requested && self.teardown_seen && new_attempt {
            self.begin_attempt();
        }
        let user_stop = self.user_stop;
        let error = events.iter().rev().find_map(|event| match event {
            EngineEvent::Error(message) => Some(message.clone()),
            _ => None,
        });
        let connected_event = events
            .iter()
            .any(|event| matches!(event, EngineEvent::Connected));
        let now_connected = state == VpnState::Connected;
        let lost = self.connected && !now_connected;
        let gained = !self.connected && (now_connected || connected_event);

        if lost && !user_stop {
            notices.push(Notice::Dropped {
                reason: error.clone(),
            });
            self.last_failure = error;
        } else if let Some(message) = error {
            if !user_stop && self.last_failure.as_deref() != Some(message.as_str()) {
                notices.push(Notice::Failed {
                    message: message.clone(),
                });
            }
            self.last_failure = Some(message);
        }

        if gained && now_connected {
            notices.push(Notice::Connected {
                target: target.to_string(),
            });
            self.last_failure = None;
            if !stop_requested {
                self.begin_attempt();
            }
        }

        for event in events {
            if let EngineEvent::SessionExpiring { expires_at, .. } = event {
                let remaining = expires_at
                    .duration_since(std::time::SystemTime::now())
                    .unwrap_or_default();
                notices.push(Notice::session_expiring(remaining));
            }
        }

        if self.user_stop {
            if state == VpnState::Disconnected {
                self.begin_attempt();
            } else if state == VpnState::Disconnecting {
                self.teardown_seen = true;
            }
        }

        self.connected = now_connected;
        notices
    }

    /// A new user Connect starts a fresh attempt.
    pub fn begin_attempt(&mut self) {
        self.last_failure = None;
        self.user_stop = false;
        self.teardown_seen = false;
    }
}

// Each notice replaces the previous so a flapping connection does not stack popups; a slow daemon
// never blocks the UI.
/// Fire-and-forget delivery thread.
pub struct Notifier {
    tx: Sender<Notice>,
}

impl Notifier {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<Notice>();
        let _ = thread::Builder::new()
            .name("portalis-notify".to_string())
            .spawn(move || {
                let mut replaces: Option<u32> = None;
                for notice in rx {
                    let mut notification = notify_rust::Notification::new();
                    notification
                        .appname("portalis")
                        .summary(&notice.summary())
                        .body(&notice.body())
                        .icon(if notice.is_problem() {
                            "network-vpn-disconnected"
                        } else {
                            "network-vpn"
                        })
                        .hint(notify_rust::Hint::DesktopEntry("portalis".to_string()))
                        .hint(notify_rust::Hint::Category(if notice.is_problem() {
                            "network.disconnected".to_string()
                        } else {
                            "network.connected".to_string()
                        }));
                    if let Some(id) = replaces {
                        notification.id(id);
                    }
                    match notification.show() {
                        Ok(handle) => replaces = Some(handle.id()),
                        Err(error) => eprintln!("portalis: notification failed: {error}"),
                    }
                }
            });
        Self { tx }
    }

    pub fn send(&self, notice: Notice) {
        let _ = self.tx.send(notice);
    }
}

#[cfg(test)]
mod tests {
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
        let error = [EngineEvent::Error("auth failed".to_string())];
        assert_eq!(
            tracker.observe(VpnState::Error, &error, "vpn"),
            vec![Notice::Failed {
                message: "auth failed".to_string()
            }]
        );
        // A later auto-reconnect failure is reported too.
        let later = [EngineEvent::Error("timeout".to_string())];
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
        let error = [EngineEvent::Error("auth failed".to_string())];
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
                EngineEvent::Error("gpclient exited".to_string()),
                EngineEvent::Disconnected,
            ],
            "vpn",
        );
        assert_eq!(
            notices,
            vec![Notice::Dropped {
                reason: Some("gpclient exited".to_string())
            }]
        );
        assert!(tracker
            .observe(
                VpnState::Error,
                &[EngineEvent::Error("gpclient exited".to_string())],
                "vpn"
            )
            .is_empty());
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
        let error = [EngineEvent::Error("auth failed".to_string())];
        assert_eq!(
            tracker.observe(VpnState::Error, &error, "vpn"),
            vec![Notice::Failed {
                message: "auth failed".to_string()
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
                    EngineEvent::Error("authentication cancelled".to_string())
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
        let error = [EngineEvent::Error("auth failed".to_string())];
        assert_eq!(
            tracker.observe(VpnState::Error, &error, "vpn"),
            vec![Notice::Failed {
                message: "auth failed".to_string()
            }]
        );
    }

    #[test]
    fn a_new_attempt_reports_failures_again_after_a_user_stop() {
        let mut tracker = NoticeTracker::default();
        tracker.observe(VpnState::Disconnected, &[STOP], "vpn");
        tracker.begin_attempt();
        let error = [EngineEvent::Error("auth failed".to_string())];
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
}
