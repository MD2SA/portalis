//! Test doubles for backend adapter tests.

use crate::platform::linux::test_support::{fake_output, FakeRunner};
use crate::platform::linux::tools::LinuxToolLocator;
use crate::platform::{
    CommandOutput, CommandRunner, CommandSpec, EnvSnapshot, LinuxProcessControl, ManagedChild,
    NetworkError, NetworkProbe, Platform, PlatformPaths, PrivilegeBroker, PrivilegeError,
    PrivilegeKind, ProcessControl, ProcessError, ProcessInfo, ProcessInspector, ProcessLineage,
    ProcessState, Service, ServiceBackendKind, ServiceError, ServiceManager, ServiceState,
    SpawnOptions, SpawnStdio, ToolLocator, TunnelAddress,
};
use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct FakeProcess {
    pub info: ProcessInfo,
    pub start_ticks: u64,
    pub ppid: u32,
    pub pgrp: u32,
    pub session: u32,
}

pub struct FakeProcessInspector {
    uid: u32,
    processes: Vec<FakeProcess>,
    scan_error: Option<ProcessError>,
    inspect_errors: HashMap<u32, ProcessError>,
    expose_start_ticks: bool,
}

impl FakeProcessInspector {
    pub fn new(uid: u32) -> Self {
        Self {
            uid,
            processes: Vec::new(),
            scan_error: None,
            inspect_errors: HashMap::new(),
            expose_start_ticks: true,
        }
    }

    pub fn with_process(mut self, info: ProcessInfo, start_ticks: u64) -> Self {
        self.processes.push(FakeProcess {
            info,
            start_ticks,
            ppid: 0,
            pgrp: 0,
            session: 0,
        });
        self
    }

    /// Set parent/group/session ids of an already-added process.
    pub fn with_lineage(mut self, pid: u32, ppid: u32, pgrp: u32, session: u32) -> Self {
        let process = self
            .processes
            .iter_mut()
            .find(|process| process.info.pid == pid)
            .expect("with_lineage requires an existing fake process");
        process.ppid = ppid;
        process.pgrp = pgrp;
        process.session = session;
        self
    }

    pub fn with_scan_error(mut self, error: ProcessError) -> Self {
        self.scan_error = Some(error);
        self
    }

    pub fn with_inspect_error(mut self, pid: u32, error: ProcessError) -> Self {
        self.inspect_errors.insert(pid, error);
        self
    }

    pub fn without_start_ticks(mut self) -> Self {
        self.expose_start_ticks = false;
        self
    }
}

impl ProcessInspector for FakeProcessInspector {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        if let Some(error) = self.inspect_errors.get(&pid) {
            return Err(error.clone());
        }
        self.processes
            .iter()
            .find(|process| process.info.pid == pid)
            .map(|process| process.info.clone())
            .ok_or(ProcessError::NotFound { pid })
    }

    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
        if let Some(error) = &self.scan_error {
            return Err(error.clone());
        }
        let mut matches: Vec<ProcessInfo> = self
            .processes
            .iter()
            .filter(|process| process.info.name == name)
            .map(|process| process.info.clone())
            .collect();
        matches.sort_by_key(|info| info.pid);
        Ok(matches)
    }

    fn current_uid(&self) -> u32 {
        self.uid
    }

    fn start_ticks(&self, pid: u32) -> Result<Option<u64>, ProcessError> {
        let process = self
            .processes
            .iter()
            .find(|process| process.info.pid == pid)
            .ok_or(ProcessError::NotFound { pid })?;
        Ok(self.expose_start_ticks.then_some(process.start_ticks))
    }

    fn lineage(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        let process = self
            .processes
            .iter()
            .find(|process| process.info.pid == pid)
            .ok_or(ProcessError::NotFound { pid })?;
        self.lineage_of(process)
    }

    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        if let Some(error) = &self.scan_error {
            return Err(error.clone());
        }
        let mut lineages = self
            .processes
            .iter()
            .map(|process| self.lineage_of(process))
            .collect::<Result<Vec<_>, _>>()?;
        lineages.sort_by_key(|lineage| lineage.pid);
        Ok(lineages)
    }
}

