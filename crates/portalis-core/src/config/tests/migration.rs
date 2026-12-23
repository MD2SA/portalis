use super::*;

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
fn legacy_migration_creates_an_active_profile_not_no_profile_mode() {
    let mut config: Config =
        toml::from_str("portal = \"vpn.example.com\"\nusername = \"user\"\n").unwrap();
    assert!(config.migrate().changed);
    assert!(!config.no_profile);
    assert!(!config.is_no_profile());
    assert_eq!(config.active, "default");
    assert_eq!(config.portal(), "vpn.example.com");
}
