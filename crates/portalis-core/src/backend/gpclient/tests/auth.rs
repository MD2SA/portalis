use super::*;

#[test]
fn gpclient_auth_success_runs_gpauth_and_probes_sudo_ready() {
    let dir = TempDir::new("gpclient-auth-ok");
    dir.write_script(
        "gpauth",
        "printf 'cookie-value\\n'; printf 'log line\\n' >&2",
    );
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_probe_ready(false),
    );
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let control = Arc::new(AuthControl::new());
    let result = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            control.clone(),
        )
        .expect("auth result");
    assert_eq!(result.cookie, "cookie-value");
    assert_eq!(result.logs, vec!["log line"]);
    assert!(!result.sudo_ready);
    assert_eq!(control.pid(), 0);
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::ProbeReady {
            program: gpclient_path,
            args: vec!["connect".to_string(), "--help".to_string()],
        }]
    );
}

#[test]
fn sudo_probe_args_match_connect_shape() {
    let mut options = ConnectionOptions::default();
    assert_eq!(sudo_probe_args(&options), ["connect", "--help"]);
    options.ignore_tls_errors = true;
    assert_eq!(
        sudo_probe_args(&options),
        ["--ignore-tls-errors", "connect", "--help"]
    );
    options.fix_openssl = true;
    assert_eq!(
        sudo_probe_args(&options),
        ["--ignore-tls-errors", "--fix-openssl", "connect", "--help"]
    );
    options.ignore_tls_errors = false;
    assert_eq!(
        sudo_probe_args(&options),
        ["--fix-openssl", "connect", "--help"]
    );
}

#[test]
fn gpclient_auth_rejects_failure_payloads_and_reports_exit_errors() {
    let setup = |name: &str, body: &str| {
        let dir = TempDir::new(name);
        dir.write_script("gpauth", body);
        write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
            Arc::new(FakeServiceManager::new()),
        );
        (dir, GpclientBackend::new(platform))
    };

    let (_dir, backend) = setup(
        "gpclient-auth-json",
        "printf '{\"failure\":\"No such file or directory\"}'",
    );
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(error.message(), "gpauth failed: No such file or directory");

    let (_dir, backend) = setup("gpclient-auth-stderr", "printf 'bad auth' >&2; exit 2");
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(error.message(), "bad auth");

    let (_dir, backend) = setup("gpclient-auth-empty", "exit 2");
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert!(error.message().contains("gpauth failed (exit"));
}

#[test]
fn gpclient_auth_cancellation_terminates_and_reaps_child() {
    let dir = TempDir::new("gpclient-auth-cancel");
    let pid_file = dir.join("pid");
    let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
    dir.write_script("gpauth", &script);
    write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = Arc::new(GpclientBackend::new(platform));
    let control = Arc::new(AuthControl::new());
    let worker = {
        let backend = Arc::clone(&backend);
        let control = Arc::clone(&control);
        std::thread::spawn(move || {
            backend.gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                control,
            )
        })
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while !pid_file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    control.cancel();
    let result = worker.join().expect("auth worker");
    let error = result.expect_err("cancelled auth should fail");
    assert_eq!(error, BackendError::Cancelled);
    assert_eq!(error.to_string(), AUTH_CANCELLED);
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid");
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(control.pid(), 0);
}

#[test]
fn gpclient_start_reports_immediate_sudo_exit_as_password_required() {
    let dir = TempDir::new("gpclient-start-sudo-exit");
    let marker = dir.join("sudo-args");
    let script = format!(
        "echo \"$*\" >> '{}'\ncase \"$*\" in\n  *--help*) echo 'sudo: a password is required' >&2; exit 1 ;;\nesac\necho 'sudo: a password is required' >&2\nexit 1",
        marker.display()
    );
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, gpclient_path) = start_fixture(&dir, env, &script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => {
            assert!(!exit.status.success());
            assert!(exit.needs_sudo);
            assert!(exit
                .log
                .iter()
                .any(|line| line.contains("password is required")));
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("sudo exited immediately but was reported as a running tunnel");
        }
    }
    let invoked = std::fs::read_to_string(&marker).unwrap_or_default();
    assert!(invoked.lines().any(|line| line.starts_with("-n ")
        && line.contains(&gpclient_path.display().to_string())
        && line.contains("connect --cookie-on-stdin")));
    let log_path = dir.join("cache/portalis/gpclient.log");
    let mode = std::fs::metadata(&log_path)
        .expect("log metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn gpclient_start_distinguishes_real_early_failure_from_sudo_password() {
    let dir = TempDir::new("gpclient-start-real-failure");
    let script =
        "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\necho 'gpclient: cookie rejected' >&2\nexit 2";
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, script);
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
            assert!(exit.log.iter().any(|line| line.contains("cookie rejected")));
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("failing gpclient was reported as a running tunnel");
        }
    }
}

