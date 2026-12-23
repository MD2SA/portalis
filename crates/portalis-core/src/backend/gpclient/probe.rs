use super::*;

const GATEWAY_LOG_LINES: usize = 400;

impl GpclientBackend {
    pub fn snapshot(&self) -> Snapshot {
        let running = self.gpclient_running();
        let ip = self.tun_ip();

        let (status, error, ip) = match (&running, &ip) {
            (RunningProbe::Running(_), IpProbe::Found(address)) => {
                (gpclient_status(true, true), None, Some(address.clone()))
            }
            (RunningProbe::Running(_), IpProbe::Absent) => {
                (gpclient_status(true, false), None, None)
            }
            (RunningProbe::Running(_), IpProbe::Unknown(message)) => {
                ("Unknown", Some(message.clone()), None)
            }
            (RunningProbe::NotRunning, _) => {
                // A tun* address alone proves nothing; another VPN client may own it.
                ("Disconnected", None, None)
            }
            (RunningProbe::Unknown(message), _) => ("Unknown", Some(message.clone()), None),
        };
        let tunnel_process = match &running {
            RunningProbe::Running(identity) => Some(*identity),
            _ => None,
        };

        // Only read our gateway log while a verified gpclient process owns it.
        let gateway_log = match &running {
            RunningProbe::Running(_) => self
                .gpclient_log_tail(GATEWAY_LOG_LINES)
                .map(|lines| parse_gateway_log(&lines.join("\n")))
                .unwrap_or_default(),
            _ => GatewayLog::default(),
        };

        Snapshot {
            backend: Backend::Gpclient,
            installed: true,
            status: status.to_string(),
            details: crate::backend::Details {
                ip: ip.unwrap_or_default(),
                protocol: "SSL".to_string(),
                gateway: gateway_log
                    .current
                    .as_ref()
                    .map(KnownGateway::label)
                    .unwrap_or_default(),
                gateways: gateway_log.gateways,
                ..crate::backend::Details::default()
            },
            gpa_active: false,
            error: error.map(Failure::unknown),
            tunnel_process,
        }
    }

    fn gpclient_running(&self) -> RunningProbe {
        self.gpclient_running_for(&self.lock_candidates())
    }

