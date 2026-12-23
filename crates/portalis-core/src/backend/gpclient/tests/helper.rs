use super::*;

#[test]
fn helper_mode_spawns_pkexec_helper_writes_request_and_stops_via_stdin() {
    let dir = TempDir::new("gpclient-helper-start");
    let args_marker = dir.join("pkexec-args");
    let request_marker = dir.join("request");
    let control_marker = dir.join("control");
    let script = format!(
        "printf '%s\\n' \"$@\" > '{}'\n\
         IFS= read -r line\n\
         printf '%s' \"$line\" > '{}'\n\
         while IFS= read -r cmd; do\n\
           printf '%s\\n' \"$cmd\" >> '{}'\n\
           [ \"$cmd\" = stop ] && exit 0\n\
         done\n\
         exit 0",
        args_marker.display(),
        request_marker.display(),
        control_marker.display()
    );
    let (backend, pkexec) = helper_fixture(&dir, &script);

    assert!(backend.helper_path().is_some());
    assert!(backend.sudo_connect_ready());
    assert!(backend.sudo_connect_ready_for(&ConnectionOptions::default()));
    let target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    let described = backend.describe_gpclient(&target);
    assert_eq!(
        described,
        "pkexec /fake/portalis-helper connect (gpclient connect --cookie-on-stdin \
         --browser=auto --auto-gateway vpn.example.com)"
    );

    let child = match backend.gpclient_start("cookie-value", &target).unwrap() {
        GpclientStart::Running(child) => child,
        GpclientStart::EarlyExit(exit) => panic!("helper reported early exit: {exit:?}"),
    };

    let invoked = std::fs::read_to_string(&args_marker).expect("pkexec args");
    assert_eq!(
        invoked.lines().collect::<Vec<_>>(),
        vec!["/fake/portalis-helper", "connect"]
    );
    let _ = pkexec;

    let request_text = std::fs::read_to_string(&request_marker).expect("request line");
    assert_eq!(request_text.lines().count(), 1);
    let request: ConnectRequest =
        serde_json::from_str(&request_text).expect("ConnectRequest JSON line");
    assert_eq!(
        decode_hex(&request.payload_hex).expect("hex payload"),
        b"cookie-value"
    );
    assert_eq!(request.target.host, "vpn.example.com");
    assert_eq!(request.target.username, target.username);
    assert_eq!(request.target.mode, target.mode);

    let mut guard = ChildGuard::new_group(child);
    let report = guard.terminate().expect("termination report");
    assert!(report.status.unwrap().success());
    let control = std::fs::read_to_string(&control_marker).expect("control lines");
    assert_eq!(control, "stop\n");
}

#[test]
fn helper_mode_expands_tilde_paths_before_serializing_request() {
    let dir = TempDir::new("gpclient-helper-tilde");
    let request_marker = dir.join("request");
    let script = format!(
        "IFS= read -r line\n\
         printf '%s' \"$line\" > '{}'\n\
         while IFS= read -r cmd; do\n\
           [ \"$cmd\" = stop ] && exit 0\n\
         done\n\
         exit 0",
        request_marker.display()
    );
    let (backend, _) = helper_fixture(&dir, &script);
    let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    target.options.certificate = "~/certs/client.pem".to_string();
    target.options.ssl_key = "~/certs/client.key".to_string();
    target.options.hip = true;
    target.options.hip_script = "~/bin/hip.sh".to_string();
    target.options.vpnc_script = "~/bin/vpnc.sh".to_string();

    let child = match backend.gpclient_start("cookie-value", &target).unwrap() {
        GpclientStart::Running(child) => child,
        GpclientStart::EarlyExit(exit) => panic!("helper reported early exit: {exit:?}"),
    };
    let request_text = std::fs::read_to_string(&request_marker).expect("request line");
    let request: ConnectRequest =
        serde_json::from_str(&request_text).expect("ConnectRequest JSON line");
    assert_eq!(
        request.target.options.certificate,
        expand_home("~/certs/client.pem")
    );
    assert_eq!(
        request.target.options.ssl_key,
        expand_home("~/certs/client.key")
    );
    assert_eq!(
        request.target.options.hip_script,
        expand_home("~/bin/hip.sh")
    );
    assert_eq!(
        request.target.options.vpnc_script,
        expand_home("~/bin/vpnc.sh")
    );
    for value in [
        &request.target.options.certificate,
        &request.target.options.ssl_key,
        &request.target.options.hip_script,
        &request.target.options.vpnc_script,
    ] {
        assert!(!value.contains('~'));
        assert!(value.starts_with('/'));
    }

    let mut guard = ChildGuard::new_group(child);
    let _ = guard.terminate();
}

#[test]
fn helper_mode_rejects_oversized_cookie_or_password_before_spawning() {
    for auth_method in [
        crate::config::AuthMethod::Sso,
        crate::config::AuthMethod::Password,
    ] {
        let dir = TempDir::new("gpclient-helper-oversized");
        let marker = dir.join("spawned");
        let script = format!("touch '{}'\nexit 0", marker.display());
        let (backend, _) = helper_fixture(&dir, &script);
        let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
        target.options.auth_method = auth_method;
        let oversized = "x".repeat(MAX_PAYLOAD_BYTES + 1);
        let error = backend
            .gpclient_start(&oversized, &target)
            .expect_err("oversized credential must be rejected");
        assert!(matches!(error, BackendError::Failed { .. }));
        assert!(error.message().contains("too large"), "{}", error.message());
        assert!(!marker.exists(), "pkexec must not be spawned");
    }
}