impl FakeProcessInspector {
    fn lineage_of(&self, process: &FakeProcess) -> Result<ProcessLineage, ProcessError> {
        if !self.expose_start_ticks {
            return Err(ProcessError::Unsupported {
                detail: "fake inspector does not expose lineage".to_string(),
            });
        }
        Ok(ProcessLineage {
            pid: process.info.pid,
            ppid: process.ppid,
            pgrp: process.pgrp,
            session: process.session,
            start_ticks: process.start_ticks,
        })
    }
}

pub fn fake_process(
    pid: u32,
    name: &str,
    uid: u32,
    state: ProcessState,
    argv: &[&str],
) -> ProcessInfo {
    ProcessInfo {
        pid,
        name: name.to_string(),
        uid,
        state,
        argv: argv.iter().map(|arg| arg.to_string()).collect(),
    }
}

pub struct FakeNetworkProbe {
    result: Result<Vec<TunnelAddress>, NetworkError>,
}

impl FakeNetworkProbe {
    pub fn none() -> Self {
        Self {
            result: Ok(Vec::new()),
        }
    }

    pub fn with_ipv4(address: Ipv4Addr) -> Self {
        Self {
            result: Ok(vec![TunnelAddress {
                interface: "tun0".to_string(),
                address,
            }]),
        }
    }

    pub fn from_result(result: Result<Vec<TunnelAddress>, NetworkError>) -> Self {
        Self { result }
    }
}

impl NetworkProbe for FakeNetworkProbe {
    fn list_tunnel_addresses(&self) -> Result<Vec<TunnelAddress>, NetworkError> {
        self.result.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceCall {
    Status(Service),
    Start(Service),
    Stop(Service),
}

pub struct FakeServiceManager {
    states: Mutex<HashMap<Service, ServiceState>>,
    start_results: Mutex<VecDeque<Result<(), ServiceError>>>,
    stop_results: Mutex<VecDeque<Result<(), ServiceError>>>,
    calls: Mutex<Vec<ServiceCall>>,
    usable: bool,
    supports_user: bool,
}

impl FakeServiceManager {
    pub fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
            start_results: Mutex::new(VecDeque::new()),
            stop_results: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
            usable: true,
            supports_user: true,
        }
    }

    pub fn with_state(self, service: Service, state: ServiceState) -> Self {
        self.set_state(service, state);
        self
    }

    pub fn with_start_result(self, result: Result<(), ServiceError>) -> Self {
        self.start_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn set_state(&self, service: Service, state: ServiceState) {
        self.states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(service, state);
    }

    pub fn calls(&self) -> Vec<ServiceCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Default for FakeServiceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceManager for FakeServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::Systemd
    }

    fn supports(&self, service: Service) -> bool {
        !service.is_user() || self.supports_user
    }

