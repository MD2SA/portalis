use super::*;

#[test]
fn default_config_has_no_profile() {
    let config = Config::default();
    assert!(config.active_profile().is_none());
    assert!(config.portal().is_empty());
}

#[test]
fn add_select_rename_delete_profile() {
    let mut config = Config::default();
    config
        .add_profile("iscte".to_string(), "vpn.iscte-iul.pt".to_string())
        .unwrap();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    assert_eq!(config.active, "work");
    assert!(config.select_profile("iscte"));
    assert_eq!(config.portal(), "vpn.iscte-iul.pt");
    config.rename_profile("iscte", "school").unwrap();
    assert_eq!(config.active, "school");
    assert!(config.delete_profile("school"));
    assert_eq!(config.active, "work");
}

#[test]
fn rejects_duplicate_profile_names() {
    let mut config = Config::default();
    config
        .add_profile("iscte".to_string(), "a".to_string())
        .unwrap();
    assert!(config
        .add_profile("iscte".to_string(), "b".to_string())
        .is_err());
}

#[test]
fn add_profile_trims_names_and_rejects_whitespace_duplicates() {
    let mut config = Config::default();
    config
        .add_profile(" work ".to_string(), "a".to_string())
        .unwrap();
    assert_eq!(config.active, "work");
    assert_eq!(config.profiles[0].name, "work");
    assert!(config
        .add_profile("work".to_string(), "b".to_string())
        .is_err());
}

#[test]
fn save_manual_as_profile_copies_the_ad_hoc_connection() {
    let mut config = Config::default();
    config.set_portal("vpn.example.com".to_string());
    config.set_username("alice".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_options(ConnectionOptions {
        no_dtls: true,
        ..ConnectionOptions::default()
    });
    assert!(config.is_no_profile());

    config.save_manual_as_profile("  office ").unwrap();
    assert!(!config.is_no_profile());
    let profile = config.active_profile().unwrap();
    assert_eq!(profile.name, "office");
    assert_eq!(profile.portal, "vpn.example.com");
    assert_eq!(profile.username, "alice");
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert!(profile.options.no_dtls);
    assert_eq!(config.manual.as_ref().unwrap().portal, "vpn.example.com");

    assert!(config.save_manual_as_profile("office").is_err());
    assert!(config.save_manual_as_profile(" ").is_err());
}

#[test]
fn suggested_profile_names_use_the_ad_hoc_host_and_stay_unique() {
    let mut config = Config::default();
    assert_eq!(config.suggested_profile_name(), "server-1");
    config.set_portal("https://vpn.example.com/".to_string());
    assert_eq!(config.suggested_profile_name(), "vpn.example.com");
    config.save_manual_as_profile("vpn.example.com").unwrap();
    config.no_profile = true;
    assert_eq!(config.suggested_profile_name(), "vpn.example.com-2");
    config.set_mode(ConnectMode::Gateway);
    config.set_gateway("gw.example.com".to_string());
    assert_eq!(config.suggested_profile_name(), "gw.example.com");
}

#[test]
fn remember_gateways_updates_the_active_profile_only_when_new() {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let gateway = KnownGateway {
        name: "East".to_string(),
        address: "gw1.example.com".to_string(),
    };
    assert!(config.remember_gateways(std::slice::from_ref(&gateway)));
    assert!(!config.remember_gateways(std::slice::from_ref(&gateway)));
    assert_eq!(config.options().known_gateways, vec![gateway]);
}

#[test]
fn manual_connection_defaults_use_auto_backend() {
    let manual = ManualConnection::default();
    assert_eq!(manual.portal, "");
    assert_eq!(manual.gateway, "");
    assert_eq!(manual.username, "");
    assert_eq!(manual.mode, ConnectMode::Portal);
    assert_eq!(manual.client_os, ClientOs::Linux);
    assert_eq!(manual.backend, "auto");
}

#[test]
fn no_profile_setters_write_manual_without_creating_profiles() {
    let mut config = Config::default();
    assert!(config.is_no_profile());
    assert!(config.no_profile);
    assert!(config.manual.is_none());

    config.set_portal("vpn.example.com".to_string());
    config.set_gateway("https://gw.example.com/".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.set_username("alice".to_string());
    config.set_backend("gpclient".to_string());

    assert!(config.profiles.is_empty());
    assert!(config.is_no_profile());
    let manual = config.manual.as_ref().expect("manual connection created");
    assert_eq!(manual.portal, "vpn.example.com");
    assert_eq!(manual.gateway, "https://gw.example.com/");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Windows);
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.backend, "gpclient");
    assert_eq!(config.portal(), "vpn.example.com");
    assert_eq!(config.gateway(), "https://gw.example.com/");
    assert_eq!(config.mode(), ConnectMode::Gateway);
    assert_eq!(config.client_os(), ClientOs::Windows);
    assert_eq!(config.username(), "alice");
    assert_eq!(config.backend(), "gpclient");

    assert_eq!(config.effective_gateway(None), "gw.example.com");
    assert_eq!(
        config.effective_gateway(Some("override.example.com")),
        "override.example.com"
    );
    assert_eq!(
        config.connect_target(ConnectMode::Portal, None).unwrap(),
        ConnectTarget {
            mode: ConnectMode::Portal,
            host: "vpn.example.com".to_string(),
            username: "alice".to_string(),
            client_os: ClientOs::Windows,
            options: ConnectionOptions::default(),
        }
    );
    assert_eq!(
        config
            .connect_target(ConnectMode::Gateway, None)
            .unwrap()
            .host,
        "gw.example.com"
    );
}

