use super::*;

#[test]
fn save_manual_as_profile_creates_and_activates_a_profile() {
    let (mut store, backend) = store(Config::default());
    let mut manual = draft("vpn.example.com");
    manual.mode = ConnectMode::Portal;
    manual.options.no_dtls = true;
    store.save_connection(&manual).unwrap();
    assert!(store.is_no_profile());

    store.save_manual_as_profile("office").unwrap();
    assert!(!store.is_no_profile());
    assert_eq!(store.profile_display(), "office");
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.portal, "vpn.example.com");
    assert!(profile.options.no_dtls);

    let revision = store.revision();
    assert!(store.save_manual_as_profile("other").is_err());
    assert_eq!(store.revision(), revision);
}

#[test]
fn select_profile_activates_and_persists_a_saved_profile() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert_eq!(config.active, "other");
    let (mut store, backend) = store(config);

    store.select_profile("work").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "work");
    assert_eq!(backend.saves(), 1);
    let active = backend.config().active_profile().cloned().unwrap();
    assert_eq!(active.portal, "vpn.example.com");
}

#[test]
fn select_profile_rejects_an_unknown_name_without_writing() {
    let (mut store, backend) = store(profile_config());

    let error = store.select_profile("missing").unwrap_err();

    assert!(error.contains("not found"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().active, "work");
}

#[test]
fn select_profile_bumps_the_revision_on_every_successful_switch() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    store.select_profile("work").unwrap();
    assert_eq!(store.revision(), 1);
    store.select_profile("other").unwrap();

    assert_eq!(store.revision(), 2);
    assert_eq!(store.profile_display(), "other");
    assert_eq!(store.connection().portal, "other.example.com");
    assert_eq!(backend.config().active, "other");
    assert_eq!(backend.saves(), 2);
}

#[test]
fn add_profile_normalizes_persists_and_activates_the_new_profile() {
    let (mut store, backend) = store(profile_config());

    store
        .add_profile(" lab ", " https://lab.example.com/ ")
        .unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "lab");
    assert_eq!(store.connection().portal, "lab.example.com");
    assert_eq!(store.connection().backend, BackendPreference::Auto);

    let saved = backend.config();
    assert_eq!(saved.active, "lab");
    assert_eq!(saved.profiles.len(), 2);
    let added = saved.active_profile().unwrap();
    assert_eq!(added.name, "lab");
    assert_eq!(added.portal, "lab.example.com");
    assert_eq!(added.mode, ConnectMode::Portal);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn add_profile_allows_an_empty_portal() {
    let (mut store, backend) = store(profile_config());

    store.add_profile("new", "").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "new");
    assert_eq!(store.connection().portal, "");
    assert_eq!(backend.config().active_profile().unwrap().portal, "");
}

#[test]
fn add_profile_rejects_invalid_names_without_writing() {
    let (mut store, backend) = store(profile_config());

    for name in ["", "   "] {
        let error = store.add_profile(name, "vpn.example.com").unwrap_err();
        assert!(error.contains("Server name cannot be empty"), "{error}");
    }

    let error = store.add_profile(" work ", "vpn.example.com").unwrap_err();
    assert!(error.contains("already exists"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 1);
}

#[test]
fn rename_profile_updates_the_active_name_and_persists_it() {
    let (mut store, backend) = store(profile_config());

    store.rename_profile("work", " office ").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "office");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "office");
    assert_eq!(backend.config().profiles[0].name, "office");
    assert_eq!(backend.saves(), 1);
}

