use super::*;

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