#[test]
fn no_profile_effective_gateway_falls_back_to_manual_portal() {
    let mut config = Config::default();
    assert_eq!(config.backend(), "auto");
    assert_eq!(config.mode(), ConnectMode::Portal);
    assert_eq!(config.client_os(), ClientOs::Linux);
    assert_eq!(config.effective_gateway(None), "");

    config.set_portal("https://vpn.example.com/".to_string());
    assert_eq!(config.effective_gateway(None), "vpn.example.com");
    assert_eq!(
        config
            .connect_target(ConnectMode::Gateway, Some("https://gw.example.com/"))
            .unwrap()
            .host,
        "gw.example.com"
    );
    assert!(config.connect_target(ConnectMode::Portal, None).is_ok());
}

#[test]
fn profile_mode_getters_and_setters_use_the_active_profile_not_manual() {
    let mut config = Config::default();
    config.set_portal("manual.example.com".to_string());
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    assert!(!config.is_no_profile());
    assert!(!config.no_profile);
    assert_eq!(config.portal(), "vpn.example.com");

    config.set_username("profile-user".to_string());
    config.set_backend("official".to_string());
    assert_eq!(config.active_profile().unwrap().username, "profile-user");
    assert_eq!(config.active_profile().unwrap().backend, "official");
    assert_eq!(config.manual.as_ref().unwrap().portal, "manual.example.com");
    assert_eq!(config.manual.as_ref().unwrap().username, "");

    config.manual = Some(ManualConnection {
        portal: "manual.example.com".to_string(),
        gateway: "manual-gw.example.com".to_string(),
        mode: ConnectMode::Gateway,
        client_os: ClientOs::Mac,
        username: "manual-user".to_string(),
        backend: "gpclient".to_string(),
        ..ManualConnection::default()
    });
    assert_eq!(config.portal(), "vpn.example.com");
    assert_eq!(config.gateway(), "");
    assert_eq!(config.mode(), ConnectMode::Portal);
    assert_eq!(config.client_os(), ClientOs::Linux);
    assert_eq!(config.username(), "profile-user");
    assert_eq!(config.backend(), "official");
}