    pub(super) fn gpclient_running_for(&self, candidates: &[PathBuf]) -> RunningProbe {
        let mut inspect_error: Option<String> = None;
        for path in candidates {
            match fs::read_to_string(path) {
                Ok(text) => {
                    if let Some(pid) = lock_pid(&text) {
                        match self.inspect_process(pid) {
                            ProcessProbe::Gpclient(identity) => {
                                return RunningProbe::Running(identity)
                            }
                            ProcessProbe::NotGpclient | ProcessProbe::Missing => {}
                            ProcessProbe::Unknown(error) => {
                                inspect_error = Some(error);
                            }
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    // Unreadable lock (for example root-only 0600): fall back to process inspection.
                }
            }
        }

        match self.scan_gpclient_processes() {
            RunningProbe::Running(identity) => RunningProbe::Running(identity),
            RunningProbe::NotRunning => match inspect_error {
                Some(error) => RunningProbe::Unknown(error),
                None => RunningProbe::NotRunning,
            },
            RunningProbe::Unknown(error) => RunningProbe::Unknown(error),
        }
    }

    fn scan_gpclient_processes(&self) -> RunningProbe {
        let processes = match self.platform.processes.list_named("gpclient") {
            Ok(processes) => processes,
            Err(error) => {
                return RunningProbe::Unknown(format!("process inspection failed: {error}"));
            }
        };
        let mut probe_error = None;
        for info in processes {
            match self.verify_process_info(info) {
                ProcessProbe::Gpclient(identity) => {
                    return RunningProbe::Running(identity);
                }
                ProcessProbe::NotGpclient | ProcessProbe::Missing => {}
                ProcessProbe::Unknown(error) => probe_error = Some(error),
            }
        }
        match probe_error {
            Some(error) => RunningProbe::Unknown(error),
            None => RunningProbe::NotRunning,
        }
    }

    pub(super) fn inspect_process(&self, pid: u32) -> ProcessProbe {
        match self.platform.processes.inspect(pid) {
            Ok(info) => self.verify_process_info(info),
            Err(ProcessError::NotFound { .. }) => ProcessProbe::Missing,
            Err(ProcessError::PermissionDenied { path, detail, .. }) => ProcessProbe::Unknown(
                format!("reading {}: permission denied: {detail}", path.display()),
            ),
            Err(ProcessError::Io { path, detail, .. }) => {
                ProcessProbe::Unknown(format!("reading {}: {detail}", path.display()))
            }
            Err(ProcessError::Unsupported { detail }) => {
                ProcessProbe::Unknown(format!("process inspection unavailable: {detail}"))
            }
        }
    }

    fn verify_process_info(&self, info: ProcessInfo) -> ProcessProbe {
        if info.name != "gpclient" {
            return ProcessProbe::NotGpclient;
        }
        let self_uid = Some(self.platform.processes.current_uid());
        if !process_uid_allowed(info.uid, self_uid) {
            return ProcessProbe::NotGpclient;
        }
        if !info.state.is_alive() {
            return ProcessProbe::Missing;
        }
        let mut cmdline = Vec::new();
        for arg in &info.argv {
            cmdline.extend_from_slice(arg.as_bytes());
            cmdline.push(0);
        }
        if info.argv.is_empty() || !is_gpclient_tunnel_cmdline(&cmdline) {
            return ProcessProbe::NotGpclient;
        }
        let identity = match self.platform.processes.start_ticks(info.pid) {
            Ok(Some(start_ticks)) => ProcessIdentity {
                pid: info.pid,
                start_ticks,
            },
            Ok(None) => match process_identity(&*self.platform.processes, info.pid) {
                Some(identity) => identity,
                // Custom inspectors may not expose procfs start ticks.
                None => ProcessIdentity {
                    pid: info.pid,
                    start_ticks: 0,
                },
            },
            Err(ProcessError::NotFound { .. }) => return ProcessProbe::Missing,
            Err(error) => {
                return ProcessProbe::Unknown(format!("reading process identity: {error}"));
            }
        };
        ProcessProbe::Gpclient(identity)
    }

    fn tun_ip(&self) -> IpProbe {
        match self.platform.network.tunnel_ipv4() {
            Ok(Some(address)) => IpProbe::Found(address.to_string()),
            Ok(None) => IpProbe::Absent,
            Err(error) => IpProbe::Unknown(format!("tunnel address probe failed: {error}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RunningProbe {
    Running(ProcessIdentity),
    NotRunning,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IpProbe {
    Found(String),
    Absent,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ProcessProbe {
    Gpclient(ProcessIdentity),
    NotGpclient,
    Missing,
    Unknown(String),
}

pub(super) fn gpclient_status(running: bool, has_ip: bool) -> &'static str {
    if running {
        if has_ip {
            "Connected"
        } else {
            "Connecting"
        }
    } else {
        "Disconnected"
    }
}

// gpclient allows global flags before the `connect` subcommand.
pub(crate) fn is_gpclient_tunnel_cmdline(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let mut args = bytes.strip_suffix(&[0]).unwrap_or(bytes).split(|&b| b == 0);
    if args.next().is_none() {
        return false;
    }
    while let Some(arg) = args.next() {
        if arg == b"--fix-openssl"
            || arg == b"--ignore-tls-errors"
            || arg.starts_with(b"--lock-file=")
            || arg.starts_with(b"--log-format=")
            || arg.starts_with(b"--background-worker-fd=")
            || is_repeated_short_flag(arg, b'v')
            || is_repeated_short_flag(arg, b'q')
        {
            continue;
        }
        if arg == b"--lock-file" || arg == b"--log-format" || arg == b"--background-worker-fd" {
            if args.next().is_none() {
                return false;
            }
            continue;
        }
        return arg == b"connect";
    }
    false
}

fn is_repeated_short_flag(arg: &[u8], flag: u8) -> bool {
    arg.len() >= 2 && arg[0] == b'-' && arg[1..].iter().all(|&byte| byte == flag)
}

pub(super) fn process_uid_allowed(uid: u32, self_uid: Option<u32>) -> bool {
    uid == 0 || self_uid == Some(uid)
}

pub(super) fn lock_pid(text: &str) -> Option<u32> {
    text.trim().split(':').next()?.trim().parse().ok()
}

#[cfg(test)]
pub fn parse_tun_ip(text: &str) -> Option<String> {
    crate::platform::parse_tun_ip(text)
}
