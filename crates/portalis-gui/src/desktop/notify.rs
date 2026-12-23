use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use portalis_core::engine::EngineEvent;
use portalis_core::failure::Failure;
use portalis_core::vpn_state::VpnState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notice {
    Connected { target: String },
    Dropped { reason: Option<String> },
    Failed { message: String },
    SessionExpiring { minutes: u64 },
}

impl Notice {
    pub(crate) fn session_expiring(remaining: Duration) -> Self {
        Notice::SessionExpiring {
            minutes: remaining.as_secs().div_ceil(60),
        }
    }

    pub(crate) fn summary(&self) -> String {
        match self {
            Notice::Connected { .. } => "VPN connected".to_string(),
            Notice::Dropped { .. } => "VPN connection lost".to_string(),
            Notice::Failed { .. } => "VPN connection error".to_string(),
            Notice::SessionExpiring { .. } => "VPN session expiring soon".to_string(),
        }
    }

    pub(crate) fn body(&self) -> String {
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

#[derive(Debug, Default)]
pub(crate) struct NoticeTracker {
    connected: bool,
    // A persistent error repeated by consecutive updates is reported once.
    last_failure: Option<Failure>,
    // Set by `UserStop`: its teardown error stays silent until Disconnected or a new sign-in attempt
    // after the teardown (Retry, gateway switch and credential clears start one without Connect).
    user_stop: bool,
    // Disconnecting or Disconnected was observed since the stop.
    teardown_seen: bool,
}

impl NoticeTracker {
    pub(crate) fn observe(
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
            EngineEvent::Error(failure) => Some(failure.clone()),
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
                reason: error.as_ref().map(|failure| failure.summary.clone()),
            });
            self.last_failure = error;
        } else if let Some(failure) = error {
            if !user_stop && self.last_failure.as_ref() != Some(&failure) {
                notices.push(Notice::Failed {
                    message: failure.summary.clone(),
                });
            }
            self.last_failure = Some(failure);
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

    pub(crate) fn begin_attempt(&mut self) {
        self.last_failure = None;
        self.user_stop = false;
        self.teardown_seen = false;
    }
}

// Each notice replaces the previous so a flapping connection does not stack popups; a slow daemon
// never blocks the UI.
pub(crate) struct Notifier {
    tx: Sender<Notice>,
}

impl Notifier {
    pub(crate) fn spawn() -> Self {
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

    pub(crate) fn send(&self, notice: Notice) {
        let _ = self.tx.send(notice);
    }
}

#[cfg(test)]
mod tests;
