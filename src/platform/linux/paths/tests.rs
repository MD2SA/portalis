use super::*;

#[test]
fn resolves_backend_credential_locations() {
    let xdg = PlatformPaths::new(
        EnvSnapshot::new()
            .with("XDG_DATA_HOME", "/x/data")
            .with("XDG_CACHE_HOME", "/x/cache")
            .with("XDG_CONFIG_HOME", "/x/config"),
    );
    assert_eq!(
        xdg.gpauth_data_dir(),
        Some(PathBuf::from("/x/data/com.yuezk.gpauth"))
    );
    assert_eq!(
        xdg.gpauth_cache_dir(),
        Some(PathBuf::from("/x/cache/com.yuezk.gpauth"))
    );
    assert_eq!(
        xdg.gpclient_cookie_cache_file(),
        Some(PathBuf::from("/x/config/gpclient/cookie.json"))
    );
    let home = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/u"));
    assert_eq!(
        home.gpauth_data_dir(),
        Some(PathBuf::from("/home/u/.local/share/com.yuezk.gpauth"))
    );
    assert_eq!(
        PlatformPaths::new(EnvSnapshot::new()).gpauth_data_dir(),
        None
    );
}

#[test]
fn resolves_xdg_directories_with_config_cache_and_files() {
    let env = EnvSnapshot::new()
        .with("XDG_CONFIG_HOME", "/tmp/xdg-config")
        .with("XDG_CACHE_HOME", "/tmp/xdg-cache");
    let paths = PlatformPaths::new(env);
    assert_eq!(
        paths.config_dir(),
        Some(PathBuf::from("/tmp/xdg-config/portalis"))
    );
    assert_eq!(
        paths.config_file(),
        Some(PathBuf::from("/tmp/xdg-config/portalis/config.toml"))
    );
    assert_eq!(
        paths.cache_dir(),
        Some(PathBuf::from("/tmp/xdg-cache/portalis"))
    );
    assert_eq!(
        paths.gpclient_log_file(),
        Some(PathBuf::from("/tmp/xdg-cache/portalis/gpclient.log"))
    );
    assert_eq!(
        paths.diagnostics_file(),
        Some(PathBuf::from("/tmp/xdg-cache/portalis/diagnostics.txt"))
    );
}

#[test]
fn falls_back_to_home_config_and_cache() {
    let paths = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/alice"));
    assert_eq!(
        paths.config_file(),
        Some(PathBuf::from("/home/alice/.config/portalis/config.toml"))
    );
    assert_eq!(
        paths.gpclient_log_file(),
        Some(PathBuf::from("/home/alice/.cache/portalis/gpclient.log"))
    );
}

#[test]
fn ignores_relative_xdg_directories() {
    let env = EnvSnapshot::new()
        .with("HOME", "/home/alice")
        .with("XDG_CONFIG_HOME", "relative/config")
        .with("XDG_CACHE_HOME", "./relative-cache");
    let paths = PlatformPaths::new(env);
    assert_eq!(
        paths.config_dir(),
        Some(PathBuf::from("/home/alice/.config/portalis"))
    );
    assert_eq!(
        paths.cache_dir(),
        Some(PathBuf::from("/home/alice/.cache/portalis"))
    );
}

#[test]
fn missing_home_and_xdg_return_none() {
    let paths = PlatformPaths::new(EnvSnapshot::new());
    assert_eq!(paths.config_dir(), None);
    assert_eq!(paths.config_file(), None);
    assert_eq!(paths.cache_dir(), None);
    assert_eq!(paths.gpclient_log_file(), None);
    assert_eq!(paths.diagnostics_file(), None);
}

#[test]
fn lock_candidates_use_override_first_and_dedup() {
    let default_paths = PlatformPaths::new(EnvSnapshot::new());
    assert_eq!(
        default_paths.gpclient_lock_candidates(),
        vec![
            PathBuf::from("/run/gpclient.lock"),
            PathBuf::from("/var/run/gpclient.lock"),
        ]
    );
    assert_eq!(default_paths.gpclient_lock_override(), None);

    let custom =
        PlatformPaths::new(EnvSnapshot::new().with("PORTALIS_GPCLIENT_LOCK", "/tmp/custom.lock"));
    assert_eq!(
        custom.gpclient_lock_candidates(),
        vec![
            PathBuf::from("/tmp/custom.lock"),
            PathBuf::from("/run/gpclient.lock"),
            PathBuf::from("/var/run/gpclient.lock"),
        ]
    );
    assert_eq!(
        custom.primary_gpclient_lock(),
        Some(PathBuf::from("/tmp/custom.lock"))
    );

    let deduped =
        PlatformPaths::new(EnvSnapshot::new().with("PORTALIS_GPCLIENT_LOCK", "/run/gpclient.lock"));
    assert_eq!(
        deduped.gpclient_lock_candidates(),
        vec![
            PathBuf::from("/run/gpclient.lock"),
            PathBuf::from("/var/run/gpclient.lock"),
        ]
    );

    let empty = PlatformPaths::new(EnvSnapshot::new().with("PORTALIS_GPCLIENT_LOCK", ""));
    assert_eq!(empty.gpclient_lock_override(), None);
    assert_eq!(empty.gpclient_lock_candidates().len(), 2);
}

#[test]
fn paths_are_pure_and_do_not_create_directories() {
    let dir = crate::platform::linux::test_support::TempDir::new("paths-pure");
    let root = dir.path();
    let env = EnvSnapshot::new()
        .with("HOME", root.join("home"))
        .with("XDG_CONFIG_HOME", root.join("cfg"))
        .with("XDG_CACHE_HOME", root.join("cache"));
    let paths = PlatformPaths::new(env);
    let _ = paths.config_file();
    let _ = paths.gpclient_log_file();
    let _ = paths.diagnostics_file();
    assert!(!root.join("home").exists());
    assert!(!root.join("cfg").exists());
    assert!(!root.join("cache").exists());
}

#[test]
fn official_logs_and_download_dir_resolve_from_home() {
    let paths = PlatformPaths::new(EnvSnapshot::new().with("HOME", "/home/alice"));
    assert_eq!(
        paths.official_log_files(),
        vec![PathBuf::from("/home/alice/.GlobalProtect/PanGPA.log")]
    );
    assert_eq!(
        paths.download_dir_with(None),
        Some(PathBuf::from("/home/alice/Downloads"))
    );
    let user_dirs = "# comment\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
    assert_eq!(
        paths.download_dir_with(Some(user_dirs)),
        Some(PathBuf::from("/home/alice/Téléchargements"))
    );
    assert_eq!(
        paths.download_dir_with(Some("XDG_DOWNLOAD_DIR=\"$HOME/\"")),
        Some(PathBuf::from("/home/alice/Downloads"))
    );

    let env_override = PlatformPaths::new(
        EnvSnapshot::new()
            .with("HOME", "/home/alice")
            .with("XDG_DOWNLOAD_DIR", "/data/dl"),
    );
    assert_eq!(
        env_override.download_dir_with(Some(user_dirs)),
        Some(PathBuf::from("/data/dl"))
    );

    let empty = PlatformPaths::new(EnvSnapshot::new());
    assert!(empty.official_log_files().is_empty());
    assert_eq!(empty.download_dir_with(None), None);
}
