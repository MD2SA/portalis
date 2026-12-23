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

mod notifications;
mod prompts;
mod view;