#[test]
fn helper_mode_rejects_invalid_credentials_before_spawning() {
    for auth_method in [
        crate::config::AuthMethod::Sso,
        crate::config::AuthMethod::Password,
    ] {
        for credential in ["pw\nrest", "pw\r", "a\0b"] {
            let dir = TempDir::new("gpclient-helper-credential");
            let marker = dir.join("spawned");
            let script = format!("touch '{}'\nexit 0", marker.display());
            let (backend, _) = helper_fixture(&dir, &script);
            let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
            target.options.auth_method = auth_method;
            let error = backend
                .gpclient_start(credential, &target)
                .expect_err("unsafe credential must be rejected");
            assert!(matches!(error, BackendError::Failed { .. }));
            assert!(
                error.message().contains("newline or NUL"),
                "{}",
                error.message()
            );
            assert!(!marker.exists(), "pkexec must not be spawned");
        }
    }
}

#[test]
fn helper_mode_maps_polkit_cancel_and_denial_exit_codes() {
    for (code, expected) in [
        (126, "Polkit authorization was dismissed"),
        (127, "Polkit did not authorize the Portalis helper"),
    ] {
        let dir = TempDir::new(&format!("gpclient-helper-polkit-{code}"));
        let (backend, _) = helper_fixture(&dir, &format!("exit {code}"));
        let error = backend
            .gpclient_start(
                "cookie-value",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .expect_err("polkit failure must be reported");
        assert!(matches!(error, BackendError::Failed { .. }));
        assert_eq!(error.message(), expected);
        let failure = error.failure();
        assert_eq!(
            failure.kind,
            crate::failure::FailureKind::AuthorizationDismissed
        );
        assert_eq!(
            failure.summary,
            "Authorization was not granted. Connect again and approve the prompt."
        );
        assert_eq!(failure.detail.as_deref(), Some(expected));
    }
}

#[test]
fn helper_mode_early_gpclient_exit_does_not_need_sudo() {
    let dir = TempDir::new("gpclient-helper-early-exit");
    let script = format!(
        "printf '%s\\n' \"$@\" > '{}'\n\
         IFS= read -r line\n\
         echo 'gpclient: cookie rejected' >&2\n\
         exit 2",
        dir.join("pkexec-args").display()
    );
    let (backend, _) = helper_fixture(&dir, &script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => {
            assert_eq!(exit.status.code(), Some(2));
            assert!(!exit.needs_sudo);
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("failing helper was reported as a running tunnel");
        }
    }
}

#[test]
fn helper_mode_disconnect_runs_pkexec_helper_disconnect() {
    let dir = TempDir::new("gpclient-helper-disconnect");
    let pkexec = write_fake_executable(dir.path(), "pkexec");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let commands = FakeRunner::new(|_| Ok(ok_output()));
    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper");
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands.clone(),
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform)
        .with_lock_candidates(vec![lock])
        .with_helper_path(HELPER_PATH);

    backend.gpclient_disconnect().expect("helper disconnect");

    let calls = commands.calls();
    assert_eq!(calls.len(), 1);
    let spec = &calls[0];
    assert_eq!(spec.program, pkexec);
    assert_eq!(
        spec.args,
        vec![
            std::ffi::OsString::from(HELPER_PATH),
            std::ffi::OsString::from("disconnect"),
        ]
    );
    assert_eq!(spec.timeout, Duration::from_secs(30));
    assert_eq!(spec.stdin, StdioConfig::Null);
    assert_eq!(
        spec.env.get(&std::ffi::OsString::from("LC_ALL")),
        Some(&std::ffi::OsString::from("C"))
    );
}

#[test]
fn helper_mode_disconnect_maps_polkit_and_timeout_errors() {
    let dir = TempDir::new("gpclient-helper-disconnect-errors");
    write_fake_executable(dir.path(), "pkexec");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);

    for (code, expected) in [
        (126, "Polkit authorization was dismissed"),
        (127, "Polkit did not authorize the Portalis helper"),
    ] {
        let commands = FakeRunner::new(move |_| Ok(fake_output(code, "", "")));
        let platform = platform_with(
            EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(verified_inspector(4242, 1, &["gpclient", "connect"])),
            Arc::new(FakeNetworkProbe::none()),
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform)
            .with_lock_candidates(vec![lock.clone()])
            .with_helper_path(HELPER_PATH);
        let error = backend.gpclient_disconnect().unwrap_err();
        assert_eq!(error.message(), expected);
        let failure = error.failure();
        assert_eq!(
            failure.kind,
            crate::failure::FailureKind::AuthorizationDismissed
        );
        assert_eq!(
            failure.summary,
            "Authorization was not granted. Connect again and approve the prompt."
        );
    }

    let commands = FakeRunner::new(|_| {
        Err(CommandError::Timeout {
            program: PathBuf::from("/usr/bin/pkexec"),
            timeout: Duration::from_secs(30),
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform)
        .with_lock_candidates(vec![lock])
        .with_helper_path(HELPER_PATH);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Timeout { .. }));
    assert_eq!(error.message(), "gpclient disconnect timed out after 30s");
}

#[test]
fn privilege_override_controls_helper_detection() {
    let dir = TempDir::new("gpclient-helper-detect");
    write_fake_executable(dir.path(), "pkexec");
    write_fake_executable(dir.path(), "gpclient");

    let sudo_env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let sudo_platform = platform_with(
        sudo_env,
        Arc::new(locator_for(dir.path())),
        commands.clone(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(sudo_platform);
    assert!(backend.helper_path().is_none());
    assert!(!backend.sudo_connect_ready());
    assert!(!backend
        .describe_gpclient(&target(
            "vpn.example.com",
            ConnectMode::Portal,
            ClientOs::Linux
        ))
        .starts_with("pkexec"));

    let helper_platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(helper_platform);
    assert_eq!(backend.helper_path(), Some(Path::new(HELPER_PATH)));
    assert!(backend.sudo_connect_ready());
}
