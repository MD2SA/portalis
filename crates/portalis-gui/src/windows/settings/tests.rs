use super::{
    can_open_add_dialog, draft_is_dirty, navigation_guard, passwordless_feedback, toggle_help,
    ConnectionField, ConnectionForm, FeedbackKind, Field, NavigationGuard, Section, ServerTab,
    SIDEBAR_GROUPS,
};
use crate::config_store::{ConnectionDraft, OptionsDraft};
use portalis_core::backend_api::BackendPreference;
use portalis_core::config::{AuthBrowser, AuthMethod, ClientOs, ConnectMode, CscMode, OptionField};

#[test]
fn every_option_error_maps_to_a_field_on_its_detail_tab() {
    for (option, field, tab) in [
        (OptionField::HipScript, Field::HipScript, ServerTab::Hip),
        (
            OptionField::Certificate,
            Field::Certificate,
            ServerTab::Authentication,
        ),
        (
            OptionField::SslKey,
            Field::SslKey,
            ServerTab::Authentication,
        ),
        (
            OptionField::ClientVersion,
            Field::ClientVersion,
            ServerTab::Authentication,
        ),
        (OptionField::Mtu, Field::Mtu, ServerTab::Connection),
        (
            OptionField::DpdInterval,
            Field::DpdInterval,
            ServerTab::Connection,
        ),
        (
            OptionField::ReconnectTimeout,
            Field::ReconnectTimeout,
            ServerTab::Connection,
        ),
        (
            OptionField::LocalHostname,
            Field::LocalHostname,
            ServerTab::Connection,
        ),
        (
            OptionField::Interface,
            Field::Interface,
            ServerTab::Connection,
        ),
        (
            OptionField::VpncScript,
            Field::VpncScript,
            ServerTab::Connection,
        ),
        (
            OptionField::ExtraArgs,
            Field::ExtraArgs,
            ServerTab::Connection,
        ),
    ] {
        let mapped = Field::from_connection_field(ConnectionField::Option(option));
        assert!(mapped == field);
        assert_eq!(mapped.tab(), tab);
    }
    let portal = Field::from_connection_field(ConnectionField::Portal);
    assert_eq!(portal, Field::Portal);
    assert_eq!(portal.tab(), ServerTab::Connection);
    let gateway = Field::from_connection_field(ConnectionField::Gateway);
    assert_eq!(gateway, Field::Gateway);
    assert_eq!(gateway.tab(), ServerTab::Connection);
}

#[test]
fn every_field_maps_to_a_detail_tab() {
    for field in Field::ALL {
        let tab = field.tab();
        assert!(
            ServerTab::ALL.contains(&tab),
            "{field:?} maps outside the server detail tabs"
        );
        match field {
            Field::Portal
            | Field::Username
            | Field::Gateway
            | Field::Mtu
            | Field::DpdInterval
            | Field::ReconnectTimeout
            | Field::LocalHostname
            | Field::Interface
            | Field::VpncScript
            | Field::ExtraArgs => assert_eq!(tab, ServerTab::Connection),
            Field::HipScript => assert_eq!(tab, ServerTab::Hip),
            Field::Certificate | Field::SslKey | Field::ClientVersion => {
                assert_eq!(tab, ServerTab::Authentication)
            }
        }
    }
}

const ALL_SECTIONS: [Section; 4] = [
    Section::General,
    Section::Servers,
    Section::Privileges,
    Section::About,
];

#[test]
fn every_section_appears_exactly_once_in_the_sidebar_groups() {
    let mut seen: Vec<Section> = Vec::new();
    for group in &SIDEBAR_GROUPS {
        assert!(!group.sections.is_empty());
        seen.extend_from_slice(group.sections);
    }

    assert_eq!(seen.len(), ALL_SECTIONS.len());
    for section in ALL_SECTIONS {
        let count = seen.iter().filter(|grouped| **grouped == section).count();
        assert_eq!(
            count, 1,
            "{section:?} must appear exactly once in the sidebar"
        );
    }
}

#[test]
fn sidebar_groups_put_settings_in_the_expected_places() {
    assert_eq!(SIDEBAR_GROUPS[0].label, "APP");
    assert_eq!(
        SIDEBAR_GROUPS[0].sections,
        &[Section::General, Section::Servers]
    );

    assert_eq!(SIDEBAR_GROUPS[1].label, "SYSTEM");
    assert_eq!(SIDEBAR_GROUPS[1].sections, &[Section::Privileges]);

    assert_eq!(SIDEBAR_GROUPS[2].label, "");
    assert_eq!(SIDEBAR_GROUPS[2].sections, &[Section::About]);
}

