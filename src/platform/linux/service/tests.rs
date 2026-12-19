use super::*;
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::linux::tools::LinuxToolLocator;
use std::ffi::OsStr;

fn args_of(spec: &CommandSpec) -> Vec<String> {
    spec.args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn locator(path_dir: &Path) -> LinuxToolLocator {
    LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.to_path_buf()])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
}

fn probe_runner(systemd_probe_ok: bool) -> Arc<FakeRunner> {
    FakeRunner::new(move |spec| {
        let args = args_of(spec);
        if args == ["--user", "show-environment"] {
            if systemd_probe_ok {
                Ok(fake_output(0, "", ""))
            } else {
                Ok(fake_output(1, "", "Failed to connect to bus"))
            }
        } else {
            Ok(fake_output(1, "", "unexpected command"))
        }
    })
}

#[test]
fn systemd_status_and_actions_use_expected_commands() {
    let runner = FakeRunner::new(|spec| {
        let args = args_of(spec);
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["--user", "show-environment"] => Ok(fake_output(0, "", "")),
            ["--user", "is-active", "gpa.service"] => Ok(fake_output(0, "active\n", "")),
            ["is-active", "gpd.service"] => Ok(fake_output(3, "inactive\n", "")),
            ["--user", "start", "gpa.service"] => Ok(fake_output(0, "", "")),
            ["stop", "gpd.service"] => Ok(fake_output(0, "", "")),
            _ => Ok(fake_output(1, "", "unexpected")),
        }
    });
    let manager = SystemdServiceManager::new(runner.clone(), PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(manager.backend(), ServiceBackendKind::Systemd);
    assert!(manager.supports(Service::Gpa));
    assert!(manager.supports(Service::Gpd));
    assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Active);
    assert_eq!(
        manager.status(Service::Gpd).unwrap(),
        ServiceState::Inactive
    );
    manager.start(Service::Gpa).expect("start gpa");
    manager.stop(Service::Gpd).expect("stop gpd");

    let calls = runner.calls();
    let status_gpa = &calls[0];
    assert_eq!(status_gpa.program, PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(
        args_of(status_gpa),
        vec!["--user", "is-active", "gpa.service"]
    );
    assert_eq!(status_gpa.timeout, STATUS_TIMEOUT);
    assert_eq!(
        status_gpa.env.get(OsStr::new("LC_ALL")),
        Some(&OsString::from("C"))
    );
    assert_eq!(args_of(&calls[1]), vec!["is-active", "gpd.service"]);
    assert_eq!(args_of(&calls[2]), vec!["--user", "start", "gpa.service"]);
    assert_eq!(args_of(&calls[3]), vec!["stop", "gpd.service"]);
    assert_eq!(calls[2].timeout, ACTION_TIMEOUT);
}

#[test]
fn systemd_probe_is_cached_and_uses_short_bus_check() {
    let runner = probe_runner(true);
    let manager = SystemdServiceManager::new(runner.clone(), PathBuf::from("/usr/bin/systemctl"));
    assert!(manager.is_usable());
    assert!(manager.is_usable());
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(args_of(&calls[0]), vec!["--user", "show-environment"]);
    assert_eq!(calls[0].timeout, PROBE_TIMEOUT);

    let failed = probe_runner(false);
    let manager = SystemdServiceManager::new(failed, PathBuf::from("/usr/bin/systemctl"));
    assert!(!manager.is_usable());
}

