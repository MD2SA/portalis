use super::*;

#[test]
fn connection_view_reports_the_ad_hoc_connection_in_no_profile_mode() {
    let mut config = Config::default();
    config.set_portal("manual.example.com".to_string());
    config.set_gateway("manual-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.set_username("alice".to_string());
    config.set_backend("gpclient".to_string());

    let view = view(config);
    let draft = view.connection();

    assert!(view.no_profile);
    assert!(view.profile.is_none());
    assert_eq!(view.profile_display(), "No profile");
    assert_eq!(draft.portal, "manual.example.com");
    assert_eq!(draft.username, "alice");
    assert_eq!(draft.gateway, "manual-gw.example.com");
    assert_eq!(draft.mode, ConnectMode::Gateway);
    assert_eq!(draft.client_os, ClientOs::Windows);
    assert_eq!(draft.backend, BackendPreference::Gpclient);
}

#[test]
fn apply_connection_in_no_profile_mode_updates_manual_without_creating_profiles() {
    let mut config = Config::default();

    apply_connection(&mut config, &draft(" https://vpn.example.com/ ")).unwrap();

    assert!(config.is_no_profile());
    assert!(config.no_profile);
    assert!(config.profiles.is_empty());
    let manual = config.manual.as_ref().expect("manual connection created");
    assert_eq!(manual.portal, "vpn.example.com");
    assert_eq!(manual.gateway, "gw.example.com");
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Windows);
    assert_eq!(manual.backend, "gpclient");
    assert_eq!(config.portal(), "vpn.example.com");
}

