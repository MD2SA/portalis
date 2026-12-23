use super::*;

#[test]
fn gpclient_disconnect_refuses_connecting_process_without_lock_file() {
    let dir = TempDir::new("gpclient-disconnect-no-lock");
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(Ok(ok_output())),
    );
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let missing = dir.join("missing.lock");
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing.clone()]);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(error.message().contains("without a valid lock file"));
    assert!(error.message().contains(&missing.display().to_string()));
    assert!(privileges.calls().is_empty());
}

#[test]
fn gpclient_disconnect_is_noop_when_no_tunnel_is_running() {
    let dir = TempDir::new("gpclient-disconnect-noop");
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let (platform, _) = disconnect_platform(
        &dir,
        FakeProcessInspector::new(1000),
        Arc::clone(&privileges),
    );
    let backend =
        GpclientBackend::new(platform).with_lock_candidates(vec![dir.join("missing.lock")]);
    backend
        .gpclient_disconnect()
        .expect("nothing to disconnect");
    assert!(privileges.calls().is_empty());
}

#[test]
fn gpclient_disconnect_uses_privilege_broker_when_lock_verifies_tunnel() {
    let dir = TempDir::new("gpclient-disconnect-lock");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, gpclient) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
    backend
        .gpclient_disconnect()
        .expect("verified lock disconnects");
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::RunPrivileged {
            timeout: Duration::from_secs(30),
            program: gpclient,
            args: vec!["disconnect".to_string()],
        }]
    );
}

#[test]
fn gpclient_disconnect_falls_back_across_lock_candidates() {
    let dir = TempDir::new("gpclient-disconnect-candidates");
    let missing = dir.join("missing.lock");
    let valid = lock_file(&dir, "valid.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing, valid]);
    backend
        .gpclient_disconnect()
        .expect("second candidate verifies");
    assert_eq!(privileges.calls().len(), 1);
}

#[test]
fn helperless_detached_disconnect_spawns_sudo_gpclient_disconnect() {
    let dir = TempDir::new("gpclient-detached-disconnect");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let sudo_path = dir.write_script("sudo", "exit 0");
    let runner = FakeRunner::new(|_| Ok(ok_output()));
    let commands: Arc<dyn CommandRunner> = runner.clone();
    let privileges: Arc<dyn PrivilegeBroker> = Arc::new(SudoPrivilegeBroker::new(
        Arc::clone(&commands),
        sudo_path.clone(),
    ));
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);

    backend
        .gpclient_disconnect_detached()
        .expect("detached disconnect");

    let calls = runner.detached_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, sudo_path);
    let args: Vec<String> = calls[0]
        .args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec![
            "-n".to_string(),
            gpclient_path.display().to_string(),
            "disconnect".to_string(),
        ]
    );
    assert_eq!(calls[0].stdin, StdioConfig::Null);
    assert_eq!(
        calls[0].env.get(std::ffi::OsStr::new("LC_ALL")),
        Some(&"C".into())
    );
    assert!(runner.calls().is_empty());
}

#[test]
fn gpclient_disconnect_classifies_credentials_timeout_and_failure() {
    let dir = TempDir::new("gpclient-disconnect-errors");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(Err(PrivilegeError::CredentialsRequired {
                message: "sudo: a password is required".to_string(),
            }))
            .with_run_result(Err(PrivilegeError::Timeout {
                message: "sudo command timed out after 30s".to_string(),
            }))
            .with_run_result(Err(PrivilegeError::Failed {
                message: "sudo failed (exit status: 1)".to_string(),
                exit_code: Some(1),
            })),
    );
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock.clone()]);

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::CredentialsRequired { .. }));
    assert_eq!(error.message(), "sudo: a password is required");

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Timeout { .. }));
    assert_eq!(error.message(), "gpclient disconnect timed out after 30s");

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(
        error.message(),
        "sudo gpclient disconnect failed (exit status: 1)"
    );
}