#[test]
fn rename_profile_rejects_invalid_names_without_writing() {
    let (mut store, backend) = store(profile_config());

    let error = store.rename_profile("work", "  ").unwrap_err();
    assert!(error.contains("Server name cannot be empty"), "{error}");

    let error = store.rename_profile("missing", "other").unwrap_err();
    assert!(error.contains("not found"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 1);
}

#[test]
fn rename_profile_rejects_a_duplicate_name_without_writing() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    let error = store.rename_profile("work", "other").unwrap_err();

    assert!(error.contains("already exists"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "other");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
}

#[test]
fn deleting_the_last_profile_leaves_no_profile_after_a_reload() {
    let (mut store, backend) = store(profile_config());

    store.delete_profile("work").unwrap();

    assert!(store.is_no_profile());
    assert_eq!(store.connection().portal, "");
    assert_eq!(backend.saves(), 1);

    let reloaded = ConfigStore::with_backend(Arc::new(backend.clone()));
    assert!(reloaded.is_no_profile());
    assert!(reloaded.config().profiles.is_empty());
}

#[test]
fn delete_profile_removes_a_profile_and_selects_the_first_remaining() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);
    assert_eq!(store.profile_display(), "home");

    store.delete_profile("home").unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection().portal, "vpn.example.com");
    assert_eq!(backend.config().active, "work");
    assert_eq!(backend.config().profiles.len(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn delete_profile_rejects_an_unknown_name_without_writing() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);

    let error = store.delete_profile("missing").unwrap_err();

    assert!(error.contains("not found"), "{error}");
    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "home");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
}

#[test]
fn failed_profile_writes_keep_the_snapshot_and_revision() {
    let mut config = profile_config();
    config
        .add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    let (mut store, backend) = store(config);
    backend.set_fail_saves(true);

    for error in [
        store.add_profile("lab", "lab.example.com").unwrap_err(),
        store.rename_profile("work", "office").unwrap_err(),
        store.delete_profile("home").unwrap_err(),
    ] {
        assert!(error.contains("Could not save config"), "{error}");
    }

    assert_eq!(store.revision(), 0);
    assert_eq!(store.profile_display(), "home");
    assert_eq!(store.connection().portal, "home.example.com");
    assert_eq!(backend.saves(), 0);
    assert_eq!(backend.config().profiles.len(), 2);
    assert_eq!(backend.config().active, "home");
}

#[test]
fn profile_errors_are_presented_as_sentences() {
    assert_eq!(
        profile_error("server name cannot be empty".to_string()),
        "Server name cannot be empty."
    );
    assert_eq!(
        profile_error("server 'work' already exists".to_string()),
        "Server 'work' already exists."
    );
    assert_eq!(
        profile_error("already punctuated.".to_string()),
        "Already punctuated."
    );
}

#[test]
fn add_organisation_profile_stores_gateway_and_portal_settings() {
    let by_address = |address: &str| {
        portalis_core::organisations::all()
            .iter()
            .find(|organisation| organisation.address == address)
            .unwrap()
            .clone()
    };

    let (mut store, backend) = store(Config::default());
    let iscte = by_address("vpn.iscte-iul.pt");
    store.add_organisation_profile(&iscte.name, &iscte).unwrap();
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert_eq!(profile.gateway, "vpn.iscte-iul.pt");
    assert_eq!(profile.portal, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Sso);
    assert_eq!(store.connection().gateway, "vpn.iscte-iul.pt");
    assert_eq!(store.connection().mode, ConnectMode::Gateway);

    let uab = by_address("vpn.uab.pt");
    store.add_organisation_profile(&uab.name, &uab).unwrap();
    let saved = backend.config();
    let profile = saved.active_profile().unwrap();
    assert_eq!(profile.mode, ConnectMode::Portal);
    assert_eq!(profile.portal, "vpn.uab.pt");
    assert_eq!(profile.gateway, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Password);
    assert_eq!(store.connection().portal, "vpn.uab.pt");
    assert_eq!(store.connection().mode, ConnectMode::Portal);

    let error = store.add_organisation_profile(&uab.name, &uab).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
}

#[test]
fn reload_replaces_the_snapshot_and_bumps_the_revision() {
    let (mut store, backend) = store(profile_config());
    let mut external = profile_config();
    external.set_portal("new.example.com".to_string());
    external.set_backend("gpclient".to_string());
    backend.set_config(external);
    backend.set_notice(Some("reloaded from disk".to_string()));

    store.reload();

    assert_eq!(store.revision(), 1);
    assert_eq!(store.connection().portal, "new.example.com");
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(store.notice(), Some("reloaded from disk"));

    backend.set_notice(None);
    store.reload();

    assert_eq!(store.revision(), 2);
    assert_eq!(store.notice(), None);
}

