use super::*;

fn unique(label: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("portalis-config-{}-{n}-{label}", std::process::id())
}

fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!("{}.toml", unique("file")))
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(unique(label));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cleanup_dir(dir: &Path) {
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let _ = std::fs::remove_dir_all(dir);
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("toml.bak")
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn temp_leftovers(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
        .collect()
}

#[test]
fn missing_config_is_silent() {
    let path = temp_path();
    let (config, warning) = Config::load_from(&path);
    assert!(warning.is_none());
    assert!(config.profiles.is_empty());
    assert_eq!(config.source.as_deref(), Some(path.as_path()));
}

#[test]
fn save_is_atomic_and_roundtrips() {
    let path = temp_path();
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.set_username("user".to_string());

    config.save_to(&path).unwrap();
    assert!(!path.with_extension("toml.tmp").exists());

    let (loaded, warning) = Config::load_from(&path);
    assert!(warning.is_none());
    assert_eq!(loaded.active, "work");
    assert_eq!(loaded.portal(), "vpn.example.com");
    assert_eq!(loaded.username(), "user");
    assert!(!backup_path(&path).exists());

    let _ = std::fs::remove_file(&path);
}

#[test]
fn corrupt_config_warns_and_keeps_a_backup() {
    let path = temp_path();
    let contents = "this is not valid toml = [";
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("corrupt config should warn");
    assert!(config.profiles.is_empty());
    assert!(warning.contains("could not parse"));

    let backup = backup_path(&path);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), contents);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&backup);
}