#[test]
fn dirty_draft_guard_confirms_only_an_open_dirty_server() {
    assert_eq!(navigation_guard(true, true), NavigationGuard::Confirm);
    assert_eq!(navigation_guard(true, false), NavigationGuard::Proceed);
    assert_eq!(navigation_guard(false, true), NavigationGuard::Proceed);
    assert_eq!(navigation_guard(false, false), NavigationGuard::Proceed);
}

#[test]
fn add_dialog_waits_for_a_pending_navigation_confirmation() {
    assert!(!can_open_add_dialog(true));
    assert!(can_open_add_dialog(false));
}

#[test]
fn dirty_draft_helper_compares_the_form_with_its_baseline() {
    let baseline = ConnectionDraft {
        portal: "vpn.example.com".to_string(),
        username: "alice".to_string(),
        gateway: String::new(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Auto,
        options: OptionsDraft::default(),
    };
    let form = ConnectionForm::from_draft(baseline.clone());
    assert!(!draft_is_dirty(&form, &baseline));

    let mut edited = baseline.clone();
    edited.portal = "other.example.com".to_string();
    let mut dirty_form = ConnectionForm::from_draft(baseline.clone());
    dirty_form.apply_draft(edited);
    assert!(draft_is_dirty(&dirty_form, &baseline));
}

#[test]
fn passwordless_action_feedback_reports_results() {
    let removed = passwordless_feedback(Ok(()));
    assert_eq!(removed.kind, FeedbackKind::Success);
    assert_eq!(removed.message, "Old sudo rule removed");

    let failed = passwordless_feedback(Err("Cancelled".to_string()));
    assert_eq!(failed.kind, FeedbackKind::Error);
    assert_eq!(failed.message, "Remove old sudo rule: Cancelled");
}

#[test]
fn connection_form_round_trips_every_option() {
    let draft = ConnectionDraft {
        portal: "vpn.example.com".to_string(),
        username: "alice".to_string(),
        gateway: "gw.example.com".to_string(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Gpclient,
        options: OptionsDraft {
            hip: true,
            hip_script: "/opt/hip.sh".to_string(),
            certificate: "/opt/client.pem".to_string(),
            ssl_key: "/opt/client.key".to_string(),
            ignore_tls_errors: true,
            client_version: "6.2.4-49".to_string(),
            mtu: "1400".to_string(),
            dpd_interval: "30".to_string(),
            reconnect_timeout: "120".to_string(),
            no_dtls: true,
            disable_ipv6: true,
            no_xmlpost: true,
            local_hostname: "my-laptop".to_string(),
            interface: "tun0".to_string(),
            vpnc_script: "/usr/libexec/gpclient/vpnc-script".to_string(),
            csc: CscMode::Yes,
            verbose: true,
            browser: AuthBrowser::Firefox,
            fix_openssl: true,
            auth_method: AuthMethod::Password,
            extra_args: "--hidpi".to_string(),
            selected_gateway: "gw.example.com".to_string(),
        },
    };
    let form = ConnectionForm::from_draft(draft.clone());
    assert_eq!(form.draft(), draft);
}

#[test]
fn help_toggle_opens_closes_and_switches_popovers() {
    assert_eq!(toggle_help(None, "first"), Some("first"));
    assert_eq!(toggle_help(Some("first"), "first"), None);
    assert_eq!(toggle_help(Some("first"), "second"), Some("second"));
}

#[test]
fn every_field_has_a_short_label() {
    for field in Field::ALL {
        let label = field.label();
        assert!(!label.is_empty());
        assert!(!label.contains(';'));
        assert!(!label.contains('—'));
    }
}

#[test]
fn fields_shrink_only_when_the_window_is_too_narrow() {
    assert_eq!(super::controls::fitted_field_width(360.0, 1150.0), 360.0);
    assert_eq!(super::controls::fitted_field_width(360.0, 640.0), 284.0);
    assert_eq!(super::controls::fitted_field_width(120.0, 640.0), 120.0);
    assert_eq!(super::controls::fitted_field_width(360.0, 200.0), 120.0);
}
