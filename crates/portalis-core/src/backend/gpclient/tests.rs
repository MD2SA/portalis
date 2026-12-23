use super::*;
use crate::backend::test_support::{
    fake_process, locator_for, ok_output, platform_with, unused_runner, FakeNetworkProbe,
    FakePrivilegeBroker, FakeProcessInspector, FakeServiceManager, PrivilegeCall,
};
use crate::backend::AUTH_CANCELLED;
use crate::connection::managed_std_child;
use crate::helper::{decode_hex, ConnectRequest, HELPER_PATH, MAX_PAYLOAD_BYTES};
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::{
    CommandError, CommandOutput, CommandRunner, EnvSnapshot, LinuxCommandRunner, NetworkError,
    NetworkProbe, Platform, PrivilegeBroker, PrivilegeError, PrivilegeKind, ProcessError,
    ProcessInspector, ProcessState, StdioConfig, SudoPrivilegeBroker,
};
use std::net::Ipv4Addr;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;

fn target(host: &str, mode: ConnectMode, client_os: ClientOs) -> ConnectTarget {
    ConnectTarget {
        mode,
        host: host.to_string(),
        username: String::new(),
        client_os,
        options: Default::default(),
    }
}

fn no_privileges() -> Arc<dyn PrivilegeBroker> {
    Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None))
}

fn snapshot_platform(
    dir: &TempDir,
    processes: Arc<dyn ProcessInspector>,
    network: Arc<dyn NetworkProbe>,
    env: EnvSnapshot,
) -> Arc<Platform> {
    let commands: Arc<dyn CommandRunner> = unused_runner();
    platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        processes,
        network,
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    )
}

fn verified_inspector(pid: u32, start_ticks: u64, argv: &[&str]) -> FakeProcessInspector {
    FakeProcessInspector::new(1000).with_process(
        fake_process(pid, "gpclient", 1000, ProcessState::Sleeping, argv),
        start_ticks,
    )
}

fn lock_file(dir: &TempDir, name: &str, pid: u32) -> PathBuf {
    dir.write_file(name, format!("{pid}:1234\n").as_bytes(), 0o600)
}

fn start_fixture(dir: &TempDir, env: EnvSnapshot, sudo_body: &str) -> (GpclientBackend, PathBuf) {
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let sudo_path = dir.write_script("sudo", sudo_body);
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges: Arc<dyn PrivilegeBroker> =
        Arc::new(SudoPrivilegeBroker::new(commands.clone(), sudo_path));
    let env = env.with("PORTALIS_PRIVILEGE", "sudo");
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    (GpclientBackend::new(platform), gpclient_path)
}

fn disconnect_platform(
    dir: &TempDir,
    processes: FakeProcessInspector,
    privileges: Arc<FakePrivilegeBroker>,
) -> (Arc<Platform>, PathBuf) {
    let gpclient = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    (platform, gpclient)
}

fn sudo_fake_with_run(result: Result<CommandOutput, PrivilegeError>) -> Arc<FakePrivilegeBroker> {
    Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(result),
    )
}

fn helper_fixture(dir: &TempDir, pkexec_body: &str) -> (GpclientBackend, PathBuf) {
    let pkexec = dir.write_script("pkexec", pkexec_body);
    let env = EnvSnapshot::new()
        .with("XDG_CACHE_HOME", dir.join("cache"))
        .with("PORTALIS_PRIVILEGE", "helper");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend =
        GpclientBackend::new(platform).with_helper_path(PathBuf::from("/fake/portalis-helper"));
    (backend, pkexec)
}

mod arguments;
mod auth;
mod helper;
mod logs;
mod operations;
mod snapshot;
