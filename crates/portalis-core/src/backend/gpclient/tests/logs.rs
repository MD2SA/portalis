use super::*;

#[test]
fn log_tail_decodes_invalid_utf8_and_keeps_gateway_lines() {
    let dir = TempDir::new("gpclient-log-utf8");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let path = dir.join("cache/portalis/gpclient.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        b"start \xff\nFound 2 gateways in portal config\nAuto-gateway: attempting gateway gw.example.com (192.0.2.1)\n",
    )
    .unwrap();

    let lines = backend.gpclient_log_tail(10).unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "start \u{FFFD}");
    assert_eq!(lines[1], "Found 2 gateways in portal config");

    let gateways = backend.known_gateways();
    assert_eq!(gateways.len(), 1);
    assert_eq!(gateways[0].name, "gw.example.com");
    assert_eq!(gateways[0].host, "192.0.2.1");
}

#[test]
fn log_tail_reads_only_the_last_megabyte_and_drops_the_partial_first_line() {
    let dir = TempDir::new("gpclient-log-cap");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let path = dir.join("cache/portalis/gpclient.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut contents = b"old-line\n".to_vec();
    contents.extend(std::iter::repeat_n(b'a', 1024 * 1024));
    contents.extend_from_slice(b"\ntail one\ntail two\n");
    std::fs::write(&path, contents).unwrap();

    assert_eq!(
        backend.gpclient_log_tail(2).unwrap(),
        vec!["tail one", "tail two"]
    );
    assert_eq!(
        backend.gpclient_log_tail(3).unwrap(),
        vec!["tail one", "tail two"]
    );
}

#[test]
fn custom_hip_script_requires_a_resolved_hip_user() {
    let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    direct.options.hip = true;
    direct.options.hip_script = "/opt/hip/report.sh".to_string();

    let args = gpclient_connect_args_for(&direct, None);
    assert!(!args.iter().any(|arg| arg.starts_with("--hip")));
    let args = gpclient_connect_args_for(&direct, Some(String::new()));
    assert!(!args.iter().any(|arg| arg.starts_with("--hip")));

    let error = super::args::gpclient_sudo_connect_args(&direct, None).unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(
        error.message(),
        "Cannot determine the current user for the custom HIP script. Clear it in Settings › Servers."
    );

    let args = super::args::gpclient_sudo_connect_args(&direct, Some("alice".to_string())).unwrap();
    assert!(args.contains(&"--hip=/opt/hip/report.sh".to_string()));
    assert!(args.contains(&"--hip-user=alice".to_string()));

    let args = super::args::gpclient_sudo_connect_args(&direct, Some("root".to_string()))
        .expect("root keeps custom script without --hip-user");
    assert!(args.contains(&"--hip=/opt/hip/report.sh".to_string()));
    assert!(!args.iter().any(|arg| arg.starts_with("--hip-user")));

    direct.options.hip_script.clear();
    assert!(gpclient_connect_args_for(&direct, None).contains(&"--hip".to_string()));
    assert!(super::args::gpclient_sudo_connect_args(&direct, None)
        .unwrap()
        .contains(&"--hip".to_string()));
}

#[test]
fn open_gpclient_log_creates_and_tightens_the_log_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("gpclient-log-create-mode");
    let path = dir.join("gpclient.log");
    let file = super::launch::open_gpclient_log(&path).expect("create log file");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    drop(file);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    std::fs::write(&path, b"old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let file = super::launch::open_gpclient_log(&path).expect("open existing log file");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    drop(file);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
