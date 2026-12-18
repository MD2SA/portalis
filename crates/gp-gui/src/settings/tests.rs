use super::{
    scroll_offset_for_caret, ConnectionField, Field, Section, SectionAccess, TextField, CARET_WIDTH,
};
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
fn text_field_edits_at_the_cursor() {
    let mut field = TextField::new("ab".to_string());

    field.move_left();
    field.insert("X");
    assert_eq!(field.value, "aXb");
    assert_eq!(field.cursor, 2);

    field.backspace();
    assert_eq!(field.value, "ab");
    assert_eq!(field.cursor, 1);

    field.delete();
    assert_eq!(field.value, "a");
    assert_eq!(field.cursor, 1);

    field.move_left();
    field.backspace();
    assert_eq!(field.value, "a");
    assert_eq!(field.cursor, 0);
}

#[test]
fn text_field_keeps_utf8_boundaries() {
    let mut field = TextField::new("é🙂".to_string());

    field.backspace();
    assert_eq!(field.value, "é");
    assert_eq!(field.cursor, 2);

    field.backspace();
    assert_eq!(field.value, "");
    assert_eq!(field.cursor, 0);

    field.insert("漢");
    assert_eq!(field.value, "漢");
    assert_eq!(field.cursor, 3);
}

#[test]
fn text_field_paste_flattens_control_characters() {
    let mut field = TextField::new(String::new());

    field.insert("a\nb\tc\r");
    assert_eq!(field.value, "a b c ");
    assert_eq!(field.cursor, field.value.len());
}

#[test]
fn text_field_scrolls_to_keep_the_caret_visible() {
    assert_eq!(scroll_offset_for_caret(24.0, 24.0, 100.0), 0.0);
    assert_eq!(scroll_offset_for_caret(98.0, 98.0, 100.0), 0.0);
    assert_eq!(scroll_offset_for_caret(0.0, 240.0, 100.0), 0.0);

    let end = scroll_offset_for_caret(240.0, 240.0, 100.0);
    assert!(end > 0.0, "{end}");
    let visible_caret = 240.0 - end;
    assert!((0.0..=100.0).contains(&visible_caret), "{visible_caret}");
    assert!(visible_caret + CARET_WIDTH <= 100.0, "{visible_caret}");

    let middle = scroll_offset_for_caret(120.0, 240.0, 100.0);
    assert!(middle > 0.0 && middle < end, "{middle}");
    let visible_middle = 120.0 - middle;
    assert!((0.0..=100.0).contains(&visible_middle), "{visible_middle}");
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

    assert_eq!(Section::About.access(), SectionAccess::ReadOnly);
    assert_eq!(
        Section::About.access().footer_message(),
        "Read-only in this wave"
    );

    for section in [Section::General, Section::License] {
        assert_eq!(section.access(), SectionAccess::Planned);
        assert_eq!(section.access().sidebar_label(), "Planned for a later wave");
        assert!(section
            .access()
            .footer_message()
            .contains("Planned for a later wave"));
    }
}
