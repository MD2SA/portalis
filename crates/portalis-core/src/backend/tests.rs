use super::*;
use crate::backend::test_support::{
    locator_for, platform_with, FakeNetworkProbe, FakePrivilegeBroker, FakeProcessInspector,
    FakeServiceManager,
};
use crate::config::{ClientOs, ConnectMode};
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::{
    CommandRunner, EnvSnapshot, LinuxCommandRunner, PrivilegeKind, SpawnSpec, SpawnStdio,
};

fn backend_platform(dir: &TempDir, runner: Arc<dyn CommandRunner>) -> Arc<Platform> {
    platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        runner,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None)),
        Arc::new(FakeServiceManager::new()),
    )
}

#[test]
fn detect_backend_prefers_official_then_gpclient() {
    let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));

    let both = TempDir::new("backend-detect-both");
    write_fake_executable(both.path(), "globalprotect");
    write_fake_executable(both.path(), "gpclient");
    write_fake_executable(both.path(), "gpauth");
    let platform = backend_platform(&both, runner.clone());
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Auto),
        Backend::Official
    );
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Official),
        Backend::Official
    );
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Gpclient),
        Backend::Gpclient
    );

    let gp_only = TempDir::new("backend-detect-gpclient");
    write_fake_executable(gp_only.path(), "gpclient");
    write_fake_executable(gp_only.path(), "gpauth");
    let platform = backend_platform(&gp_only, runner.clone());
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Auto),
        Backend::Gpclient
    );
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Official),
        Backend::None
    );

    let official_only = TempDir::new("backend-detect-official");
    write_fake_executable(official_only.path(), "globalprotect");
    let platform = backend_platform(&official_only, runner.clone());
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Gpclient),
        Backend::None
    );

    let missing_auth = TempDir::new("backend-detect-no-gpauth");
    write_fake_executable(missing_auth.path(), "gpclient");
    let platform = backend_platform(&missing_auth, runner);
    assert_eq!(
        detect_backend_with(&platform, BackendPreference::Gpclient),
        Backend::None
    );
}

#[test]
fn catalog_snapshots_selected_backend_or_reports_not_installed() {
    let empty = TempDir::new("backend-catalog-empty");
    let runner: Arc<dyn CommandRunner> = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let catalog = BackendCatalog::new(backend_platform(&empty, runner.clone()));
    assert_eq!(catalog.detect(BackendPreference::Auto), Backend::None);
    let snapshot = catalog.snapshot(BackendPreference::Auto);
    assert_eq!(snapshot.backend, Backend::None);
    assert!(!snapshot.installed);
    assert_eq!(snapshot.status, "Not installed");
    assert!(snapshot.error.as_ref().is_some_and(|error| error
        .technical_text()
        .contains("no usable backend for 'auto'")));
    assert_eq!(
        snapshot.error.as_ref().map(|error| error.kind),
        Some(crate::failure::FailureKind::NoBackend)
    );

    let dir = TempDir::new("backend-catalog-official");
    write_fake_executable(dir.path(), "globalprotect");
    let runner = FakeRunner::new(|spec| {
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["show", "--status"] => Ok(fake_output(0, "GlobalProtect status: Connected", "")),
            ["show", "--details"] => Ok(fake_output(0, "", "")),
            _ => Ok(fake_output(1, "", "")),
        }
    });
    let command_runner: Arc<dyn CommandRunner> = runner.clone();
    let catalog = BackendCatalog::new(backend_platform(&dir, command_runner));
    assert_eq!(catalog.detect(BackendPreference::Auto), Backend::Official);
    let snapshot = catalog.snapshot(BackendPreference::Auto);
    assert_eq!(snapshot.backend, Backend::Official);
    assert!(snapshot.installed);
    assert_eq!(snapshot.status, "Connected");
    assert!(runner.calls().len() >= 2);
    assert_eq!(catalog.official().kind(), Backend::Official);
    assert_eq!(catalog.gpclient().kind(), Backend::Gpclient);
    assert!(catalog.platform().tools.is_available(ToolId::Globalprotect));
}

