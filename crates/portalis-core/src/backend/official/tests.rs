use super::*;
use crate::backend::test_support::{
    locator_for, platform_with, FakeNetworkProbe, FakePrivilegeBroker, FakeProcessInspector,
    FakeServiceManager, ServiceCall,
};
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::linux::LinuxCommandRunner;
use crate::platform::{CommandError, CommandRunner, EnvSnapshot, PrivilegeKind, ToolId};
use std::ffi::OsStr;
use std::sync::Arc;
use std::time::Instant;

fn args_of(spec: &CommandSpec) -> Vec<String> {
    spec.args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn platform_with_runner(
    dir: &TempDir,
    runner: Arc<dyn CommandRunner>,
    services: Arc<FakeServiceManager>,
) -> Arc<Platform> {
    platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        runner,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None)),
        services,
    )
}

#[test]
fn snapshot_parses_status_details_and_service_state() {
    let dir = TempDir::new("official-snapshot");
    let gp_path = write_fake_executable(dir.path(), "globalprotect");
    let runner = FakeRunner::new(|spec| {
        match args_of(spec).as_slice() {
            [a, b] if a == "show" && b == "--status" => {
                Ok(fake_output(0, "GlobalProtect status: Connected\n", ""))
            }
            [a, b] if a == "show" && b == "--details" => Ok(fake_output(
                0,
                "Gateway Name: vpn.example.com\nAssigned IP Address: 10.22.32.92\nProtocol: IPSec\nUptime(sec): 77\n",
                "",
            )),
            _ => Ok(fake_output(1, "", "unexpected")),
        }
    });
    let services =
        Arc::new(FakeServiceManager::new().with_state(Service::Gpa, ServiceState::Active));
    let command_runner: Arc<dyn CommandRunner> = runner.clone();
    let platform = platform_with_runner(&dir, command_runner, services.clone());
    let backend = OfficialBackend::new(platform);
    assert_eq!(backend.kind(), Backend::Official);
    assert!(backend.is_installed());

    let snapshot = backend.snapshot();
    assert_eq!(snapshot.backend, Backend::Official);
    assert!(snapshot.installed);
    assert_eq!(snapshot.status, "Connected");
    assert_eq!(snapshot.details.ip, "10.22.32.92");
    assert_eq!(snapshot.details.gateway, "vpn.example.com");
    assert_eq!(snapshot.details.protocol, "IPSec");
    assert_eq!(snapshot.details.uptime, "1m 17s");
    assert!(snapshot.gpa_active);
    assert!(snapshot.error.is_none());
    assert!(snapshot.tunnel_process.is_none());

    let calls = runner.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].program, gp_path);
    assert_eq!(args_of(&calls[0]), vec!["show", "--status"]);
    assert_eq!(calls[0].timeout, Duration::from_secs(60));
    assert_eq!(calls[0].env.get(OsStr::new("LC_ALL")), Some(&"C".into()));
    assert_eq!(services.calls(), vec![ServiceCall::Status(Service::Gpa)]);
}

