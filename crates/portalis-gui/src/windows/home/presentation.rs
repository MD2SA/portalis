use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PrimaryCommand {
    Connect,
    Disconnect,
    CancelAuth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PrimaryAction {
    pub(super) command: Option<PrimaryCommand>,
    pub(super) label: &'static str,
    pub(super) enabled: bool,
}

// A tracked child outlives a visible Error or stale Disconnected, so Disconnect must still be
// offered instead of a second Connect.
pub(super) fn primary_action(
    state: VpnState,
    has_child: bool,
    auth_cancelling: bool,
) -> PrimaryAction {
    match state {
        VpnState::Connected => PrimaryAction {
            command: Some(PrimaryCommand::Disconnect),
            label: "Disconnect",
            enabled: true,
        },
        VpnState::WaitingBrowser if auth_cancelling => PrimaryAction {
            command: None,
            label: "Cancelling…",
            enabled: false,
        },
        VpnState::WaitingBrowser => PrimaryAction {
            command: Some(PrimaryCommand::CancelAuth),
            label: "Cancel sign-in",
            enabled: true,
        },
        VpnState::WaitingSudo => PrimaryAction {
            command: None,
            label: "Waiting for sudo",
            enabled: false,
        },
        VpnState::Connecting => PrimaryAction {
            command: Some(PrimaryCommand::CancelAuth),
            label: "Cancel",
            enabled: true,
        },
        VpnState::Disconnecting => PrimaryAction {
            command: None,
            label: "Disconnecting…",
            enabled: false,
        },
        VpnState::Disconnected | VpnState::Unknown | VpnState::Error | VpnState::NoBackend
            if has_child =>
        {
            PrimaryAction {
                command: Some(PrimaryCommand::Disconnect),
                label: "Disconnect",
                enabled: true,
            }
        }
        VpnState::Error => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Retry",
            enabled: true,
        },
        VpnState::Disconnected | VpnState::Unknown => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: true,
        },
        VpnState::NoBackend => PrimaryAction {
            command: Some(PrimaryCommand::Connect),
            label: "Connect",
            enabled: false,
        },
    }
}

pub(super) fn state_title_label(state: VpnState, auth_cancelling: bool) -> &'static str {
    if state == VpnState::WaitingBrowser && auth_cancelling {
        "Cancelling…"
    } else {
        state.label()
    }
}

pub(super) fn state_title_label_for(
    state: VpnState,
    auth_cancelling: bool,
    vpn_password_prompt: bool,
) -> &'static str {
    if state == VpnState::WaitingBrowser && !auth_cancelling && vpn_password_prompt {
        "Waiting for password"
    } else {
        state_title_label(state, auth_cancelling)
    }
}

pub(super) fn quit_needs_confirmation(state: VpnState, has_child: bool) -> bool {
    has_child || state.is_active()
}

pub(super) fn details_button_visible(state: VpnState) -> bool {
    matches!(
        state,
        VpnState::Connected | VpnState::Connecting | VpnState::Error
    )
}

pub(super) fn view_logs_action_visible(state: VpnState) -> bool {
    state == VpnState::Error
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotificationTone {
    Error,
    Warning,
}

impl NotificationTone {
    pub(super) fn color(self) -> Hsla {
        match self {
            NotificationTone::Error => theme::error(),
            NotificationTone::Warning => theme::warning(),
        }
    }
}

/// Floating failure notice shown over Home content so it never takes layout height.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HomeNotification {
    pub(super) tone: NotificationTone,
    pub(super) title: &'static str,
    pub(super) failure: Failure,
}

impl HomeNotification {
    pub(super) fn from_failure(state: VpnState, failure: Failure) -> Self {
        let tone = if state == VpnState::Error {
            NotificationTone::Error
        } else {
            NotificationTone::Warning
        };
        let title = match tone {
            NotificationTone::Error => "Connection failed",
            NotificationTone::Warning => "Alert",
        };
        Self {
            tone,
            title,
            failure,
        }
    }