    fn is_usable(&self) -> bool {
        self.usable
    }

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Status(service));
        Ok(self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&service)
            .copied()
            .unwrap_or(ServiceState::Inactive))
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Start(service));
        if let Some(result) = self
            .start_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
        {
            return result;
        }
        Ok(())
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Stop(service));
        if let Some(result) = self
            .stop_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
        {
            return result;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdioKind {
    Null,
    Piped,
    Inherit,
    File,
}

pub fn stdio_kind(stdio: &SpawnStdio) -> StdioKind {
    match stdio {
        SpawnStdio::Null => StdioKind::Null,
        SpawnStdio::Piped => StdioKind::Piped,
        SpawnStdio::Inherit => StdioKind::Inherit,
        SpawnStdio::File(_) => StdioKind::File,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivilegeCall {
    Authenticate {
        password_len: usize,
    },
    RunPrivileged {
        timeout: Duration,
        program: PathBuf,
        args: Vec<String>,
    },
    SpawnPrivileged {
        program: PathBuf,
        args: Vec<String>,
        process_group: bool,
        stdin: StdioKind,
        stdout: StdioKind,
        stderr: StdioKind,
    },
    ProbeReady {
        program: PathBuf,
        args: Vec<String>,
    },
    Describe {
        program: PathBuf,
        args: Vec<String>,
    },
}

pub struct FakePrivilegeBroker {
    kind: PrivilegeKind,
    executable: Option<PathBuf>,
    supports_password_auth: bool,
    calls: Mutex<Vec<PrivilegeCall>>,
    authenticate_results: Mutex<VecDeque<Result<(), PrivilegeError>>>,
    run_results: Mutex<VecDeque<Result<CommandOutput, PrivilegeError>>>,
    spawn_error: Mutex<Option<PrivilegeError>>,
    probe_ready_result: Mutex<bool>,
}

impl FakePrivilegeBroker {
    pub fn new(kind: PrivilegeKind, executable: Option<PathBuf>) -> Self {
        Self {
            kind,
            executable,
            supports_password_auth: kind == PrivilegeKind::Sudo,
            calls: Mutex::new(Vec::new()),
            authenticate_results: Mutex::new(VecDeque::new()),
            run_results: Mutex::new(VecDeque::new()),
            spawn_error: Mutex::new(None),
            probe_ready_result: Mutex::new(false),
        }
    }

    pub fn with_authenticate_result(self, result: Result<(), PrivilegeError>) -> Self {
        self.authenticate_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn with_run_result(self, result: Result<CommandOutput, PrivilegeError>) -> Self {
        self.run_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn with_probe_ready(self, ready: bool) -> Self {
        *self
            .probe_ready_result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = ready;
        self
    }

    pub fn calls(&self) -> Vec<PrivilegeCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl PrivilegeBroker for FakePrivilegeBroker {
    fn kind(&self) -> PrivilegeKind {
        self.kind
    }

    fn executable(&self) -> Option<&Path> {
        self.executable.as_deref()
    }

    fn supports_password_auth(&self) -> bool {
        self.supports_password_auth
    }

    fn authenticate(&self, password: &[u8]) -> Result<(), PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::Authenticate {
                password_len: password.len(),
            });
        self.authenticate_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn run_privileged(
        &self,
        timeout: Duration,
        program: &Path,
        args: &[String],
    ) -> Result<CommandOutput, PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::RunPrivileged {
                timeout,
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        self.run_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
            .unwrap_or_else(|| Ok(fake_output(0, "", "")))
    }

    fn spawn_privileged(
        &self,
        program: &Path,
        args: &[String],
        options: SpawnOptions,
    ) -> Result<Box<dyn ManagedChild>, PrivilegeError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::SpawnPrivileged {
                program: program.to_path_buf(),
                args: args.to_vec(),
                process_group: options.process_group,
                stdin: stdio_kind(&options.stdin),
                stdout: stdio_kind(&options.stdout),
                stderr: stdio_kind(&options.stderr),
            });
        match self
            .spawn_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            Some(error) => Err(error),
            None => Err(PrivilegeError::Unsupported {
                message: "fake privilege broker does not spawn children".to_string(),
            }),
        }
    }

    fn prepare_command(
        &self,
        _program: &Path,
        _args: &[String],
    ) -> Result<CommandSpec, PrivilegeError> {
        Err(PrivilegeError::Unsupported {
            message: "fake privilege broker does not prepare commands".to_string(),
        })
    }

    fn classify_failure(&self, output: &CommandOutput) -> PrivilegeError {
        PrivilegeError::Failed {
            message: output.stderr_lossy().trim().to_string(),
            exit_code: output.status.code(),
        }
    }

    fn describe(&self, program: &Path, args: &[String]) -> String {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::Describe {
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        let mut text = format!("{} -n {}", self.kind, program.display());
        for arg in args {
            text.push(' ');
            text.push_str(arg);
        }
        text
    }

    fn probe_ready(&self, program: &Path, args: &[String]) -> bool {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(PrivilegeCall::ProbeReady {
                program: program.to_path_buf(),
                args: args.to_vec(),
            });
        *self
            .probe_ready_result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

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