#[test]
fn no_profile_roundtrips_through_toml() {
    let mut config = Config::default();
    config.set_portal("vpn.example.com".to_string());
    config.set_gateway("gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Mac);
    config.set_username("alice".to_string());
    config.set_backend("gpclient".to_string());

    let text = toml::to_string_pretty(&config).unwrap();
    assert!(text.contains("no_profile = true"), "{text}");
    assert!(text.contains("[manual]"), "{text}");
    let loaded: Config = toml::from_str(&text).unwrap();
    assert!(loaded.no_profile);
    assert!(loaded.is_no_profile());
    assert!(loaded.profiles.is_empty());
    assert_eq!(loaded.portal(), "vpn.example.com");
    assert_eq!(loaded.gateway(), "gw.example.com");
    assert_eq!(loaded.mode(), ConnectMode::Gateway);
    assert_eq!(loaded.client_os(), ClientOs::Mac);
    assert_eq!(loaded.username(), "alice");
    assert_eq!(loaded.backend(), "gpclient");
    assert_eq!(loaded.manual, config.manual);
}

#[test]
fn profile_mode_serialization_omits_no_profile_and_empty_manual() {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let text = toml::to_string_pretty(&config).unwrap();
    assert!(!text.contains("no_profile"), "{text}");
    assert!(!text.contains("[manual]"), "{text}");

    let loaded: Config = toml::from_str(&text).unwrap();
    assert!(!loaded.no_profile);
    assert!(!loaded.is_no_profile());
    assert_eq!(loaded.portal(), "vpn.example.com");
    assert_eq!(loaded.active_profile().unwrap().name, "work");
}

#[test]
fn saved_profile_keeps_manual_values_when_switching_modes() {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.set_username("work-user".to_string());
    config.set_backend("gpclient".to_string());

    config.manual = Some(ManualConnection {
        portal: "manual.example.com".to_string(),
        gateway: "manual-gw.example.com".to_string(),
        mode: ConnectMode::Portal,
        client_os: ClientOs::Linux,
        username: "manual-user".to_string(),
        backend: "official".to_string(),
        ..ManualConnection::default()
    });
    config.no_profile = true;
    assert!(config.is_no_profile());
    assert!(config.active_profile().is_none());
    assert_eq!(config.portal(), "manual.example.com");
    assert_eq!(config.mode(), ConnectMode::Portal);

    let text = toml::to_string_pretty(&config).unwrap();
    assert!(text.contains("no_profile = true"), "{text}");
    assert!(text.contains("[manual]"), "{text}");
    let mut loaded: Config = toml::from_str(&text).unwrap();
    assert!(loaded.is_no_profile());
    assert_eq!(loaded.manual, config.manual);

    assert!(loaded.select_profile("work"));
    assert!(!loaded.no_profile);
    assert_eq!(loaded.portal(), "vpn.example.com");
    assert_eq!(loaded.mode(), ConnectMode::Gateway);
    assert_eq!(loaded.username(), "work-user");
    assert_eq!(loaded.backend(), "gpclient");
    assert_eq!(loaded.manual, config.manual);
    assert_eq!(loaded.profiles[0].portal, "vpn.example.com");

    loaded.no_profile = true;
    assert_eq!(loaded.portal(), "manual.example.com");
    assert_eq!(loaded.mode(), ConnectMode::Portal);
}

#[test]
fn adding_and_selecting_profiles_clear_no_profile() {
    let mut config = Config::default();
    assert!(config.is_no_profile());
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    assert!(!config.no_profile);
    assert!(!config.is_no_profile());

    config.no_profile = true;
    assert!(config.is_no_profile());
    assert!(!config.select_profile("missing"));
    assert!(config.no_profile || config.is_no_profile());

    assert!(config.select_profile("work"));
    assert!(!config.no_profile);
    assert!(!config.is_no_profile());
}

#[test]
fn deleting_profiles_in_no_profile_mode_keeps_manual_settings() {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config
        .add_profile("other".to_string(), "other.example.com".to_string())
        .unwrap();
    assert!(config.select_profile("work"));
    config.manual = Some(ManualConnection {
        portal: "manual.example.com".to_string(),
        ..ManualConnection::default()
    });
    config.no_profile = true;
    let manual_before = config.manual.clone();

    assert!(config.delete_profile("work"));
    assert!(config.no_profile);
    assert!(config.is_no_profile());
    assert_eq!(config.active, "other");
    assert_eq!(config.manual, manual_before);
    assert_eq!(config.portal(), "manual.example.com");

    assert!(config.delete_profile("other"));
    assert!(config.profiles.is_empty());
    assert!(config.no_profile);
    assert!(config.is_no_profile());
    assert_eq!(config.active, "");
    assert_eq!(config.manual, manual_before);
    assert_eq!(config.portal(), "manual.example.com");
}

#[test]
fn rename_in_no_profile_mode_updates_the_remembered_active_name() {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.set_portal("manual.example.com".to_string());
    assert!(config.select_profile("work"));
    config.manual = Some(ManualConnection {
        portal: "manual.example.com".to_string(),
        ..ManualConnection::default()
    });
    config.no_profile = true;
    config.rename_profile("work", "office").unwrap();
    assert_eq!(config.active, "office");
    assert!(config.is_no_profile());
    assert_eq!(config.portal(), "manual.example.com");
}

#[test]
fn empty_config_enters_no_profile_mode_idempotently() {
    let mut config: Config = toml::from_str("").unwrap();
    assert!(!config.no_profile);
    let first = config.migrate();
    assert!(!first.changed);
    assert!(config.no_profile);
    assert!(config.is_no_profile());
    assert!(config.profiles.is_empty());

    let second = config.migrate();
    assert!(!second.changed);
    assert!(config.no_profile);
}

#[test]
fn manual_connection_conversion_helpers_copy_connection_fields() {
    let mut profile = Profile::new("work");
    profile.portal = "vpn.example.com".to_string();
    profile.gateway = "gw.example.com".to_string();
    profile.mode = ConnectMode::Gateway;
    profile.client_os = ClientOs::Mac;
    profile.username = "alice".to_string();
    profile.backend = "gpclient".to_string();

    let manual = ManualConnection::from(&profile);
    assert_eq!(manual.portal, "vpn.example.com");
    assert_eq!(manual.gateway, "gw.example.com");
    assert_eq!(manual.mode, ConnectMode::Gateway);
    assert_eq!(manual.client_os, ClientOs::Mac);
    assert_eq!(manual.username, "alice");
    assert_eq!(manual.backend, "gpclient");

    let mut other = Profile::new("other");
    manual.apply_to(&mut other);
    assert_eq!(other.name, "other");
    assert_eq!(other.portal, profile.portal);
    assert_eq!(other.gateway, profile.gateway);
    assert_eq!(other.mode, profile.mode);
    assert_eq!(other.client_os, profile.client_os);
    assert_eq!(other.username, profile.username);
    assert_eq!(other.backend, profile.backend);
}