#[test]
fn save_home_connection_detaches_from_the_active_profile_and_preserves_it() {
    let mut config = profile_config();
    config.set_gateway("old-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("old-user".to_string());
    config.set_backend("official".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) =
        store_with_notice(config, Some("migrated legacy settings".to_string()));

    let edit = ConnectionDraft {
        portal: " https://new.example.com/ ".to_string(),
        username: " new-user ".to_string(),
        gateway: " https://new-gw.example.com/ ".to_string(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Auto,
        options: Default::default(),
    };
    store.save_home_connection(&edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    assert!(store.view().no_profile);
    assert!(store.view().profile.is_none());
    assert_eq!(store.notice(), Some("migrated legacy settings"));
    let connection = store.connection();
    assert_eq!(connection.portal, "new.example.com");
    assert_eq!(connection.gateway, "new-gw.example.com");
    assert_eq!(connection.username, "new-user");
    assert_eq!(connection.mode, ConnectMode::Portal);
    assert_eq!(connection.client_os, ClientOs::Linux);
    assert_eq!(connection.backend, BackendPreference::Auto);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.is_no_profile());
    assert!(saved.active_profile().is_none());
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "new.example.com");
    assert_eq!(manual.gateway, "new-gw.example.com");
    assert_eq!(manual.username, "new-user");
    assert_eq!(manual.mode, ConnectMode::Portal);
    assert_eq!(manual.client_os, ClientOs::Linux);
    assert_eq!(manual.backend, "auto");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn subsequent_home_edits_update_manual_without_touching_saved_profiles() {
    let (mut store, backend) = store(profile_config());
    let profile_before = backend.config().profiles[0].clone();

    store
        .save_home_connection(&draft("first.example.com"))
        .unwrap();
    let mut second = ConnectionDraft {
        portal: " second.example.com ".to_string(),
        username: " bob ".to_string(),
        gateway: String::new(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Mac,
        backend: BackendPreference::Official,
        options: Default::default(),
    };
    store.save_home_connection(&second).unwrap();

    second.portal = "second.example.com".to_string();
    second.username = "bob".to_string();
    assert_eq!(store.revision(), 2);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    assert_eq!(store.connection(), second);

    let saved = backend.config();
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert!(saved.no_profile);
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "second.example.com");
    assert_eq!(manual.username, "bob");
    assert_eq!(manual.gateway, "");
    assert_eq!(manual.mode, ConnectMode::Portal);
    assert_eq!(manual.client_os, ClientOs::Mac);
    assert_eq!(manual.backend, "official");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn select_no_profile_seeds_manual_only_when_absent_and_is_idempotent() {
    let mut config = profile_config();
    config.set_gateway("gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("old-user".to_string());
    config.set_backend("gpclient".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    store.select_no_profile().unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let connection = store.connection();
    assert_eq!(connection.portal, "vpn.example.com");
    assert_eq!(connection.gateway, "gw.example.com");
    assert_eq!(connection.username, "old-user");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Mac);
    assert_eq!(connection.backend, BackendPreference::Gpclient);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.active_profile().is_none());
    assert_eq!(saved.profiles.len(), 1);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert_eq!(saved.manual, Some(ManualConnection::from(&profile_before)));

    store.select_no_profile().unwrap();
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn select_no_profile_preserves_existing_manual_values() {
    let mut config = profile_config();
    let profile_before = config.profiles[0].clone();
    let custom = ManualConnection {
        portal: "manual.example.com".to_string(),
        gateway: "manual-gw.example.com".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Windows,
        username: "manual-user".to_string(),
        backend: "gpclient".to_string(),
        ..ManualConnection::default()
    };
    config.manual = Some(custom.clone());
    let (mut store, backend) = store(config);

    store.select_no_profile().unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    let connection = store.connection();
    assert_eq!(connection.portal, "manual.example.com");
    assert_eq!(connection.gateway, "manual-gw.example.com");
    assert_eq!(connection.username, "manual-user");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Windows);
    assert_eq!(connection.backend, BackendPreference::Gpclient);
    let saved = backend.config();
    assert_eq!(saved.manual, Some(custom));
    assert_profile_eq(&saved.profiles[0], &profile_before);
}

#[test]
fn selecting_a_saved_profile_restores_it_and_no_profile_restores_manual() {
    let mut config = profile_config();
    config.set_gateway("work-gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("work-user".to_string());
    config.set_backend("official".to_string());
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    let edit = ConnectionDraft {
        portal: "manual.example.com".to_string(),
        username: "manual-user".to_string(),
        gateway: String::new(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        backend: BackendPreference::Gpclient,
        options: Default::default(),
    };
    store.save_home_connection(&edit).unwrap();
    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());

    store.select_profile("work").unwrap();
    assert_eq!(store.revision(), 2);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    let profile_connection = store.connection();
    assert_eq!(profile_connection.portal, "vpn.example.com");
    assert_eq!(profile_connection.gateway, "work-gw.example.com");
    assert_eq!(profile_connection.username, "work-user");
    assert_eq!(profile_connection.mode, ConnectMode::Gateway);
    assert_eq!(profile_connection.client_os, ClientOs::Mac);
    assert_eq!(profile_connection.backend, BackendPreference::Official);
    let saved = backend.config();
    assert!(!saved.no_profile);
    assert_eq!(saved.active, "work");
    assert_profile_eq(&saved.profiles[0], &profile_before);
    let manual = saved.manual.clone().expect("manual values preserved");
    assert_eq!(manual.portal, "manual.example.com");
    assert_eq!(manual.username, "manual-user");

    store.select_no_profile().unwrap();
    assert_eq!(store.revision(), 3);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let manual_connection = store.connection();
    assert_eq!(manual_connection.portal, "manual.example.com");
    assert_eq!(manual_connection.gateway, "");
    assert_eq!(manual_connection.username, "manual-user");
    assert_eq!(manual_connection.mode, ConnectMode::Portal);
    assert_eq!(manual_connection.client_os, ClientOs::Linux);
    assert_eq!(manual_connection.backend, BackendPreference::Gpclient);
    let saved = backend.config();
    assert!(saved.no_profile);
    assert_eq!(saved.manual, Some(manual));
    assert_profile_eq(&saved.profiles[0], &profile_before);
}

#[test]
fn save_connection_edits_manual_in_no_profile_mode() {
    let (mut store, backend) = store(Config::default());

    store
        .save_connection(&draft(" https://manual.example.com/ "))
        .unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.profile_display(), "No profile");
    let connection = store.connection();
    assert_eq!(connection.portal, "manual.example.com");
    assert_eq!(connection.gateway, "gw.example.com");
    assert_eq!(connection.username, "alice");
    assert_eq!(connection.mode, ConnectMode::Gateway);
    assert_eq!(connection.client_os, ClientOs::Windows);
    assert_eq!(connection.backend, BackendPreference::Gpclient);

    let saved = backend.config();
    assert!(saved.no_profile);
    assert!(saved.profiles.is_empty());
    let manual = saved.manual.expect("manual connection persisted");
    assert_eq!(manual.portal, "manual.example.com");
    assert_eq!(manual.gateway, "gw.example.com");
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Windows);
    assert_eq!(manual.backend, "gpclient");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn no_profile_validation_and_failed_saves_leave_state_untouched() {
    let (mut store, backend) = store(Config::default());
    store
        .save_connection(&draft("initial.example.com"))
        .unwrap();
    let connection_before = store.connection();
    let config_before = backend.config();

    let mut invalid_portal = draft("https://");
    invalid_portal.mode = ConnectMode::Portal;
    let error = store.save_connection(&invalid_portal).unwrap_err();
    assert!(error.contains("Portal cannot be empty"), "{error}");
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection(), connection_before);
    assert_eq!(backend.config().manual, config_before.manual);
    assert!(store.is_no_profile());

    backend.set_fail_saves(true);
    let error = store
        .save_connection(&draft("changed.example.com"))
        .unwrap_err();
    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection(), connection_before);
    assert_eq!(backend.config().manual, config_before.manual);
    assert!(store.is_no_profile());
}

#[test]
fn home_connection_validation_and_failed_saves_keep_the_saved_profile() {
    let (mut store, backend) = store(profile_config());
    let config_before = backend.config();

    let mut invalid = draft("https://");
    invalid.gateway = "https://".to_string();
    let error = store.save_home_connection(&invalid).unwrap_err();
    assert!(error.contains("Gateway cannot be empty"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");

    backend.set_fail_saves(true);
    let error = store
        .save_home_connection(&draft("changed.example.com"))
        .unwrap_err();
    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    let config_after = backend.config();
    assert!(!config_after.no_profile);
    assert!(config_after.manual.is_none());
    assert_eq!(config_after.manual, config_before.manual);
    assert_eq!(config_after.profiles.len(), 1);
    assert_profile_eq(&config_after.profiles[0], &config_before.profiles[0]);
}

#[test]
fn failed_select_no_profile_leaves_the_active_profile_untouched() {
    let (mut store, backend) = store(profile_config());
    backend.set_fail_saves(true);

    let error = store.select_no_profile().unwrap_err();

    assert!(error.contains("Could not save config"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert!(!backend.config().no_profile);
    assert!(backend.config().manual.is_none());
}

#[test]
fn no_profile_manual_survives_reloading_from_the_backend() {
    let backend = MemoryBackend::new(Config::default(), None);
    let mut store = ConfigStore::with_backend(Arc::new(backend.clone()));

    store
        .save_home_connection(&draft("manual.example.com"))
        .unwrap();
    let expected = store.connection();

    let reloaded = ConfigStore::with_backend(Arc::new(backend.clone()));
    assert!(reloaded.is_no_profile());
    assert_eq!(reloaded.profile_display(), "No profile");
    assert_eq!(reloaded.connection(), expected);
    assert!(backend.config().no_profile);
    assert!(backend.config().profiles.is_empty());
    assert_eq!(backend.saves(), 1);
}

#[test]
fn set_home_mode_detaches_a_saved_profile_without_validation() {
    let mut config = profile_config();
    config.set_mode(ConnectMode::Portal);
    let profile_before = config.profiles[0].clone();
    let (mut store, backend) = store(config);

    store.set_home_mode(ConnectMode::Gateway).unwrap();

    assert_eq!(store.revision(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.connection().mode, ConnectMode::Gateway);
    let saved = backend.config();
    assert!(saved.no_profile);
    assert_profile_eq(&saved.profiles[0], &profile_before);
    assert_eq!(saved.manual.unwrap().mode, ConnectMode::Gateway);

    let (mut store, backend) = store_with_notice(profile_config(), None);
    store.set_home_mode(ConnectMode::Portal).unwrap();
    assert_eq!(store.revision(), 0);
    assert!(!store.is_no_profile());
    assert_eq!(backend.saves(), 0);
}

#[test]
fn settings_can_save_a_gateway_only_connection_without_a_portal() {
    let (mut store, backend) = store(Config::default());
    let mut draft = ConnectionDraft {
        portal: String::new(),
        username: "alice".to_string(),
        gateway: " https://gw.example.com/ ".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Windows,
        backend: BackendPreference::Gpclient,
        options: Default::default(),
    };

    store.save_connection(&draft).unwrap();
    assert_eq!(store.connection().gateway, "gw.example.com");
    assert_eq!(store.connection().username, "alice");
    assert_eq!(backend.saves(), 1);

    draft.username = "bob".to_string();
    store.save_connection(&draft).unwrap();
    assert_eq!(store.connection().username, "bob");
    assert_eq!(store.connection().gateway, "gw.example.com");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn fresh_gateway_connection_can_switch_mode_and_enter_gateway_only_address() {
    let (mut store, backend) = store(Config::default());

    store.set_home_mode(ConnectMode::Gateway).unwrap();
    assert!(store.is_no_profile());
    assert_eq!(store.connection().mode, ConnectMode::Gateway);
    assert!(store.connection().portal.is_empty());

    let mut entry = store.connection();
    entry.gateway = " https://gw.example.com/ ".to_string();
    store.save_home_connection(&entry).unwrap();

    assert_eq!(store.connection().gateway, "gw.example.com");
    assert!(store.connection().portal.is_empty());
    assert_eq!(backend.config().manual.unwrap().gateway, "gw.example.com");
}
