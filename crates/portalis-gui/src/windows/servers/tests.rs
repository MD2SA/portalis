use super::list::server_row_label;
use super::*;
use portalis_core::config::{AuthMethod, Profile};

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
        "Deleted 'work'. Home now uses No profile."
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
fn add_form_draft_captures_typed_values() {
    let mut form = ServerForm::add();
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
    let form = ServerForm::rename("work");
    let draft = form.draft();

    assert_eq!(draft.mode, FormMode::Rename);
    assert_eq!(draft.target, "work");
    assert_eq!(draft.name, "work");
    assert_eq!(draft.portal, "");
    assert!(form.error.is_none());
}

fn organisation(address: &str) -> portalis_core::organisations::Organisation {
    portalis_core::organisations::all()
        .iter()
        .find(|organisation| organisation.address == address)
        .unwrap()
        .clone()
}

#[test]
fn picking_a_gateway_organisation_fills_name_address_and_profile_mode_sign_in() {
    let mut form = ServerForm::add();
    let config = Config::default();
    let iscte = organisation("vpn.iscte-iul.pt");

    form.pick_organisation(&iscte, &config);
    let draft = form.draft();

    assert_eq!(draft.name, "Iscte - Instituto Universitário de Lisboa");
    assert_eq!(draft.portal, "vpn.iscte-iul.pt");
    assert_eq!(draft.organisation.as_ref(), Some(&iscte));

    let mut profile = Profile::new("iscte");
    iscte.apply_to_profile(&mut profile);
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert_eq!(profile.gateway, "vpn.iscte-iul.pt");
    assert_eq!(profile.portal, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Sso);
}

#[test]
fn picking_a_portal_password_organisation_fills_name_address_and_profile_sign_in() {
    let mut form = ServerForm::add();
    let config = Config::default();
    let uab = organisation("vpn.uab.pt");

    form.pick_organisation(&uab, &config);
    let draft = form.draft();

    assert_eq!(draft.name, "Universidade Aberta");
    assert_eq!(draft.portal, "vpn.uab.pt");
    assert_eq!(draft.organisation.as_ref(), Some(&uab));

    let mut profile = Profile::new("uab");
    uab.apply_to_profile(&mut profile);
    assert_eq!(profile.mode, ConnectMode::Portal);
    assert_eq!(profile.portal, "vpn.uab.pt");
    assert_eq!(profile.gateway, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Password);
}

#[test]
fn picking_an_existing_organisation_name_uses_the_unique_name_logic() {
    let mut config = Config::default();
    let iscte = organisation("vpn.iscte-iul.pt");
    config
        .add_profile(iscte.name.clone(), "existing.example.com".to_string())
        .unwrap();
    let expected = config.unique_profile_name();
    let mut form = ServerForm::add();

    form.pick_organisation(&iscte, &config);

    assert_eq!(form.draft().name, expected);
    assert_ne!(form.draft().name, iscte.name);
}

#[test]
fn editing_the_address_after_picking_clears_hidden_organisation_settings() {
    let mut form = ServerForm::add();
    let config = Config::default();
    let iscte = organisation("vpn.iscte-iul.pt");
    form.pick_organisation(&iscte, &config);

    form.edit_address(|input| {
        input.backspace();
        input.insert("x");
    });
    let draft = form.draft();

    assert_eq!(draft.portal, "vpn.iscte-iul.px");
    assert!(draft.organisation.is_none());

    let uab = organisation("vpn.uab.pt");
    form.pick_organisation(&uab, &config);
    form.edit_address(|input| input.insert("x"));
    let draft = form.draft();
    assert_eq!(draft.portal, "vpn.uab.ptx");
    assert!(draft.organisation.is_none());
}

#[test]
fn organisation_selection_moves_within_the_result_bounds() {
    let mut form = ServerForm::add();

    form.move_selection(-1, 0);
    assert_eq!(form.organisation_selected, 0);
    form.move_selection(1, 3);
    assert_eq!(form.organisation_selected, 1);
    form.move_selection(1, 3);
    assert_eq!(form.organisation_selected, 2);
    form.move_selection(1, 3);
    assert_eq!(form.organisation_selected, 2);
    form.move_selection(-1, 3);
    assert_eq!(form.organisation_selected, 1);

    form.edit_search_text(|input| input.insert("iscte"));
    assert_eq!(form.organisation_selected, 0);
}

#[test]
fn moving_the_search_cursor_keeps_the_selected_row_until_text_changes() {
    let mut form = ServerForm::add();
    form.move_selection(1, 5);
    form.move_selection(1, 5);
    assert_eq!(form.organisation_selected, 2);

    form.move_search_cursor(|input| input.move_left());
    assert_eq!(form.organisation_selected, 2);
    form.move_search_cursor(|input| input.move_right());
    assert_eq!(form.organisation_selected, 2);
    form.move_search_cursor(|input| input.cursor = 0);
    assert_eq!(form.organisation_selected, 2);
    form.move_search_cursor(|input| input.cursor = input.value.len());
    assert_eq!(form.organisation_selected, 2);

    form.edit_search_text(|input| input.backspace());
    assert_eq!(form.organisation_selected, 2);
    form.edit_search_text(|input| input.insert("iscte"));
    assert_eq!(form.organisation_selected, 0);
}

#[test]
fn server_row_label_reports_active_state_and_mode() {
    let entries = ServerEntry::from_config(&config_with_profiles());
    assert_eq!(
        server_row_label(&entries[0], "vpn.example.com"),
        "Active. work. Portal mode. vpn.example.com. Backend auto. Open to edit."
    );
    assert_eq!(
        server_row_label(&entries[1], "https://home.example.com"),
        "home. Portal mode. https://home.example.com. Backend auto. Open to edit."
    );
}

#[test]
fn the_organisation_list_opens_while_typing_and_closes_after_a_pick() {
    let mut form = ServerForm::add();
    assert!(!form.organisations_open);

    form.edit_search_text(|input| input.insert("iscte"));
    assert!(form.organisations_open);
    form.edit_search_text(|input| input.set(String::new()));
    assert!(!form.organisations_open);

    form.organisations_open = true;
    form.pick_organisation(&organisation("vpn.iscte-iul.pt"), &Config::default());
    assert!(!form.organisations_open);
    assert!(form.organisation_search.value.is_empty());
}