fn spawn_script(script: &str) -> Box<dyn ManagedChild> {
    let runner = LinuxCommandRunner::new();
    runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args(["-c", script])
                .stdout(SpawnStdio::Piped)
                .stderr(SpawnStdio::Piped),
        )
        .expect("spawn shell")
}

fn gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn controlled_child_cancels_reaps_and_does_not_join_pipe_holders() {
    let control = Arc::new(AuthControl::new());
    let child = spawn_script("(sleep 5) & exec sleep 30");
    let pid = child.pid();
    assert!(!control.register_child(pid));
    let canceller = {
        let control = Arc::clone(&control);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            control.cancel();
        })
    };
    let started = Instant::now();
    let result = run_controlled_child(child, &control, Duration::from_secs(30));
    canceller.join().expect("cancel thread");
    control.complete();
    assert!(matches!(result, Err(ControlledError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(gone(pid));
    assert_eq!(control.pid(), 0);
}

#[test]
fn controlled_child_deadline_reaps_child() {
    let control = Arc::new(AuthControl::new());
    let child = spawn_script("exec sleep 30");
    let pid = child.pid();
    assert!(!control.register_child(pid));
    let result = run_controlled_child(child, &control, Duration::from_millis(100));
    control.complete();
    assert!(matches!(result, Err(ControlledError::TimedOut)));
    assert!(gone(pid));
    assert_eq!(control.pid(), 0);
}

#[test]
fn controlled_child_successful_exit_ignores_cancel_and_pipe_holders() {
    let control = Arc::new(AuthControl::new());
    let child = spawn_script("(sleep 5) & exit 0");
    let pid = child.pid();
    assert!(!control.register_child(pid));
    thread::sleep(Duration::from_millis(100));
    control.cancel();
    let started = Instant::now();
    let result = run_controlled_child(child, &control, Duration::from_secs(30));
    control.complete();
    assert!(result.is_ok());
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(gone(pid));
}

#[test]
fn controlled_child_joins_readers_on_normal_exit() {
    let control = Arc::new(AuthControl::new());
    let child = spawn_script("printf out; printf err >&2");
    assert!(!control.register_child(child.pid()));
    let output =
        run_controlled_child(child, &control, Duration::from_secs(5)).expect("normal exit");
    control.complete();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr, b"err");
}

#[test]
fn controlled_child_returns_captured_output_when_a_descendant_holds_pipes() {
    let control = Arc::new(AuthControl::new());
    let child = spawn_script("printf cookie; sleep 5 &");
    assert!(!control.register_child(child.pid()));
    let started = Instant::now();
    let output =
        run_controlled_child(child, &control, Duration::from_secs(30)).expect("normal exit");
    control.complete();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"cookie");
    assert!(output.stderr.is_empty());
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn parse_status_maps_disconnecting_and_not_connected() {
    let disconnecting = parse_status("GlobalProtect status: Disconnecting");
    assert_eq!(disconnecting, "Unknown");
    assert_eq!(
        crate::vpn_state::VpnState::from_snapshot(&disconnecting),
        crate::vpn_state::VpnState::Unknown
    );
    assert_eq!(
        parse_status("GlobalProtect status: Not connected"),
        "Disconnected"
    );
    assert_eq!(
        parse_status("GlobalProtect status: Disconnected"),
        "Disconnected"
    );
    assert_eq!(parse_status("GlobalProtect status: Connected"), "Connected");
    assert_eq!(
        parse_status("GlobalProtect status: Connecting"),
        "Connecting"
    );
}

#[test]
fn auth_result_debug_redacts_cookie() {
    let result = AuthResult {
        cookie: "super-secret".to_string(),
        logs: vec!["log".to_string()],
        sudo_ready: true,
    };
    let debug = format!("{result:?}");
    assert!(debug.contains("cookie: \"<redacted>\""), "{debug}");
    assert!(!debug.contains("super-secret"), "{debug}");
    assert!(debug.contains("log"), "{debug}");
    assert!(debug.contains("sudo_ready: true"), "{debug}");
}

#[test]
fn backend_error_display_and_cancelled_constant() {
    assert_eq!(BackendError::Cancelled.to_string(), AUTH_CANCELLED);
    assert_eq!(
        BackendError::credentials_required("sudo: a password is required").message(),
        "sudo: a password is required"
    );
    let target = ConnectTarget {
        mode: ConnectMode::Portal,
        host: "vpn.example.com".to_string(),
        username: String::new(),
        client_os: ClientOs::Linux,
        options: Default::default(),
    };
    assert!(gpclient::gpclient_connect_args(&target).contains(&"connect".to_string()));
}

#[test]
fn backend_errors_map_to_typed_failures_and_keep_raw_details() {
    use crate::failure::FailureKind;

    let timeout =
        BackendError::timeout("globalprotect show --status timed out after 10s").failure();
    assert_eq!(timeout.kind, FailureKind::ClientNotResponding);
    assert_eq!(
        timeout.summary,
        "The VPN client is not responding. Try again or restart the computer."
    );
    assert_eq!(
        timeout.detail.as_deref(),
        Some("globalprotect show --status timed out after 10s")
    );

    let sign_in_timeout = BackendError::sign_in_timed_out("gpauth timed out after 300s").failure();
    assert_eq!(sign_in_timeout.kind, FailureKind::SignInTimedOut);
    assert_eq!(
        sign_in_timeout.detail.as_deref(),
        Some("gpauth timed out after 300s")
    );

    let missing = BackendError::no_backend("failed to run gpclient: not found").failure();
    assert_eq!(missing.kind, FailureKind::NoBackend);
    assert_eq!(
        missing.detail.as_deref(),
        Some("failed to run gpclient: not found")
    );

    let raw = BackendError::failed("Could not resolve host: vpn.example.com").failure();
    assert_eq!(raw.kind, FailureKind::ServerUnavailable);
    assert_eq!(
        raw.detail.as_deref(),
        Some("Could not resolve host: vpn.example.com")
    );

    let unknown = BackendError::failed("unexpected CLI output").failure();
    assert_eq!(unknown.kind, FailureKind::Unknown);
    assert_eq!(unknown.summary, "Could not connect to the VPN.");
    assert_eq!(unknown.detail.as_deref(), Some("unexpected CLI output"));
}

#[test]
fn tool_resolution_only_reports_missing_backend_when_the_tool_is_missing() {
    use crate::failure::FailureKind;
    use crate::platform::{Unavailable, UnavailableReason};

    let missing = tool_unavailable_error(
        "gpclient",
        Unavailable::new(
            ToolId::Gpclient,
            UnavailableReason::NotFound {
                searched: Vec::new(),
            },
        ),
    );
    assert!(matches!(missing, BackendError::Unavailable { .. }));
    assert_eq!(missing.failure().kind, FailureKind::NoBackend);
    assert_eq!(
        missing.failure().detail.as_deref(),
        Some("failed to run gpclient: gpclient not found in any directory")
    );

    let denied = tool_unavailable_error(
        "gpclient",
        Unavailable::new(
            ToolId::Gpclient,
            UnavailableReason::PermissionDenied {
                path: std::path::PathBuf::from("/usr/bin/gpclient"),
                detail: "denied".to_string(),
            },
        ),
    );
    assert!(matches!(denied, BackendError::Unavailable { .. }));
    assert_eq!(denied.failure().kind, FailureKind::Unknown);
    assert!(denied.message().contains("permission denied"));

    let not_executable = tool_unavailable_error(
        "gpclient",
        Unavailable::new(
            ToolId::Gpclient,
            UnavailableReason::NotExecutable {
                path: std::path::PathBuf::from("/usr/bin/gpclient"),
                detail: "not executable".to_string(),
            },
        ),
    );
    assert!(!matches!(
        not_executable.failure().kind,
        FailureKind::NoBackend
    ));
}