    pub(super) fn tone_color(&self) -> Hsla {
        self.tone.color()
    }
}

pub(super) fn state_tone(state: VpnState) -> Hsla {
    match state {
        VpnState::Connected => theme::success(),
        VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting
        | VpnState::NoBackend => theme::warning(),
        VpnState::Error => theme::error(),
        VpnState::Disconnected | VpnState::Unknown => theme::muted(),
    }
}

pub(super) fn display_or(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn effective_gateway_for(snapshot: &EngineSnapshot) -> String {
    if !snapshot.gateway.trim().is_empty() {
        snapshot.gateway.clone()
    } else if snapshot.mode == ConnectMode::Gateway {
        snapshot.portal.clone()
    } else {
        String::new()
    }
}

pub(super) fn gateway_label_for(snapshot: &EngineSnapshot) -> String {
    match snapshot.mode {
        ConnectMode::Portal if !snapshot.selected_gateway.trim().is_empty() => {
            snapshot.selected_gateway.trim().to_string()
        }
        ConnectMode::Portal => "Auto select".to_string(),
        ConnectMode::Gateway => {
            let gateway = effective_gateway_for(snapshot);
            if gateway.is_empty() {
                "Auto select".to_string()
            } else {
                gateway
            }
        }
    }
}

/// Server row host: portal host in portal mode, direct gateway in gateway mode
/// (falling back to the portal), matching the editable Server address field.
pub(super) fn server_label_for(snapshot: &EngineSnapshot) -> String {
    let server = match snapshot.mode {
        ConnectMode::Portal => snapshot.portal.clone(),
        ConnectMode::Gateway => effective_gateway_for(snapshot),
    };
    display_or(&server, "Not configured")
}

pub(crate) fn format_report_context(snapshot: &EngineSnapshot) -> String {
    let profile = display_or(&snapshot.active_profile, "No profile");
    let portal = display_or(&snapshot.portal, "Not configured");
    let gateway = gateway_label_for(snapshot);
    let backend = format!(
        "{} · {}",
        snapshot.backend_label,
        snapshot.preference.label()
    );

    let mut report = String::new();
    report.push_str(&format!("State: {}\n", snapshot.state.label()));
    report.push_str(&format!("Profile: {profile}\n"));
    report.push_str(&format!("Mode: {}\n", ui::mode_label(snapshot.mode)));
    report.push_str(&format!("Portal: {portal}\n"));
    report.push_str(&format!("Gateway: {gateway}\n"));
    report.push_str(&format!("Backend: {backend}\n"));
    report.push_str(&format!("Client OS: {}\n", snapshot.client_os.as_arg()));
    if !snapshot.username.trim().is_empty() {
        report.push_str(&format!("User: {}\n", snapshot.username.trim()));
    }
    report.push_str(&format!(
        "Live gateway: {}\n",
        display_or(&snapshot.details.gateway, "—")
    ));
    report.push_str(&format!(
        "Gateway IP: {}\n",
        display_or(&snapshot.details.gateway_ip, "—")
    ));
    report.push_str(&format!("IP: {}\n", display_or(&snapshot.details.ip, "—")));
    report.push_str(&format!(
        "Protocol: {}\n",
        display_or(&snapshot.details.protocol, "—")
    ));
    report.push_str(&format!(
        "Active for: {}\n",
        display_or(&snapshot.details.uptime, "—")
    ));
    report.push_str(&format!(
        "Tracked tunnel: {}\n",
        if snapshot.has_child { "yes" } else { "no" }
    ));
    report
}

pub(super) fn compact_backend_label_for(installed: bool, backend_label: &str) -> &str {
    if !installed {
        "no backend"
    } else if backend_label.starts_with("gpclient") {
        "gpclient"
    } else if backend_label.starts_with("official") {
        "official"
    } else {
        "no backend"
    }
}

pub(super) fn notification_label(notification: &HomeNotification) -> String {
    format!("{}. {}", notification.title, notification.failure.summary)
}
