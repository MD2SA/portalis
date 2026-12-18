use super::{passwordless_feedback, ConnectionField, FeedbackKind, Field, Section, SectionAccess};
use crate::config::{ConnectionDraft, OptionsDraft};
use portalis_vpn::client::BackendPreference;
use portalis_vpn::config::{AuthBrowser, AuthMethod, ClientOs, ConnectMode, CscMode, OptionField};

#[test]
fn every_option_error_maps_to_a_field_on_its_page() {
    for (option, field, section) in [
        (OptionField::HipScript, Field::HipScript, Section::Hip),
        (
            OptionField::Certificate,
            Field::Certificate,
            Section::Authentication,
        ),
        (OptionField::SslKey, Field::SslKey, Section::Authentication),
        (
            OptionField::ClientVersion,
            Field::ClientVersion,
            Section::Authentication,
        ),
        (OptionField::Mtu, Field::Mtu, Section::Connection),
        (
            OptionField::DpdInterval,
            Field::DpdInterval,
            Section::Connection,
        ),
        (
            OptionField::ReconnectTimeout,
            Field::ReconnectTimeout,
            Section::Connection,
        ),
        (
            OptionField::LocalHostname,
            Field::LocalHostname,
            Section::Connection,
        ),
        (
            OptionField::Interface,
            Field::Interface,
            Section::Connection,
        ),
        (
            OptionField::VpncScript,
            Field::VpncScript,
            Section::Connection,
        ),
        (
            OptionField::ExtraArgs,
            Field::ExtraArgs,
            Section::Connection,
        ),
    ] {
        let mapped = Field::from_connection_field(ConnectionField::Option(option));
        assert!(mapped == field);
        assert!(mapped.section() == section);
    }
    assert!(Field::from_connection_field(ConnectionField::Portal) == Field::Portal);
}

#[test]
fn only_profile_pages_advertise_an_editable_config() {
    let editable = [
        Section::Connection,
        Section::Hip,
        Section::Authentication,
        Section::Tls,
    ];
    for section in editable {
        assert_eq!(section.access(), SectionAccess::Editable);
    }
    assert_eq!(
        SectionAccess::Editable.sidebar_label(),
        "Real config · editable"
    );

    for section in Section::ALL {
        if !editable.contains(&section) {
            assert_ne!(section.access(), SectionAccess::Editable);
            assert_ne!(
                section.access().sidebar_label(),
                "Real config · editable",
                "{} must not look editable",
                section.label()
            );
        }
    }

    assert_eq!(SectionAccess::ReadOnly.sidebar_label(), "No profile edits");
    for section in [Section::General, Section::License, Section::About] {
        assert_eq!(section.access(), SectionAccess::ReadOnly);
        assert_ne!(
            section.access().sidebar_label(),
            "Real config · editable",
            "{} must not look editable",
            section.label()
        );
        assert!(section
            .access()
            .footer_message()
            .contains("does not edit the active connection profile"));
    }
}

#[test]
fn passwordless_action_feedback_reports_results() {
    let enabled = passwordless_feedback(true, Ok(()));
    assert_eq!(enabled.kind, FeedbackKind::Success);
    assert_eq!(enabled.message, "Passwordless connect enabled");

    let disabled = passwordless_feedback(false, Ok(()));
    assert_eq!(disabled.kind, FeedbackKind::Success);
    assert_eq!(disabled.message, "Passwordless connect disabled");

    let failed = passwordless_feedback(true, Err("Cancelled".to_string()));
    assert_eq!(failed.kind, FeedbackKind::Error);
    assert_eq!(failed.message, "Passwordless connect: Cancelled");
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
            extra_args: "--some-flag".to_string(),
            selected_gateway: "gw.example.com".to_string(),
        },
    };
    let form = super::ConnectionForm::from_draft(draft.clone());
    assert_eq!(form.draft(), draft);
}