#[test]
fn unknown_fields_are_rejected_and_backed_up() {
    let path = temp_path();
    let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
protal = "typo.example.com"
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("unknown fields should warn");
    assert!(warning.contains("could not parse"));
    assert!(warning.contains("unknown field"));
    assert!(warning.contains("protal"));
    assert!(config.profiles.is_empty());
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn unknown_top_level_fields_are_rejected_and_backed_up() {
    let path = temp_path();
    let contents = "protal = \"vpn.example.com\"\n";
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("unknown fields should warn");
    assert!(warning.contains("unknown field"));
    assert!(warning.contains("protal"));
    assert!(config.profiles.is_empty());
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn old_config_migrates_to_default_profile_and_keeps_a_backup() {
    let path = temp_path();
    let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    assert_eq!(config.active, "default");
    assert_eq!(config.portal(), "vpn.example.com");
    assert_eq!(config.username(), "user");
    assert_eq!(config.backend(), "auto");
    let warning = warning.expect("migration should be reported");
    assert!(warning.contains("migrated legacy settings"));
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn migration_is_persisted_once() {
    let path = temp_path();
    let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
    std::fs::write(&path, contents).unwrap();

    let (_, warning) = Config::load_from(&path);
    let warning = warning.expect("migration should be reported");
    assert!(warning.contains("normalized config was saved"));
    let normalized = std::fs::read_to_string(&path).unwrap();
    assert!(normalized.contains("[[profiles]]"));
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let (_, second_warning) = Config::load_from(&path);
    assert!(second_warning.is_none());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn migration_is_idempotent() {
    let mut config: Config =
        toml::from_str("portal = \"vpn.example.com\"\nusername = \"user\"\n").unwrap();
    assert!(config.migrate().changed);
    assert!(!config.migrate().changed);
    assert_eq!(config.active, "default");
    assert_eq!(config.portal(), "vpn.example.com");
}

#[test]
fn legacy_fields_are_reported_when_profiles_exist() {
    let path = temp_path();
    let contents = r#"
active = "work"
portal = "old.example.com"
username = "old-user"
backend = "official"

[[profiles]]
name = "work"
portal = "vpn.example.com"
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("discarded legacy fields should warn");
    assert!(warning.contains("ignored legacy"));
    assert!(warning.contains("portal"));
    assert!(warning.contains("username"));
    assert!(warning.contains("backend"));
    assert_eq!(config.active, "work");
    assert_eq!(config.portal(), "vpn.example.com");
    assert!(config.legacy_portal.is_empty());
    assert!(config.legacy_username.is_empty());
    assert!(config.legacy_backend.is_empty());
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn duplicate_profile_names_are_deduplicated_during_migration() {
    let path = temp_path();
    let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "first.example.com"

[[profiles]]
name = "work"
portal = "second.example.com"
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("duplicate profiles should warn");
    assert!(warning.contains("duplicate"));
    assert_eq!(config.profiles.len(), 1);
    assert_eq!(config.portal(), "first.example.com");
    assert_eq!(config.active, "work");
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn empty_profile_names_are_dropped_and_reported() {
    let path = temp_path();
    let contents = r#"
active = "broken"

[[profiles]]
name = "  "
portal = "vpn.example.com"
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("unusable profiles should warn");
    assert!(warning.contains("empty name"));
    assert!(warning.contains("no usable servers"));
    assert!(config.profiles.is_empty());
    assert!(config.active.is_empty());
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn profile_names_are_trimmed_during_migration() {
    let path = temp_path();
    let contents = r#"
active = "work"

[[profiles]]
name = " work "
portal = "vpn.example.com"
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("normalized profiles should warn");
    assert!(warning.contains("normalized config"));
    assert_eq!(config.profiles[0].name, "work");
    assert_eq!(config.active, "work");
    assert!(backup_path(&path).exists());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn legacy_extra_args_are_migrated_into_connection_options() {
    let path = temp_path();
    let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = [
  "--disable-ipv6",
  "--no-xmlpost",
  "--local-hostname=host.example.com",
  "--interface=tun0",
  "--script=/opt/vpnc.sh",
  "--csc=yes",
  "-v",
]
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("legacy extra args should be reported");
    assert!(
        warning.contains("moved 7 legacy extra argument(s) into connection options"),
        "{warning}"
    );
    let options = config.options();
    assert!(options.disable_ipv6);
    assert!(options.no_xmlpost);
    assert_eq!(options.local_hostname, "host.example.com");
    assert_eq!(options.interface, "tun0");
    assert_eq!(options.vpnc_script, "/opt/vpnc.sh");
    assert_eq!(options.csc, CscMode::Yes);
    assert!(options.verbose);
    assert!(options.extra_args.is_empty());
    assert!(options.validate().is_ok());
    assert!(config.connect_target(ConnectMode::Portal, None).is_ok());
    assert!(backup_path(&path).exists());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn legacy_extra_args_migrate_mtu_dpd_timeout_and_boolean_flags() {
    let mut config: Config = toml::from_str(
        r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = [
  "--mtu=1400",
  "--force-dpd", "30",
  "--reconnect-timeout=120",
  "--no-dtls",
  "--ignore-tls-errors",
  "--fix-openssl",
]
"#,
    )
    .unwrap();
    let report = config.migrate();
    assert!(report.changed);
    assert_eq!(report.migrated_extra_args, 6);
    assert_eq!(report.dropped_extra_args, 0);
    let options = config.options();
    assert_eq!(options.mtu, Some(1400));
    assert_eq!(options.dpd_interval, Some(30));
    assert_eq!(options.reconnect_timeout, Some(120));
    assert!(options.no_dtls);
    assert!(options.ignore_tls_errors);
    assert!(options.fix_openssl);
    assert!(options.extra_args.is_empty());
    assert!(options.validate().is_ok());
}

#[test]
fn legacy_extra_args_migrate_short_mtu_os_and_client_version_in_both_forms() {
    for (args, os) in [
        (
            r#"["--mtu", "1300", "--os", "Windows", "--client-version", "6.2.4-49"]"#,
            ClientOs::Windows,
        ),
        (
            r#"["-m", "1300", "--os=Mac", "--client-version=6.2.4-49"]"#,
            ClientOs::Mac,
        ),
        (
            r#"["--mtu=1300", "--os=Linux", "--client-version", "6.2.4-49"]"#,
            ClientOs::Linux,
        ),
    ] {
        let mut config: Config = toml::from_str(&format!(
            r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = {args}
"#
        ))
        .unwrap();
        let report = config.migrate();
        assert!(report.changed);
        assert_eq!(report.migrated_extra_args, 3, "{args}");
        assert_eq!(report.dropped_extra_args, 0, "{args}");
        let options = config.options();
        assert_eq!(options.mtu, Some(1300));
        assert_eq!(options.client_version, "6.2.4-49");
        assert_eq!(config.client_os(), os);
        assert!(options.extra_args.is_empty());
        assert!(options.validate().is_ok());
    }

    let mut config: Config = toml::from_str(
        r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = ["-m", "1300"]
"#,
    )
    .unwrap();
    config.migrate();
    assert_eq!(config.options().mtu, Some(1300));
}

#[test]
fn legacy_extra_args_migrate_value_flags_in_space_and_equals_forms() {
    for extra_args in [
        r#"["--mtu", "1400", "--force-dpd", "15", "--reconnect-timeout", "60", "--os", "Windows", "--client-version", "6.2.4-49"]"#,
        r#"["-m", "1400", "--force-dpd=15", "--reconnect-timeout=60", "--os=Windows", "--client-version=6.2.4-49"]"#,
    ] {
        let mut config: Config = toml::from_str(&format!(
            r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = {extra_args}
"#
        ))
        .unwrap();
        let report = config.migrate();
        assert_eq!(report.migrated_extra_args, 5, "{extra_args}");
        assert_eq!(report.dropped_extra_args, 0, "{extra_args}");
        let options = config.options();
        assert_eq!(options.mtu, Some(1400), "{extra_args}");
        assert_eq!(options.dpd_interval, Some(15), "{extra_args}");
        assert_eq!(options.reconnect_timeout, Some(60), "{extra_args}");
        assert_eq!(config.client_os(), ClientOs::Windows, "{extra_args}");
        assert_eq!(options.client_version, "6.2.4-49", "{extra_args}");
        assert!(options.extra_args.is_empty());
        assert!(options.validate().is_ok());
    }

    let mut config: Config = toml::from_str(
        r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = ["-m=1400"]
"#,
    )
    .unwrap();
    let report = config.migrate();
    assert_eq!(report.migrated_extra_args, 1);
    assert_eq!(config.options().mtu, Some(1400));
}

#[test]
fn legacy_extra_args_migrate_manual_connection_and_keep_allowed_flags() {
    let mut config: Config = toml::from_str(
        r#"
no_profile = true

[manual]
portal = "vpn.example.com"

[manual.options]
extra_args = ["--ignore-tls-errors", "-vv", "--hidpi", "--clean", "--csd-wrapper=/tmp/x"]
"#,
    )
    .unwrap();
    let report = config.migrate();
    assert!(report.changed);
    assert_eq!(report.migrated_extra_args, 1);
    assert_eq!(report.dropped_extra_args, 1);
    assert!(config.options().ignore_tls_errors);
    assert_eq!(
        config.options().extra_args,
        vec!["-vv", "--hidpi", "--clean"]
    );
    assert!(config.options().validate().is_ok());
}

#[test]
fn unsupported_and_invalid_legacy_extra_args_are_dropped_with_a_warning() {
    let path = temp_path();
    let contents = r#"
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"

[profiles.options]
extra_args = [
  "--csc=maybe",
  "--interface=tun0",
  "--mtu=0",
  "--force-dpd=not-a-number",
  "--os=Haiku",
  "--csd-wrapper=/tmp/x",
  "--csd-user=root",
  "--background-worker-fd=3",
  "--script=relative.sh",
  "vpn.attacker.example",
]
"#;
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("dropped extra args should warn");
    assert!(
        warning.contains("moved 1 legacy extra argument(s) into connection options"),
        "{warning}"
    );
    assert!(
        warning.contains("dropped 9 unsupported legacy extra argument(s)"),
        "{warning}"
    );
    let options = config.options();
    assert_eq!(options.interface, "tun0");
    assert_eq!(options.mtu, None);
    assert_eq!(options.dpd_interval, None);
    assert_eq!(config.client_os(), ClientOs::Linux);
    assert_eq!(options.vpnc_script, "");
    assert!(options.extra_args.is_empty());
    assert!(options.validate().is_ok());
    assert!(config.connect_target(ConnectMode::Portal, None).is_ok());
    assert!(backup_path(&path).exists());
    assert_eq!(
        std::fs::read_to_string(backup_path(&path)).unwrap(),
        contents
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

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
fn invalid_connect_mode_is_rejected() {
    let error = toml::from_str::<Config>(
        r#"
[[profiles]]
name = "work"
portal = "vpn.example.com"
mode = "unknown"
"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("unknown variant"));
}

#[test]
fn save_fails_without_replacing_a_config_path_that_is_a_directory() {
    let dir = temp_dir("config-path-directory");
    let path = dir.join("config.toml");
    std::fs::create_dir(&path).unwrap();

    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    assert!(config.save_to(&path).is_err());
    assert!(path.is_dir());
    assert!(temp_leftovers(&dir).is_empty());

    cleanup_dir(&dir);
}

#[test]
fn save_to_read_only_directory_keeps_the_existing_file() {
    let dir = temp_dir("read-only");
    let path = dir.join("config.toml");
    let original = "active = \"old\"\n";
    std::fs::write(&path, original).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    // Root bypasses mode bits; skip the assertion there.
    let probe = dir.join(".write-probe");
    if std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(&probe);
        cleanup_dir(&dir);
        return;
    }

    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    assert!(config.save_to(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert!(temp_leftovers(&dir).is_empty());

    cleanup_dir(&dir);
}

#[test]
fn save_does_not_reuse_a_fixed_temp_name() {
    let dir = temp_dir("stale-temp");
    let path = dir.join("config.toml");
    let stale = path.with_extension("toml.tmp");
    std::fs::write(&stale, "stale temp").unwrap();

    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.save_to(&path).unwrap();

    assert_eq!(std::fs::read_to_string(&stale).unwrap(), "stale temp");
    assert!(path.is_file());
    assert_eq!(temp_leftovers(&dir), vec![stale]);

    cleanup_dir(&dir);
}

#[test]
fn concurrent_saves_use_unique_temps_and_leave_a_valid_config() {
    let dir = temp_dir("concurrent-saves");
    let path = dir.join("config.toml");
    let mut handles = Vec::new();
    for worker in 0..8 {
        let path = path.clone();
        handles.push(std::thread::spawn(move || {
            for round in 0..10 {
                let mut config = Config::default();
                config
                    .add_profile(
                        "work".to_string(),
                        format!("vpn-{worker}-{round}.example.com"),
                    )
                    .unwrap();
                config.save_to(&path).unwrap();
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let (loaded, warning) = Config::load_from(&path);
    assert!(warning.is_none());
    assert_eq!(loaded.profiles.len(), 1);
    assert_eq!(loaded.active, "work");
    assert!(loaded.portal().starts_with("vpn-"));
    assert!(temp_leftovers(&dir).is_empty());
    assert_eq!(mode(&path), 0o600);

    cleanup_dir(&dir);
}

#[test]
fn config_modes_are_owner_only_for_new_files_and_preserved_for_existing_files() {
    let dir = temp_dir("file-mode");
    let path = dir.join("config.toml");
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "old.example.com".to_string())
        .unwrap();

    config.save_to(&path).unwrap();
    assert_eq!(mode(&path), 0o600);

    std::fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
    config.set_portal("new.example.com".to_string());
    config.save_to(&path).unwrap();
    assert_eq!(mode(&path), 0o640);
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("new.example.com"));

    cleanup_dir(&dir);
}

#[test]
fn save_through_symlink_updates_target_and_keeps_link() {
    let dir = temp_dir("symlink");
    let dotfiles = dir.join("dotfiles");
    std::fs::create_dir(&dotfiles).unwrap();
    let target = dotfiles.join("config.toml");
    std::fs::write(
        &target,
        "active = \"work\"\n\n[[profiles]]\nname = \"work\"\nportal = \"old.example.com\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&target, Permissions::from_mode(0o640)).unwrap();
    let link = dir.join("config.toml");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let (mut config, warning) = Config::load_from(&link);
    assert!(warning.is_none());
    assert_eq!(config.source.as_deref(), Some(target.as_path()));
    config.set_portal("new.example.com".to_string());
    config.save().unwrap();

    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(mode(&target), 0o640);
    let (reloaded, warning) = Config::load_from(&link);
    assert!(warning.is_none());
    assert_eq!(reloaded.portal(), "new.example.com");

    cleanup_dir(&dir);
}

#[test]
fn missing_symlink_target_is_created_without_replacing_the_link() {
    let dir = temp_dir("broken-symlink");
    let target = dir.join("dotfiles").join("config.toml");
    let link = dir.join("config.toml");
    std::os::unix::fs::symlink(Path::new("dotfiles").join("config.toml"), &link).unwrap();

    let (mut config, warning) = Config::load_from(&link);
    assert!(warning.is_none());
    assert!(config.profiles.is_empty());
    assert_eq!(config.source.as_deref(), Some(target.as_path()));

    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.save().unwrap();

    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(target.is_file());
    assert_eq!(mode(&target), 0o600);
    let (reloaded, warning) = Config::load_from(&link);
    assert!(warning.is_none());
    assert_eq!(reloaded.portal(), "vpn.example.com");

    cleanup_dir(&dir);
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
fn legacy_migration_creates_an_active_profile_not_no_profile_mode() {
    let mut config: Config =
        toml::from_str("portal = \"vpn.example.com\"\nusername = \"user\"\n").unwrap();
    assert!(config.migrate().changed);
    assert!(!config.no_profile);
    assert!(!config.is_no_profile());
    assert_eq!(config.active, "default");
    assert_eq!(config.portal(), "vpn.example.com");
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

#[test]
fn failed_backup_does_not_overwrite_the_original_config() {
    let dir = temp_dir("backup-failure");
    let path = dir.join("config.toml");
    let contents = "portal = \"vpn.example.com\"\nusername = \"user\"\n";
    std::fs::write(&path, contents).unwrap();
    std::fs::create_dir(backup_path(&path)).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("failed backup should warn");
    assert!(warning.contains("could not back up the file"));
    assert!(warning.contains("Normalized config not saved"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
    assert_eq!(config.portal(), "vpn.example.com");
    assert!(temp_leftovers(&dir).is_empty());

    cleanup_dir(&dir);
}

#[test]
fn non_utf8_config_warns_and_keeps_a_backup() {
    let path = temp_path();
    let contents = b"portal = \"vpn.example.com\"\n# \xff\xfe\n";
    std::fs::write(&path, contents).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("non-utf8 config should warn");
    assert!(warning.contains("could not parse"), "{warning}");
    assert!(warning.contains("backup saved to"), "{warning}");
    assert!(config.profiles.is_empty());
    assert_eq!(std::fs::read(backup_path(&path)).unwrap(), contents);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
}

#[test]
fn config_read_errors_keep_the_read_warning_without_a_backup() {
    let dir = temp_dir("config-read-error");
    let path = dir.join("config.toml");
    std::fs::create_dir(&path).unwrap();

    let (config, warning) = Config::load_from(&path);
    let warning = warning.expect("read error should warn");
    assert!(
        warning.starts_with(&format!("could not read {}: ", path.display())),
        "{warning}"
    );
    assert!(warning.ends_with(". Using defaults"), "{warning}");
    assert!(config.profiles.is_empty());
    assert!(!backup_path(&path).exists());

    cleanup_dir(&dir);
}
