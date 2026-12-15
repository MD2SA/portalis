//! Native desktop notifications (`org.freedesktop.Notifications`).
//!
//! [`NoticeTracker`] is the pure decision logic: it watches engine updates and
//! decides which transitions deserve a notification. [`Notifier`] delivers them
//! on its own thread so a slow or missing notification daemon never blocks the
//! UI.

use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use gp_tui::engine::EngineEvent;
use gp_tui::model::VpnState;

/// Something worth telling the user while the window may be hidden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Connected {
        target: String,
    },
    /// An established tunnel went away without the user asking.
    Dropped {
        reason: Option<String>,
    },
    /// A connect attempt or live operation failed.
    Failed {
        message: String,
    },
    /// The gateway session ends soon (`EngineEvent::SessionExpiring`).
    SessionExpiring {
        minutes: u64,
    },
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
                "The tunnel closed unexpectedly. Reconnect from gp-tui.".to_string()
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
    /// Last failure already notified, so a persistent error repeated by
    /// consecutive updates is reported once.
    last_failure: Option<String>,
}

/// The user-stop mark outlives only the teardown it caused: Retry, gateway switch and credential
/// clears reconnect without a Connect click, so a later genuine drop must notify again.
pub fn user_stop_after(user_stop: bool, state: VpnState) -> bool {
    user_stop && state != VpnState::Connected
}

impl NoticeTracker {
    /// `user_stop` is true while the latest user command was Disconnect or
    /// Cancel: the resulting disconnect or cancellation error is expected and
    /// must stay silent.
    pub fn observe(
        &mut self,
        state: VpnState,
        events: &[EngineEvent],
        user_stop: bool,
        target: &str,
    ) -> Vec<Notice> {
        let mut notices = Vec::new();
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
        }

        for event in events {
            if let EngineEvent::SessionExpiring { expires_at, .. } = event {
                let remaining = expires_at
                    .duration_since(std::time::SystemTime::now())
                    .unwrap_or_default();
                notices.push(Notice::session_expiring(remaining));
            }
        }

        self.connected = now_connected;
        notices
    }

    /// A new user Connect starts a fresh attempt: the same error may be
    /// reported again.
    pub fn reset_failure(&mut self) {
        self.last_failure = None;
    }
}

/// Fire-and-forget delivery thread. Each notice replaces the previous one so
/// a flapping connection does not stack popups.
pub struct Notifier {
    tx: Sender<Notice>,
}

impl Notifier {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<Notice>();
        let _ = thread::Builder::new()
            .name("gp-gui-notify".to_string())
            .spawn(move || {
                let mut replaces: Option<u32> = None;
                for notice in rx {
                    let mut notification = notify_rust::Notification::new();
                    notification
                        .appname("gp-tui")
                        .summary(&notice.summary())
                        .body(&notice.body())
                        .icon(if notice.is_problem() {
                            "network-vpn-disconnected"
                        } else {
                            "network-vpn"
                        })
                        .hint(notify_rust::Hint::DesktopEntry("gp-tui".to_string()))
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
                        Err(error) => eprintln!("gp-gui: notification failed: {error}"),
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
            false,
            "vpn.example.com",
        );
        assert_eq!(
            notices,
            vec![Notice::Connected {
                target: "vpn.example.com".to_string()
            }]
        );
    }

    #[test]
    fn retry_teardown_is_silent_and_a_later_drop_is_reported() {
        let mut tracker = NoticeTracker::default();
        connected(&mut tracker);
        // Retry/switch gateway/clear credentials mark the teardown as user-initiated.
        let user_stop = true;
        assert!(tracker
            .observe(VpnState::Disconnecting, &[], user_stop, "vpn")
            .is_empty());
        let user_stop = user_stop_after(user_stop, VpnState::Connecting);
        assert!(user_stop);
        connected(&mut tracker);
        let user_stop = user_stop_after(user_stop, VpnState::Connected);
        assert!(!user_stop);
        let notices = tracker.observe(VpnState::Disconnected, &[], user_stop, "vpn");
        assert!(matches!(notices.as_slice(), [Notice::Dropped { .. }]));
    }

    #[test]
    fn connect_notifies_once() {
        let mut tracker = NoticeTracker::default();
        assert!(tracker
            .observe(VpnState::Connecting, &[], false, "vpn")
            .is_empty());
        connected(&mut tracker);
        // Later polls of the same state stay quiet.
        assert!(tracker
            .observe(VpnState::Connected, &[], false, "vpn")
            .is_empty());
    }

    #[test]
    fn user_disconnect_is_silent() {
        let mut tracker = NoticeTracker::default();
        connected(&mut tracker);
        assert!(tracker
            .observe(VpnState::Disconnecting, &[], true, "vpn")
            .is_empty());
        assert!(tracker
            .observe(
                VpnState::Disconnected,
                &[EngineEvent::Disconnected],
                true,
                "vpn"
            )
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
            false,
            "vpn",
        );
        assert_eq!(
            notices,
            vec![Notice::Dropped {
                reason: Some("gpclient exited".to_string())
            }]
        );
        // The same persistent error on the next poll is not repeated.
        assert!(tracker
            .observe(
                VpnState::Error,
                &[EngineEvent::Error("gpclient exited".to_string())],
                false,
                "vpn"
            )
            .is_empty());
    }

    #[test]
    fn poll_detected_drop_without_events_still_notifies() {
        let mut tracker = NoticeTracker::default();
        connected(&mut tracker);
        assert_eq!(
            tracker.observe(VpnState::Disconnected, &[], false, "vpn"),
            vec![Notice::Dropped { reason: None }]
        );
    }

    #[test]
    fn connection_errors_notify_once_per_message_and_attempt() {
        let mut tracker = NoticeTracker::default();
        let error = [EngineEvent::Error("auth failed".to_string())];
        assert_eq!(
            tracker.observe(VpnState::Error, &error, false, "vpn"),
            vec![Notice::Failed {
                message: "auth failed".to_string()
            }]
        );
        assert!(tracker
            .observe(VpnState::Error, &error, false, "vpn")
            .is_empty());
        tracker.reset_failure();
        assert_eq!(
            tracker.observe(VpnState::Error, &error, false, "vpn").len(),
            1
        );
    }

    #[test]
    fn cancelling_sign_in_is_silent() {
        let mut tracker = NoticeTracker::default();
        assert!(tracker
            .observe(
                VpnState::Disconnected,
                &[EngineEvent::Error("authentication cancelled".to_string())],
                true,
                "vpn"
            )
            .is_empty());
    }

    #[test]
    fn session_expiring_rounds_up_minutes() {
        let notice = Notice::session_expiring(Duration::from_secs(61));
        assert_eq!(notice, Notice::SessionExpiring { minutes: 2 });
        assert!(notice.body().contains("2 min"));
    }
}
