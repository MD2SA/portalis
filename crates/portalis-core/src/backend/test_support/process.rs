use crate::platform::{
    NetworkError, NetworkProbe, ProcessError, ProcessInfo, ProcessInspector, ProcessLineage,
    ProcessState, TunnelAddress,
};
use std::collections::HashMap;
use std::net::Ipv4Addr;

pub(crate) struct FakeProcess {
    pub info: ProcessInfo,
    pub start_ticks: u64,
    pub ppid: u32,
    pub pgrp: u32,
    pub session: u32,
}

pub(crate) struct FakeProcessInspector {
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

pub(crate) fn fake_process(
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

pub(crate) struct FakeNetworkProbe {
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
