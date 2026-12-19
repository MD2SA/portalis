use super::{
    passwordless_feedback, ConnectionField, FeedbackKind, Field, Section, SectionAccess,
    SIDEBAR_GROUPS,
};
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
fn only_profile_pages_are_editable_drafts() {
    let editable = [
        Section::Connection,
        Section::Authentication,
        Section::Hip,
        Section::Tls,
    ];
    for section in editable {
        assert_eq!(section.access(), SectionAccess::Editable);
    }

    for section in Section::ALL {
        if !editable.contains(&section) {
            assert_eq!(
                section.access(),
                SectionAccess::ReadOnly,
                "{} must not edit a profile draft",
                section.label()
            );
        }
    }
}

#[test]
fn every_section_appears_exactly_once_in_the_sidebar_groups() {
    let mut seen: Vec<Section> = Vec::new();
    for group in &SIDEBAR_GROUPS {
        assert!(!group.sections.is_empty());
        seen.extend_from_slice(group.sections);
    }

    assert_eq!(seen.len(), Section::ALL.len());
    for section in Section::ALL {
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

    assert_eq!(SIDEBAR_GROUPS[1].label, "PROFILE");
    assert!(SIDEBAR_GROUPS[1].profile_scoped);
    assert_eq!(
        SIDEBAR_GROUPS[1].sections,
        &[
            Section::Connection,
            Section::Authentication,
            Section::Hip,
            Section::Tls
        ]
    );

    assert_eq!(SIDEBAR_GROUPS[2].label, "SYSTEM");
    assert_eq!(SIDEBAR_GROUPS[2].sections, &[Section::Privileges]);

    assert_eq!(SIDEBAR_GROUPS[3].label, "");
    assert_eq!(SIDEBAR_GROUPS[3].sections, &[Section::About]);
}

#[test]
fn every_field_maps_to_an_editable_sidebar_page() {
    let editable = [
        Section::Connection,
        Section::Authentication,
        Section::Hip,
        Section::Tls,
    ];
    let profile_pages = SIDEBAR_GROUPS
        .iter()
        .find(|group| group.profile_scoped)
        .expect("profile group exists")
        .sections;
    for field in Field::ALL {
        let section = field.section();
        assert!(
            editable.contains(&section),
            "{field:?} maps outside the profile pages"
        );
        assert!(
            profile_pages.contains(&section),
            "{field:?} maps outside the PROFILE sidebar group"
        );
    }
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
    let form = super::ConnectionForm::from_draft(draft.clone());
    assert_eq!(form.draft(), draft);
}
