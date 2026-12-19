use super::*;
use portalis_vpn::config::Profile;

fn config_with_profiles() -> Config {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config
        .add_profile("home".to_string(), "https://home.example.com".to_string())
        .unwrap();
    assert!(config.select_profile("work"));
    config
}

#[test]
fn entries_keep_config_order_and_mark_the_active_profile() {
    let entries = ServerEntry::from_config(&config_with_profiles());

    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].name, "work");
    assert!(entries[0].active);
    assert_eq!(entries[0].portal.as_deref(), Some("vpn.example.com"));
    assert_eq!(entries[0].mode, ConnectMode::Portal);
    assert_eq!(entries[0].backend, "auto");

    assert_eq!(entries[1].name, "home");
    assert!(!entries[1].active);
    assert_eq!(
        entries[1].portal.as_deref(),
        Some("https://home.example.com")
    );
}

#[test]
fn entries_report_a_missing_portal_and_empty_backend() {
    let mut config = Config::default();
    let mut profile = Profile::new("empty");
    profile.backend = "   ".to_string();
    profile.portal = "  ".to_string();
    config.profiles.push(profile);
    config.active = "empty".to_string();
    config.no_profile = false;

    let entries = ServerEntry::from_config(&config);

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].portal, None);
    assert_eq!(entries[0].backend, "auto");
    assert!(entries[0].active);
}

#[test]
fn entries_mark_no_saved_profile_active_in_no_profile_mode() {
    let mut config = config_with_profiles();
    assert!(entries_active(&config) == vec![true, false]);

    config.no_profile = true;
    assert!(config.is_no_profile());
    let entries = ServerEntry::from_config(&config);
    assert!(entries.iter().all(|entry| !entry.active));
}

fn entries_active(config: &Config) -> Vec<bool> {
    ServerEntry::from_config(config)
        .into_iter()
        .map(|entry| entry.active)
        .collect()
}

#[test]
fn footer_explains_activation_and_the_disconnect_rule() {
    let connected = footer_message(true);
    assert!(connected.contains("next connection"), "{connected}");
    assert!(
        connected.contains("disconnect to edit servers"),
        "{connected}"
    );
    assert!(!connected.contains("reconnect"), "{connected}");

    let idle = footer_message(false);
    assert!(idle.contains("updates Home"), "{idle}");
    assert!(idle.contains("open a server to edit"), "{idle}");
    assert!(idle.contains("Add"), "{idle}");
}

#[test]
fn delete_notice_reports_no_profile_when_it_is_active() {
    assert_eq!(
        delete_notice("work", "home", true),
        "Deleted 'work'. No profile remains active."
    );
    assert_eq!(
        delete_notice("work", "home", false),
        "Deleted 'work'. Active server is now 'home'."
    );
}

#[test]
fn editing_is_blocked_only_while_connected() {
    assert_eq!(edit_block_message(true), Some(CONNECTED_EDIT_NOTICE));
    assert!(CONNECTED_EDIT_NOTICE.contains("Disconnect"));
    assert_eq!(edit_block_message(false), None);
}

#[test]
fn only_validation_errors_mark_the_name_field() {
    assert!(name_error("Server name cannot be empty."));
    assert!(name_error("Server 'work' already exists."));
    assert!(!name_error("Could not save config: permission denied"));
}

#[test]
fn deleting_is_blocked_for_the_last_profile_and_prefers_the_connected_rule() {
    assert_eq!(
        delete_block_message(false, 1),
        Some(LAST_PROFILE_ERROR),
        "the last profile must stay"
    );
    assert_eq!(delete_block_message(false, 0), Some(LAST_PROFILE_ERROR));
    assert_eq!(delete_block_message(false, 2), None);
    assert_eq!(
        delete_block_message(true, 1),
        Some(CONNECTED_EDIT_NOTICE),
        "disconnecting is the first fix when connected"
    );
}

#[test]
fn add_form_draft_captures_typed_values() {
    let mut form = ProfileForm::add();
    form.name.insert("lab");
    form.portal.insert("https://lab.example.com/");

    let draft = form.draft();

    assert_eq!(draft.mode, FormMode::Add);
    assert_eq!(draft.target, "");
    assert_eq!(draft.name, "lab");
    assert_eq!(draft.portal, "https://lab.example.com/");
}

#[test]
fn rename_form_prefills_target_and_name() {
    let form = ProfileForm::rename("work");
    let draft = form.draft();

    assert_eq!(draft.mode, FormMode::Rename);
    assert_eq!(draft.target, "work");
    assert_eq!(draft.name, "work");
    assert_eq!(draft.portal, "");
    assert!(form.error.is_none());
}