#[test]
fn gpclient_disconnect_refuses_unknown_lock_pid_and_proceeds_on_unreadable_lock() {
    let dir = TempDir::new("gpclient-disconnect-unknown");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = FakeProcessInspector::new(1000).with_inspect_error(
        4242,
        ProcessError::PermissionDenied {
            pid: Some(4242),
            path: PathBuf::from("/proc/4242/comm"),
            detail: "denied".to_string(),
        },
    );
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(error
        .message()
        .contains("cannot verify gpclient state before disconnect"));
    assert!(privileges.calls().is_empty());

    // A root-only lock file is handed to sudo, which can read it itself.
    let dir = TempDir::new("gpclient-disconnect-unreadable");
    let unreadable = dir.write_file("gpclient.lock", b"4242:1234\n", 0o000);
    if std::fs::read_to_string(&unreadable).is_err() {
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let (platform, _) = disconnect_platform(
            &dir,
            FakeProcessInspector::new(1000),
            Arc::clone(&privileges),
        );
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![unreadable]);
        backend
            .gpclient_disconnect()
            .expect("unreadable lock should still invoke sudo");
        assert_eq!(privileges.calls().len(), 1);
    }
}

#[test]
fn sudo_authenticate_and_ready_delegate_to_platform_privilege_broker() {
    let dir = TempDir::new("gpclient-sudo");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_probe_ready(true)
            .with_authenticate_result(Ok(()))
            .with_authenticate_result(Err(PrivilegeError::Failed {
                message: "Sorry, try again.".to_string(),
                exit_code: Some(1),
            })),
    );
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    assert!(backend.sudo_connect_ready());
    backend.sudo_authenticate(b"secret").expect("first auth ok");
    let error = backend.sudo_authenticate(b"wrong").unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(error.message(), "Sorry, try again.");
    assert_eq!(
        privileges.calls(),
        vec![
            PrivilegeCall::ProbeReady {
                program: gpclient_path.clone(),
                args: vec!["connect".to_string(), "--help".to_string()],
            },
            PrivilegeCall::Authenticate { password_len: 6 },
            PrivilegeCall::Authenticate { password_len: 5 },
        ]
    );

    let empty = TempDir::new("gpclient-sudo-missing");
    let privileges = Arc::new(FakePrivilegeBroker::new(
        PrivilegeKind::Sudo,
        Some(PathBuf::from("/usr/bin/sudo")),
    ));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(empty.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    assert!(!GpclientBackend::new(platform).sudo_connect_ready());
    assert!(privileges.calls().is_empty());
}

#[test]
fn describe_uses_resolved_tools_and_privilege_broker() {
    let dir = TempDir::new("gpclient-describe");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let gpauth_path = write_fake_executable(dir.path(), "gpauth");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let privileges = Arc::new(FakePrivilegeBroker::new(
        PrivilegeKind::Sudo,
        Some(PathBuf::from("/usr/bin/sudo")),
    ));
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
    let described = backend.describe_gpclient(&direct);
    assert!(described.starts_with(&format!("sudo -n {}", gpclient_path.display())));
    assert!(described.contains("connect --cookie-on-stdin --as-gateway"));
    assert!(described.contains("vpn.iscte-iul.pt"));
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::Describe {
            program: gpclient_path,
            args: gpclient_connect_args(&direct),
        }]
    );

    let described_auth = backend.describe_gpauth(&direct);
    assert_eq!(
        described_auth,
        format!(
            "{} vpn.iscte-iul.pt --browser --gateway --os Windows",
            gpauth_path.display()
        )
    );
    assert!(!described_auth.contains("sudo"));
}

#[test]
fn log_path_and_tail_use_platform_paths() {
    let dir = TempDir::new("gpclient-log");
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
    let expected = dir.join("cache/portalis/gpclient.log");
    assert_eq!(backend.gpclient_log_path(), Some(expected.clone()));
    assert!(backend
        .gpclient_log_tail(2)
        .unwrap_err()
        .message()
        .contains("reading"));
    std::fs::create_dir_all(expected.parent().unwrap()).unwrap();
    std::fs::write(&expected, "a\nb\nc\n").unwrap();
    assert_eq!(backend.gpclient_log_tail(2).unwrap(), vec!["b", "c"]);
    assert_eq!(backend.gpclient_log_tail(10).unwrap(), vec!["a", "b", "c"]);

    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    assert_eq!(backend.gpclient_log_path(), None);
    assert_eq!(
        backend.gpclient_log_tail(1).unwrap_err().message(),
        "cannot determine cache directory"
    );
}

#[test]
fn vpn_backend_trait_delegates_to_gpclient_backend() {
    let dir = TempDir::new("gpclient-trait");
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
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![]);
    let trait_backend: &dyn VpnBackend = &backend;
    assert_eq!(trait_backend.kind(), Backend::Gpclient);
    assert!(trait_backend.gpclient_disconnect().is_ok());
    assert!(trait_backend.gpclient_log_path().is_some());
}