#[test]
fn gpclient_start_password_mode_sends_a_line_and_omits_browser() {
    let dir = TempDir::new("gpclient-start-password");
    let marker = dir.join("stdin");
    let args_marker = dir.join("args");
    let script = format!(
        "echo \"$*\" >> '{}'\ncase \"$*\" in\n  *--help*) exit 0 ;;\nesac\ncat > '{}'\nexit 3",
        args_marker.display(),
        marker.display()
    );
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, &script);
    let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    target.options.auth_method = crate::config::AuthMethod::Password;
    match backend
        .gpclient_start("secret", &target)
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => assert_eq!(exit.status.code(), Some(3)),
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("password start was reported as a running tunnel");
        }
    }
    assert_eq!(
        std::fs::read_to_string(&marker).expect("stdin payload"),
        "secret\n"
    );
    let invoked = std::fs::read_to_string(&args_marker).unwrap_or_default();
    let line = invoked
        .lines()
        .find(|line| line.starts_with("-n "))
        .expect("sudo invocation");
    assert!(line.contains("connect --passwd-on-stdin"));
    assert!(!line.contains("--browser"));
    assert!(!line.contains("--cookie-on-stdin"));
}

#[test]
fn gpclient_start_returns_child_that_survives_grace_period() {
    let dir = TempDir::new("gpclient-start-running");
    let script = "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\nexec sleep 30";
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("start result")
    {
        GpclientStart::Running(child) => {
            let pid = child.pid();
            {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
            }
            assert!(!Path::new(&format!("/proc/{pid}")).exists());
        }
        GpclientStart::EarlyExit(exit) => {
            panic!("live tunnel reported as early exit: {exit:?}")
        }
    }
}

#[test]
fn gpclient_start_reports_missing_cache_directory() {
    let dir = TempDir::new("gpclient-start-no-cache");
    write_fake_executable(dir.path(), "gpclient");
    dir.write_script("sudo", "exit 0");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges: Arc<dyn PrivilegeBroker> =
        Arc::new(SudoPrivilegeBroker::new(commands.clone(), dir.join("sudo")));
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let error = backend
        .gpclient_start(
            "cookie",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .unwrap_err();
    assert!(matches!(error, BackendError::Unavailable { .. }));
    assert_eq!(error.message(), "cannot determine cache directory");
}

#[test]
fn tool_resolution_only_uses_no_backend_when_the_tool_is_missing() {
    use crate::failure::FailureKind;
    use crate::platform::{ResolvedTool, ToolId, ToolLocator, Unavailable, UnavailableReason};

    struct DeniedTools;

    impl ToolLocator for DeniedTools {
        fn resolve(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable> {
            Err(Unavailable::new(
                tool,
                UnavailableReason::PermissionDenied {
                    path: PathBuf::from("/usr/bin/gpclient"),
                    detail: "denied".to_string(),
                },
            ))
        }
    }

    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(DeniedTools),
        unused_runner(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let denied = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(denied.failure().kind, FailureKind::Unknown);
    assert!(
        denied.message().contains("permission denied"),
        "{}",
        denied.message()
    );

    let empty = TempDir::new("gpclient-tool-missing");
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(empty.path())),
        unused_runner(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let missing = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(missing.failure().kind, FailureKind::NoBackend);
}

#[test]
fn early_start_exit_kills_surviving_process_group_members() {
    let pid_file =
        std::env::temp_dir().join(format!("portalis-early-exit-member-{}", std::process::id()));
    let _ = std::fs::remove_file(&pid_file);
    let script = format!(
        "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 17",
        pid_file.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn early-exit test process");
    let mut guard = ChildGuard::new_group(managed_std_child(child, true));
    let member_pid = loop {
        if let Ok(value) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = value.trim().parse::<u32>() {
                break pid;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    let status = wait_for_early_exit(&mut guard, Duration::from_secs(2))
        .expect("leader should exit during startup grace");
    assert_eq!(status.code(), Some(17));
    let mut stopped = false;
    for _ in 0..100 {
        let state = std::fs::read_to_string(format!("/proc/{member_pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.trim_start().chars().next())
            });
        if !matches!(state, Some('R' | 'S' | 'D' | 'T')) {
            stopped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(stopped, "early-exit helper is still running");
    let _ = std::fs::remove_file(pid_file);
}