#[test]
fn snapshot_reports_command_failure_without_faking_active() {
    let dir = TempDir::new("official-snapshot-error");
    write_fake_executable(dir.path(), "globalprotect");
    let runner = FakeRunner::new(|spec| {
        Err(CommandError::Timeout {
            program: spec.program.clone(),
            timeout: spec.timeout,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let services =
        Arc::new(FakeServiceManager::new().with_state(Service::Gpa, ServiceState::Unknown));
    let runner: Arc<dyn CommandRunner> = runner;
    let platform = platform_with_runner(&dir, runner, services);
    let backend = OfficialBackend::new(platform);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Error");
    assert!(snapshot.installed);
    assert!(!snapshot.gpa_active);
    assert!(snapshot
        .error
        .as_deref()
        .is_some_and(|error| error.contains("globalprotect show --status timed out after 60s")));
}

#[test]
fn gpa_active_is_true_only_for_verified_active_state() {
    let dir = TempDir::new("official-gpa-active");
    write_fake_executable(dir.path(), "globalprotect");
    let services = Arc::new(FakeServiceManager::new());
    let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let backend = OfficialBackend::new(platform_with_runner(&dir, runner, services.clone()));
    for (state, expected) in [
        (ServiceState::Active, true),
        (ServiceState::Inactive, false),
        (ServiceState::Unknown, false),
        (ServiceState::Unavailable, false),
    ] {
        services.set_state(Service::Gpa, state);
        assert_eq!(backend.gpa_active(), expected, "state {state:?}");
    }
}

#[test]
fn start_gpa_uses_service_manager_and_reports_typed_errors() {
    let dir = TempDir::new("official-start-gpa");
    write_fake_executable(dir.path(), "globalprotect");
    let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let services = Arc::new(FakeServiceManager::new().with_start_result(Err(
        ServiceError::Unsupported {
            service: Some(Service::Gpa),
            backend: crate::platform::ServiceBackendKind::None,
            message: "no service manager".to_string(),
        },
    )));
    let backend = OfficialBackend::new(platform_with_runner(&dir, runner, services.clone()));
    let error = backend.start_gpa().unwrap_err();
    assert!(matches!(error, BackendError::Unsupported { .. }));
    assert_eq!(error.message(), "no service manager");
    assert_eq!(services.calls(), vec![ServiceCall::Start(Service::Gpa)]);
}

#[test]
fn connect_uses_platform_spawn_and_preserves_lines_and_errors() {
    let dir = TempDir::new("official-connect");
    dir.write_script("globalprotect", "printf 'line one\\nline two\\n'");
    let services = Arc::new(FakeServiceManager::new());
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with_runner(&dir, commands, services);
    let backend = OfficialBackend::new(platform);
    let control = Arc::new(AuthControl::new());
    let output = backend
        .connect(" vpn.example.com ", "alice", control.clone())
        .expect("connect output");
    assert_eq!(output, vec!["line one", "line two"]);
    assert_eq!(control.pid(), 0);

    let fail_dir = TempDir::new("official-connect-fail");
    fail_dir.write_script("globalprotect", "printf 'auth failed' >&2; exit 2");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let backend = OfficialBackend::new(platform_with_runner(
        &fail_dir,
        commands,
        Arc::new(FakeServiceManager::new()),
    ));
    let error = backend
        .connect("vpn.example.com", "", Arc::new(AuthControl::new()))
        .unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(error.message(), "auth failed");
}

#[test]
fn connect_cancellation_terminates_and_reaps_child() {
    let dir = TempDir::new("official-connect-cancel");
    let pid_file = dir.join("pid");
    let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
    dir.write_script("globalprotect", &script);
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with_runner(&dir, commands, Arc::new(FakeServiceManager::new()));
    let backend = Arc::new(OfficialBackend::new(platform));
    let control = Arc::new(AuthControl::new());
    let worker = {
        let backend = Arc::clone(&backend);
        let control = Arc::clone(&control);
        std::thread::spawn(move || backend.connect("vpn.example.com", "", control))
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while !pid_file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    control.cancel();
    let result = worker.join().expect("connect worker");
    assert!(matches!(result, Err(BackendError::Cancelled)));
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid");
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(control.pid(), 0);
}

#[test]
fn connect_missing_tool_is_typed_unavailable() {
    let dir = TempDir::new("official-missing");
    let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let platform = platform_with_runner(&dir, runner, Arc::new(FakeServiceManager::new()));
    let backend = OfficialBackend::new(platform);
    assert!(!backend.is_installed());
    let error = backend
        .connect("vpn.example.com", "", Arc::new(AuthControl::new()))
        .unwrap_err();
    assert!(matches!(error, BackendError::Unavailable { .. }));
    assert!(error.message().contains("failed to run globalprotect"));
    let snapshot = backend.snapshot();
    assert!(!snapshot.installed);
    assert_eq!(snapshot.status, "Not installed");
    assert!(snapshot.error.is_some());
}

#[test]
fn disconnect_collect_log_and_ssl_only_commands() {
    let dir = TempDir::new("official-commands");
    let gp_path = write_fake_executable(dir.path(), "globalprotect");
    let runner = FakeRunner::new(|spec| match args_of(spec).join(" ").as_str() {
        "disconnect" => Ok(fake_output(0, "bye\n", "")),
        "collect-log" => Ok(fake_output(0, "", "")),
        "show --ssl-only" => Ok(fake_output(0, "SSL only: yes\n", "")),
        "set-config --ssl-only" => Ok(fake_output(0, "", "")),
        "set-config" => Ok(fake_output(0, "", "")),
        other => Ok(fake_output(1, "", &format!("unexpected {other}"))),
    });
    let services = Arc::new(FakeServiceManager::new());
    let command_runner: Arc<dyn CommandRunner> = runner.clone();
    let platform = platform_with_runner(&dir, command_runner, services);
    let backend = OfficialBackend::new(platform);
    assert_eq!(backend.disconnect().unwrap(), vec!["bye"]);
    assert_eq!(
        backend.collect_log().unwrap(),
        "log bundle written to ~/.GlobalProtect"
    );
    assert!(backend.ssl_only_status().unwrap());
    backend.set_ssl_only(true).unwrap();
    backend.set_ssl_only(false).unwrap();
    assert!(backend.toggle_ssl_only(false).unwrap());
    let calls = runner.calls();
    assert_eq!(calls[0].program, gp_path);
    assert_eq!(args_of(&calls[0]), vec!["disconnect"]);
    assert_eq!(args_of(&calls[1]), vec!["collect-log"]);
    assert_eq!(args_of(&calls[2]), vec!["show", "--ssl-only"]);
    assert_eq!(args_of(&calls[3]), vec!["set-config", "--ssl-only"]);
    assert_eq!(args_of(&calls[4]), vec!["set-config"]);
    assert_eq!(
        backend.describe_command(&["show", "--status"]),
        "globalprotect show --status"
    );
    assert_eq!(
        backend.describe_connect("vpn.example.com", "alice"),
        "globalprotect connect --portal vpn.example.com --username alice"
    );
    assert_eq!(ToolId::Globalprotect.binary_name(), "globalprotect");
}

#[test]
fn disconnect_failure_and_timeout_messages() {
    let dir = TempDir::new("official-disconnect-errors");
    write_fake_executable(dir.path(), "globalprotect");
    let failing = FakeRunner::new(|_| Ok(fake_output(1, "", "")));
    let failing: Arc<dyn CommandRunner> = failing;
    let backend = OfficialBackend::new(platform_with_runner(
        &dir,
        failing,
        Arc::new(FakeServiceManager::new()),
    ));
    assert_eq!(
        backend.disconnect().unwrap_err().message(),
        "disconnect failed"
    );

    let timeout = FakeRunner::new(|spec| {
        Err(CommandError::Timeout {
            program: spec.program.clone(),
            timeout: spec.timeout,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let timeout: Arc<dyn CommandRunner> = timeout;
    let backend = OfficialBackend::new(platform_with_runner(
        &dir,
        timeout,
        Arc::new(FakeServiceManager::new()),
    ));
    assert_eq!(
        backend.disconnect().unwrap_err().message(),
        "globalprotect disconnect timed out after 60s"
    );
}

#[test]
fn disconnect_detached_spawns_globalprotect_in_background() {
    let dir = TempDir::new("official-disconnect-detached");
    let gp_path = write_fake_executable(dir.path(), "globalprotect");
    let runner = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let commands: Arc<dyn CommandRunner> = runner.clone();
    let platform = platform_with_runner(&dir, commands, Arc::new(FakeServiceManager::new()));
    let backend = OfficialBackend::new(platform);

    backend.disconnect_detached().expect("detached disconnect");

    let calls = runner.detached_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, gp_path);
    assert_eq!(args_of(&calls[0]), vec!["disconnect"]);
    assert_eq!(calls[0].env.get(OsStr::new("LC_ALL")), Some(&"C".into()));
    assert!(runner.calls().is_empty());
}