#[test]
fn save_connection_for_a_non_active_profile_leaves_the_active_one_untouched() {
    let mut config = profile_config();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert!(config.select_profile("work"));
    let (mut store, backend) = store(config);
    let active_before = store.connection();
    let mut edit = store.connection_for("other").unwrap();
    edit.portal = " https://edited.example.com/ ".to_string();
    edit.username = " bob ".to_string();
    edit.gateway = "gw2.example.com".to_string();
    edit.mode = ConnectMode::Gateway;
    edit.backend = BackendPreference::Gpclient;

    store.save_connection_for("other", &edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.profile_display(), "work");
    assert_eq!(store.connection(), active_before);
    let saved = backend.config();
    let work = saved
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap();
    assert_eq!(work.portal, "vpn.example.com");
    assert_eq!(work.username, "");
    assert_eq!(work.mode, ConnectMode::Portal);
    let other = saved
        .profiles
        .iter()
        .find(|profile| profile.name == "other")
        .unwrap();
    assert_eq!(other.portal, "edited.example.com");
    assert_eq!(other.username, "bob");
    assert_eq!(other.gateway, "gw2.example.com");
    assert_eq!(other.mode, ConnectMode::Gateway);
    assert_eq!(other.backend, "gpclient");
    let reloaded = store.connection_for("other").unwrap();
    assert_eq!(reloaded.portal, "edited.example.com");
    assert_eq!(reloaded.username, "bob");
}

#[test]
fn save_connection_for_the_active_profile_updates_the_connection_view() {
    let (mut store, backend) = store(profile_config());
    let mut edit = store.connection_for("work").unwrap();
    edit.portal = "new.example.com".to_string();
    edit.username = "alice".to_string();

    store.save_connection_for("work", &edit).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection().portal, "new.example.com");
    assert_eq!(store.connection().username, "alice");
    assert_eq!(store.profile_display(), "work");
    let saved = backend.config();
    let work = saved.active_profile().unwrap();
    assert_eq!(work.portal, "new.example.com");
    assert_eq!(work.username, "alice");
}

#[test]
fn save_connection_for_rejects_unknown_profiles_and_invalid_drafts_without_writing() {
    let (mut store, backend) = store(profile_config());
    let valid = store.connection_for("work").unwrap();

    let error = store.save_connection_for("missing", &valid).unwrap_err();
    assert!(error.contains("not found"), "{error}");

    let mut invalid = valid;
    invalid.portal = "https://".to_string();
    invalid.mode = ConnectMode::Portal;
    let error = store.save_connection_for("work", &invalid).unwrap_err();
    assert!(error.contains("Portal cannot be empty"), "{error}");

    assert_eq!(store.revision(), 0);
    assert_eq!(backend.saves(), 0);
    assert_eq!(store.connection().portal, "vpn.example.com");
}

#[test]
fn set_home_backend_updates_the_active_profile_without_detaching_or_connecting() {
    let mut config = profile_config();
    config.set_backend("official".to_string());
    let (mut store, backend) = store(config);

    store.set_home_backend(BackendPreference::Gpclient).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(store.config().active_profile().unwrap().backend, "gpclient");
    assert!(!store.is_no_profile());

    store.set_home_backend(BackendPreference::Gpclient).unwrap();
    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
}

#[test]
fn set_home_backend_updates_the_manual_connection_in_no_profile_mode() {
    let (mut store, backend) = store(Config::default());
    assert!(store.is_no_profile());

    store.set_home_backend(BackendPreference::Gpclient).unwrap();

    assert_eq!(store.revision(), 1);
    assert_eq!(backend.saves(), 1);
    assert!(store.is_no_profile());
    assert_eq!(store.connection().backend, BackendPreference::Gpclient);
    assert_eq!(backend.config().manual.unwrap().backend, "gpclient");
}