#[test]
fn systemd_never_reports_active_from_failures_or_unknown_output() {
    let bus_failure = FakeRunner::new(|spec| {
        if args_of(spec) == ["--user", "show-environment"] {
            Ok(fake_output(0, "", ""))
        } else {
            Ok(fake_output(1, "", "Failed to connect to bus"))
        }
    });
    let manager = SystemdServiceManager::new(bus_failure, PathBuf::from("/usr/bin/systemctl"));
    let error = manager.status(Service::Gpa).unwrap_err();
    assert!(matches!(error, ServiceError::Unavailable { .. }));
    assert_ne!(
        manager.status(Service::Gpa).ok(),
        Some(ServiceState::Active)
    );

    let empty_failure = FakeRunner::new(|_| Ok(fake_output(1, "", "")));
    let manager = SystemdServiceManager::new(empty_failure, PathBuf::from("/usr/bin/systemctl"));
    let error = manager.status(Service::Gpa).unwrap_err();
    assert!(matches!(error, ServiceError::Failed { .. }));

    let empty_success = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let manager = SystemdServiceManager::new(empty_success, PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Unknown);

    let activating = FakeRunner::new(|_| Ok(fake_output(0, "activating\n", "")));
    let manager = SystemdServiceManager::new(activating, PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(manager.status(Service::Gpa).unwrap(), ServiceState::Unknown);

    let failed_state = FakeRunner::new(|_| Ok(fake_output(3, "failed\n", "")));
    let manager = SystemdServiceManager::new(failed_state, PathBuf::from("/usr/bin/systemctl"));
    assert_eq!(
        manager.status(Service::Gpd).unwrap(),
        ServiceState::Inactive
    );
}

#[test]
fn systemd_start_failure_timeout_and_parser() {
    assert_eq!(
        parse_systemctl_is_active("active\n"),
        Some(ServiceState::Active)
    );
    assert_eq!(
        parse_systemctl_is_active("inactive\n"),
        Some(ServiceState::Inactive)
    );
    assert_eq!(
        parse_systemctl_is_active("activating\n"),
        Some(ServiceState::Unknown)
    );
    assert_eq!(parse_systemctl_is_active(""), None);
    assert_eq!(parse_systemctl_is_active("Failed to connect"), None);

    let failed = FakeRunner::new(|_| Ok(fake_output(1, "", "Unit gpa.service not found.")));
    let manager = SystemdServiceManager::new(failed, PathBuf::from("/usr/bin/systemctl"));
    let error = manager.start(Service::Gpa).unwrap_err();
    match error {
        ServiceError::Failed { message, exit_code } => {
            assert!(message.contains("not found"));
            assert_eq!(exit_code, Some(1));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let timeout = FakeRunner::new(|spec| {
        Err(CommandError::Timeout {
            program: spec.program.clone(),
            timeout: spec.timeout,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let manager = SystemdServiceManager::new(timeout, PathBuf::from("/usr/bin/systemctl"));
    assert!(matches!(
        manager.status(Service::Gpa),
        Err(ServiceError::Timeout { .. })
    ));
    assert!(matches!(
        manager.start(Service::Gpa),
        Err(ServiceError::Timeout { .. })
    ));
}

#[test]
fn openrc_adapter_handles_system_service_and_rejects_user_service() {
    assert_eq!(
        parse_openrc_status(true, " * status: started\n"),
        ServiceState::Active
    );
    assert_eq!(
        parse_openrc_status(false, " * status: stopped\n"),
        ServiceState::Inactive
    );
    assert_eq!(
        parse_openrc_status(false, " * status: crashed\n"),
        ServiceState::Inactive
    );
    assert_eq!(
        parse_openrc_status(false, "\x1b[31m * status: stopped\x1b[0m\n"),
        ServiceState::Inactive
    );
    assert_eq!(parse_openrc_status(true, ""), ServiceState::Unknown);
    assert_eq!(parse_openrc_status(false, ""), ServiceState::Inactive);

    let dir = TempDir::new("service-openrc");
    let rc_service = write_fake_executable(dir.path(), "rc-service");
    let runner = FakeRunner::new(|spec| {
        let args = args_of(spec);
        match args.as_slice() {
            [svc, action] if svc == "gpd" && action == "status" => {
                Ok(fake_output(0, " * status: started\n", ""))
            }
            [svc, action] if svc == "gpd" && action == "start" => Ok(fake_output(0, "", "")),
            _ => Ok(fake_output(1, "", "unexpected")),
        }
    });
    let manager = OpenRcServiceManager::new(runner.clone(), rc_service.clone());
    assert_eq!(manager.backend(), ServiceBackendKind::OpenRc);
    assert!(!manager.supports(Service::Gpa));
    assert!(manager.supports(Service::Gpd));
    assert!(manager.is_usable());
    assert_eq!(
        manager.status(Service::Gpa).unwrap(),
        ServiceState::Unavailable
    );
    assert!(matches!(
        manager.start(Service::Gpa),
        Err(ServiceError::Unsupported { .. })
    ));
    assert_eq!(manager.status(Service::Gpd).unwrap(), ServiceState::Active);
    manager.start(Service::Gpd).expect("start gpd");
    let calls = runner.calls();
    assert_eq!(calls[0].program, rc_service);
    assert_eq!(args_of(&calls[0]), vec!["gpd", "status"]);
    assert_eq!(args_of(&calls[1]), vec!["gpd", "start"]);
}

#[test]
fn runit_adapter_handles_system_service_and_rejects_user_service() {
    assert_eq!(
        parse_runit_status(true, "run: gpd: (pid 123) 5s; run: log: (pid 124) 5s\n"),
        ServiceState::Active
    );
    assert_eq!(
        parse_runit_status(false, "down: gpd: 3s\n"),
        ServiceState::Inactive
    );
    assert_eq!(
        parse_runit_status(false, "fail: gpd: unable to start\n"),
        ServiceState::Inactive
    );
    assert_eq!(parse_runit_status(true, ""), ServiceState::Unknown);
    assert_eq!(parse_runit_status(false, ""), ServiceState::Inactive);

    let dir = TempDir::new("service-runit");
    let sv_path = write_fake_executable(dir.path(), "sv");
    let runner = FakeRunner::new(|spec| {
        let args = args_of(spec);
        match args.as_slice() {
            [action, svc] if action == "status" && svc == "gpd" => {
                Ok(fake_output(0, "run: gpd: (pid 42) 1s\n", ""))
            }
            [action, svc] if action == "start" && svc == "gpd" => Ok(fake_output(0, "", "")),
            _ => Ok(fake_output(1, "", "unexpected")),
        }
    });
    let manager = RunitServiceManager::new(runner.clone(), sv_path.clone());
    assert_eq!(manager.backend(), ServiceBackendKind::Runit);
    assert!(!manager.supports(Service::Gpa));
    assert!(manager.supports(Service::Gpd));
    assert!(manager.is_usable());
    assert_eq!(
        manager.status(Service::Gpa).unwrap(),
        ServiceState::Unavailable
    );
    assert!(matches!(
        manager.start(Service::Gpa),
        Err(ServiceError::Unsupported { .. })
    ));
    assert_eq!(manager.status(Service::Gpd).unwrap(), ServiceState::Active);
    manager.start(Service::Gpd).expect("start gpd");
    let calls = runner.calls();
    assert_eq!(calls[0].program, sv_path);
    assert_eq!(args_of(&calls[0]), vec!["status", "gpd"]);
    assert_eq!(args_of(&calls[1]), vec!["start", "gpd"]);
}

#[test]
fn selection_prefers_systemd_then_openrc_then_runit_and_honours_override() {
    let bin = TempDir::new("service-select");
    let _ = write_fake_executable(bin.path(), "systemctl");
    let _ = write_fake_executable(bin.path(), "rc-service");
    let _ = write_fake_executable(bin.path(), "sv");

    let loc = locator(bin.path());
    let ok_runner: Arc<dyn CommandRunner> = probe_runner(true);
    let broker = detect_service_manager(&EnvSnapshot::new(), &loc, ok_runner);
    assert_eq!(broker.backend(), ServiceBackendKind::Systemd);
    assert!(broker.is_usable());

    let failing_runner: Arc<dyn CommandRunner> = probe_runner(false);
    let broker = detect_service_manager(&EnvSnapshot::new(), &loc, failing_runner);
    assert_eq!(broker.backend(), ServiceBackendKind::OpenRc);
    assert!(broker.is_usable());

    let only_sv = TempDir::new("service-select-sv");
    write_fake_executable(only_sv.path(), "sv");
    let runner: Arc<dyn CommandRunner> = probe_runner(false);
    let broker = detect_service_manager(&EnvSnapshot::new(), &locator(only_sv.path()), runner);
    assert_eq!(broker.backend(), ServiceBackendKind::Runit);

    let empty = TempDir::new("service-select-empty");
    let runner: Arc<dyn CommandRunner> = probe_runner(false);
    let broker = detect_service_manager(&EnvSnapshot::new(), &locator(empty.path()), runner);
    assert_eq!(broker.backend(), ServiceBackendKind::None);
    assert!(!broker.is_usable());
    assert_eq!(
        broker.status(Service::Gpd).unwrap(),
        ServiceState::Unavailable
    );
    assert!(matches!(
        broker.start(Service::Gpd),
        Err(ServiceError::Unsupported { .. })
    ));

    let env = EnvSnapshot::new().with("PORTALIS_SERVICE_MANAGER", "none");
    let runner: Arc<dyn CommandRunner> = probe_runner(true);
    let broker = detect_service_manager(&env, &loc, runner);
    assert_eq!(broker.backend(), ServiceBackendKind::None);

    let env = EnvSnapshot::new().with("PORTALIS_SERVICE_MANAGER", "openrc");
    let runner: Arc<dyn CommandRunner> = probe_runner(true);
    let broker = detect_service_manager(&env, &loc, runner);
    assert_eq!(broker.backend(), ServiceBackendKind::OpenRc);

    let env = EnvSnapshot::new().with("PORTALIS_SERVICE_MANAGER", "runit");
    let runner: Arc<dyn CommandRunner> = probe_runner(false);
    let broker = detect_service_manager(&env, &loc, runner);
    assert_eq!(broker.backend(), ServiceBackendKind::Runit);

    let env = EnvSnapshot::new().with("PORTALIS_SERVICE_MANAGER", "systemd");
    let runner: Arc<dyn CommandRunner> = probe_runner(false);
    let broker = detect_service_manager(&env, &loc, runner);
    assert_eq!(broker.backend(), ServiceBackendKind::None);

    let env = EnvSnapshot::new().with("PORTALIS_SERVICE_MANAGER", "bogus");
    let runner: Arc<dyn CommandRunner> = probe_runner(true);
    let broker = detect_service_manager(&env, &loc, runner);
    assert_eq!(broker.backend(), ServiceBackendKind::Systemd);
}
