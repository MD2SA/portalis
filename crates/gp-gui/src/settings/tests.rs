use super::{ConnectionField, Field, Section, SectionAccess};
use portalis_vpn::config::OptionField;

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
