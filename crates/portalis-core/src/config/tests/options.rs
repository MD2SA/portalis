use super::*;

#[test]
fn direct_gateway_fields_default_to_the_legacy_flow() {
    let config: Config = toml::from_str(
        r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
"#,
    )
    .unwrap();
    assert_eq!(config.mode(), ConnectMode::Portal);
    assert_eq!(config.gateway(), "");
    assert_eq!(config.client_os(), ClientOs::Linux);
    assert_eq!(config.effective_gateway(None), "vpn.example.com");
    assert_eq!(
        config.connect_target(ConnectMode::Portal, None).unwrap(),
        ConnectTarget {
            mode: ConnectMode::Portal,
            host: "vpn.example.com".to_string(),
            username: String::new(),
            client_os: ClientOs::Linux,
            options: ConnectionOptions::default(),
        }
    );
}

#[test]
fn direct_gateway_fields_roundtrip_and_override_the_host() {
    let path = temp_path();
    let mut config = Config::default();
    config
        .add_profile("iscte".to_string(), "vpn.iscte-iul.pt".to_string())
        .unwrap();
    config.set_gateway("gateway.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.save_to(&path).unwrap();

    let (loaded, warning) = Config::load_from(&path);
    assert!(warning.is_none());
    assert_eq!(loaded.mode(), ConnectMode::Gateway);
    assert_eq!(loaded.gateway(), "gateway.example.com");
    assert_eq!(loaded.client_os(), ClientOs::Windows);
    assert_eq!(loaded.effective_gateway(None), "gateway.example.com");
    assert_eq!(
        loaded.effective_gateway(Some("https://override.example.com/")),
        "override.example.com"
    );

    let target = loaded
        .connect_target(ConnectMode::Gateway, Some("override.example.com"))
        .unwrap();
    assert_eq!(target.mode, ConnectMode::Gateway);
    assert_eq!(target.host, "override.example.com");
    assert_eq!(target.client_os, ClientOs::Windows);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn configs_without_options_load_unchanged_and_resave_identically() {
    let original = r#"active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
gateway = ""
mode = "portal"
client_os = "linux"
username = "alice"
backend = "auto"
"#;
    let path = temp_path();
    std::fs::write(&path, original).unwrap();
    let (config, warning) = Config::load_from(&path);
    assert!(warning.is_none(), "{warning:?}");
    assert!(config.options().is_default());
    config.save_to(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert!(!backup_path(&path).exists());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn options_without_new_fields_load_defaults_and_resave_identically() {
    let original = r#"active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
gateway = ""
mode = "portal"
client_os = "linux"
username = "alice"
backend = "auto"

[profiles.options]
hip = true
no_dtls = true
"#;
    let path = temp_path();
    std::fs::write(&path, original).unwrap();
    let (config, warning) = Config::load_from(&path);
    assert!(warning.is_none(), "{warning:?}");
    let options = config.options();
    assert!(options.hip && options.no_dtls);
    assert!(!options.disable_ipv6);
    assert!(!options.no_xmlpost);
    assert!(options.local_hostname.is_empty());
    assert!(options.interface.is_empty());
    assert!(options.vpnc_script.is_empty());
    assert_eq!(options.csc, crate::config::CscMode::Auto);
    assert!(!options.verbose);
    assert_eq!(options.browser, crate::config::AuthBrowser::Auto);
    assert!(!options.fix_openssl);
    assert_eq!(options.auth_method, crate::config::AuthMethod::Sso);
    config.save_to(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert!(!backup_path(&path).exists());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn profile_options_roundtrip_and_reach_the_connect_target() {
    let path = temp_path();
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    let options = ConnectionOptions {
        hip: true,
        hip_script: "/opt/hip.sh".to_string(),
        certificate: "/c.pem".to_string(),
        ssl_key: "/k.pem".to_string(),
        ignore_tls_errors: true,
        client_version: "6.2.4-49".to_string(),
        mtu: Some(1400),
        dpd_interval: Some(10),
        reconnect_timeout: Some(60),
        no_dtls: true,
        disable_ipv6: true,
        no_xmlpost: true,
        local_hostname: "host.example.com".to_string(),
        interface: "tun9".to_string(),
        vpnc_script: "/opt/vpnc.sh".to_string(),
        csc: crate::config::CscMode::Yes,
        verbose: true,
        browser: crate::config::AuthBrowser::Firefox,
        fix_openssl: true,
        auth_method: crate::config::AuthMethod::Password,
        extra_args: vec!["--hidpi".to_string()],
        selected_gateway: "gw1.example.com".to_string(),
        known_gateways: vec![KnownGateway {
            name: "East".to_string(),
            address: "gw1.example.com".to_string(),
        }],
    };
    config.set_options(options.clone());
    config.save_to(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[profiles.options]"), "{text}");
    assert!(!text.contains("key_password"), "{text}");
    assert!(!text.contains("passwd"), "{text}");

    let (loaded, warning) = Config::load_from(&path);
    assert!(warning.is_none());
    assert_eq!(loaded.options(), options);
    let target = loaded.connect_target(ConnectMode::Portal, None).unwrap();
    assert_eq!(target.options, options);

    let mut other = loaded.clone();
    other
        .add_profile("home".to_string(), "vpn.home.example".to_string())
        .unwrap();
    assert!(other.options().is_default());
    assert!(other.select_profile("work"));
    assert_eq!(other.options(), options);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn invalid_hand_edited_options_block_connect_and_unknown_option_keys_are_rejected() {
    let config: Config = toml::from_str(
        r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = ["vpn.attacker.example"]
"#,
    )
    .unwrap();
    let error = config
        .connect_target(ConnectMode::Portal, None)
        .unwrap_err();
    assert!(error.contains("invalid connection option"), "{error}");

    let error = toml::from_str::<Config>(
        r#"
[[profiles]]
name = "work"

[profiles.options]
key_password = "secret"
"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("unknown field"));
}
