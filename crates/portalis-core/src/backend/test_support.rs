use crate::platform::linux::test_support::{fake_output, FakeRunner};
use crate::platform::linux::tools::LinuxToolLocator;
use crate::platform::{
    CommandOutput, CommandRunner, EnvSnapshot, LinuxProcessControl, NetworkProbe, Platform,
    PlatformPaths, PrivilegeBroker, ProcessControl, ProcessInspector, ServiceManager, ToolLocator,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod privilege;
mod process;
mod service;

pub(crate) use privilege::{FakePrivilegeBroker, PrivilegeCall};
pub(crate) use process::{fake_process, FakeNetworkProbe, FakeProcessInspector};
pub(crate) use service::{FakeServiceManager, ServiceCall};

pub fn locator_for(dir: &Path) -> LinuxToolLocator {
    LinuxToolLocator::new(EnvSnapshot::new(), vec![dir.to_path_buf()])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
}

#[allow(
    clippy::too_many_arguments,
    reason = "one argument per injectable adapter"
)]
pub fn platform_with(
    env: EnvSnapshot,
    tools: Arc<dyn ToolLocator>,
    commands: Arc<dyn CommandRunner>,
    processes: Arc<dyn ProcessInspector>,
    network: Arc<dyn NetworkProbe>,
    privileges: Arc<dyn PrivilegeBroker>,
    services: Arc<dyn ServiceManager>,
) -> Arc<Platform> {
    let paths = PlatformPaths::new(env.clone());
    let process_control: Arc<dyn ProcessControl> = Arc::new(LinuxProcessControl::new());
    Arc::new(Platform::from_parts(
        env,
        tools,
        commands,
        processes,
        process_control,
        network,
        privileges,
        services,
        paths,
    ))
}

pub fn unused_runner() -> Arc<FakeRunner> {
    FakeRunner::new(|_| {
        Err(crate::platform::CommandError::Spawn {
            program: PathBuf::from("unused"),
            raw_os_error: None,
            detail: "unused".to_string(),
        })
    })
}

pub fn ok_output() -> CommandOutput {
    fake_output(0, "", "")
}
