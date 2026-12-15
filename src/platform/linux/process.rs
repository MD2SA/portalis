//! Linux process inspection via procfs and process signalling via `libc`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::platform::{
    ProcessControl, ProcessError, ProcessInfo, ProcessInspector, ProcessLineage, ProcessState,
    Signal, SignalError,
};

/// Procfs-backed [`ProcessInspector`].
///
/// The proc root is injectable for tests; production uses `/proc`.
#[derive(Debug, Clone)]
pub struct LinuxProcessInspector {
    proc_root: PathBuf,
}

impl LinuxProcessInspector {
    /// Create an inspector rooted at the real `/proc`.
    pub fn new() -> Self {
        Self {
            proc_root: PathBuf::from("/proc"),
        }
    }

    /// Inspect a synthetic or mounted procfs tree at `root`.
    pub fn with_proc_root(root: impl Into<PathBuf>) -> Self {
        Self {
            proc_root: root.into(),
        }
    }

    /// Configured procfs root directory.
    pub fn proc_root(&self) -> &Path {
        &self.proc_root
    }

    fn read_proc_dir(&self) -> Result<fs::ReadDir, ProcessError> {
        fs::read_dir(&self.proc_root).map_err(|error| {
            let path = self.proc_root.clone();
            match error.kind() {
                io::ErrorKind::NotFound => ProcessError::Unsupported {
                    detail: format!("procfs is not mounted at {}", path.display()),
                },
                io::ErrorKind::PermissionDenied => ProcessError::PermissionDenied {
                    pid: None,
                    path,
                    detail: error.to_string(),
                },
                _ => ProcessError::Io {
                    pid: None,
                    path,
                    detail: error.to_string(),
                },
            }
        })
    }

    fn lineage_at(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        let stat_path = self.proc_root.join(pid.to_string()).join("stat");
        let stat = read_proc_string(&stat_path, pid)?;
        parse_stat_lineage(pid, &stat).ok_or_else(|| ProcessError::Io {
            pid: Some(pid),
            path: stat_path,
            detail: "malformed process stat".to_string(),
        })
    }

    fn inspect_at(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        let base = self.proc_root.join(pid.to_string());

        let comm_path = base.join("comm");
        let comm = read_proc_string(&comm_path, pid)?;

        let status_path = base.join("status");
        let status = read_proc_string(&status_path, pid)?;
        let Some(uid) = parse_status_uid(&status) else {
            return Err(ProcessError::Io {
                pid: Some(pid),
                path: status_path,
                detail: "missing Uid field".to_string(),
            });
        };

        let stat_path = base.join("stat");
        let stat = read_proc_string(&stat_path, pid)?;
        let Some(state_char) = parse_stat_state_char(&stat) else {
            return Err(ProcessError::Io {
                pid: Some(pid),
                path: stat_path,
                detail: "missing process state".to_string(),
            });
        };

        let cmdline_path = base.join("cmdline");
        let cmdline = match fs::read(&cmdline_path) {
            Ok(bytes) => bytes,
            Err(error) => return Err(map_proc_error(pid, &cmdline_path, &error)),
        };

        Ok(ProcessInfo {
            pid,
            name: comm.trim().to_string(),
            uid,
            state: ProcessState::from_stat_char(state_char),
            argv: parse_cmdline(&cmdline),
        })
    }
}

impl Default for LinuxProcessInspector {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessInspector for LinuxProcessInspector {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        self.inspect_at(pid)
    }

    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
        let entries = self.read_proc_dir()?;

        let mut matches = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(pid) = file_name.parse::<u32>() else {
                continue;
            };
            match self.inspect_at(pid) {
                Ok(info) if info.name == name => matches.push(info),
                // Processes can exit or be hidden (hidepid) while scanning;
                // skip unreadable entries rather than failing the scan.
                Ok(_)
                | Err(ProcessError::NotFound { .. })
                | Err(ProcessError::PermissionDenied { .. })
                | Err(ProcessError::Io { .. }) => {}
                Err(ProcessError::Unsupported { .. }) => {}
            }
        }
        matches.sort_by_key(|info| info.pid);
        Ok(matches)
    }

    fn current_uid(&self) -> u32 {
        // SAFETY: geteuid takes no arguments, cannot fail, and has no side
        // effects.
        unsafe { libc::geteuid() as u32 }
    }

    fn start_ticks(&self, pid: u32) -> Result<Option<u64>, ProcessError> {
        let path = self.proc_root.join(pid.to_string()).join("stat");
        match read_proc_string(&path, pid) {
            Ok(text) => Ok(parse_stat_start_ticks(&text)),
            Err(ProcessError::NotFound { pid }) => Err(ProcessError::NotFound { pid }),
            Err(error) => Err(error),
        }
    }

    fn lineage(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        self.lineage_at(pid)
    }

    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        let entries = self.read_proc_dir()?;
        let mut lineages: Vec<ProcessLineage> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
                // Processes exit or are hidden (hidepid) while scanning; skip
                // anything unreadable rather than failing the whole scan.
                self.lineage_at(pid).ok()
            })
            .collect();
        lineages.sort_by_key(|lineage| lineage.pid);
        Ok(lineages)
    }
}

fn read_proc_string(path: &Path, pid: u32) -> Result<String, ProcessError> {
    fs::read_to_string(path).map_err(|error| map_proc_error(pid, path, &error))
}

fn map_proc_error(pid: u32, path: &Path, error: &io::Error) -> ProcessError {
    match error.kind() {
        io::ErrorKind::NotFound => ProcessError::NotFound { pid },
        io::ErrorKind::PermissionDenied => ProcessError::PermissionDenied {
            pid: Some(pid),
            path: path.to_path_buf(),
            detail: error.to_string(),
        },
        _ => ProcessError::Io {
            pid: Some(pid),
            path: path.to_path_buf(),
            detail: error.to_string(),
        },
    }
}

/// Parse the real UID (first field of the `Uid:` line) from procfs `status`.
pub fn parse_status_uid(text: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("Uid:")?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

/// Return the single-character state following the last `)` in procfs `stat`.
pub fn parse_stat_state_char(text: &str) -> Option<char> {
    let (_, rest) = text.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

/// Parse procfs `stat` into a typed [`ProcessState`].
pub fn parse_process_state(text: &str) -> Option<ProcessState> {
    parse_stat_state_char(text).map(ProcessState::from_stat_char)
}

/// Parse the process start time (field 22) from procfs `stat`.
pub fn parse_stat_start_ticks(text: &str) -> Option<u64> {
    let (_, rest) = text.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    // State, ppid, pgrp, session; then skip tty_nr (7) through itrealvalue (21)
    // so the next field is starttime (22).
    let _state = fields.next()?;
    let _ppid = fields.next()?;
    let _pgrp = fields.next()?;
    let _session = fields.next()?;
    fields.nth(15)?.parse().ok()
}

/// Parse parent, process group, session and start time from procfs `stat`.
pub fn parse_stat_lineage(pid: u32, text: &str) -> Option<ProcessLineage> {
    let (_, rest) = text.rsplit_once(')')?;
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    // tty_nr (7) through itrealvalue (21) precede starttime (22).
    let start_ticks = fields.nth(15)?.parse().ok()?;
    Some(ProcessLineage {
        pid,
        ppid,
        pgrp,
        session,
        start_ticks,
    })
}

/// Parse `/proc/<pid>/cmdline` NUL-separated arguments (lossy UTF-8).
pub fn parse_cmdline(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let body = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if body.is_empty() {
        return Vec::new();
    }
    body.split(|&byte| byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

/// Native signal implementation using only `libc::kill`/`libc::killpg`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxProcessControl;

impl LinuxProcessControl {
    /// Create the native signal controller.
    pub fn new() -> Self {
        Self
    }
}

impl ProcessControl for LinuxProcessControl {
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
        raw_signal_pid(pid, signal)
    }

    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
        raw_signal_group(pgid, signal)
    }
}

fn guard_target(target: u32) -> Result<libc::pid_t, SignalError> {
    if target <= 1 || target > i32::MAX as u32 {
        return Err(SignalError::InvalidTarget { target });
    }
    Ok(target as libc::pid_t)
}

fn signal_number(signal: Signal) -> libc::c_int {
    match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    }
}

fn map_signal_result(
    target: u32,
    result: libc::c_int,
    error: Option<io::Error>,
) -> Result<(), SignalError> {
    if result == 0 {
        return Ok(());
    }
    let error = error.unwrap_or_else(io::Error::last_os_error);
    match error.raw_os_error() {
        // The process/group is already gone; signalling is idempotent.
        Some(libc::ESRCH) => Ok(()),
        Some(libc::EPERM) => Err(SignalError::PermissionDenied {
            target,
            detail: error.to_string(),
        }),
        Some(libc::EINVAL) => Err(SignalError::InvalidTarget { target }),
        raw_os_error => Err(SignalError::Io {
            target,
            raw_os_error,
            detail: error.to_string(),
        }),
    }
}

pub(crate) fn raw_signal_pid(pid: u32, signal: Signal) -> Result<(), SignalError> {
    let target = guard_target(pid)?;
    let raw = signal_number(signal);
    // SAFETY: kill(2) receives a validated positive pid and a signal constant.
    let result = unsafe { libc::kill(target, raw) };
    map_signal_result(pid, result, None)
}

pub(crate) fn raw_signal_group(pgid: u32, signal: Signal) -> Result<(), SignalError> {
    let target = guard_target(pgid)?;
    let raw = signal_number(signal);
    // SAFETY: killpg(2) receives a validated positive process group id and a
    // signal constant.
    let result = unsafe { libc::killpg(target, raw) };
    map_signal_result(pgid, result, None)
}

/// Read the process state character from the real `/proc` for one of our own
/// children. Used by process termination to avoid reaping a group leader
/// before signalling surviving group members.
pub(crate) fn proc_state_char(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_stat_state_char(&stat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::linux::test_support::TempDir;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn write_fixture(root: &TempDir, pid: u32, comm: &str, uid: u32, state: char, argv: &[&str]) {
        let base = root.join(format!("proc/{pid}"));
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(
            base.join("status"),
            format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
        )
        .unwrap();
        fs::write(
            base.join("stat"),
            format!("{pid} ({comm}) {state} 1 2 3 4 5 6 7 8 9 10\n"),
        )
        .unwrap();
        let mut cmdline = Vec::new();
        for arg in argv {
            cmdline.extend_from_slice(arg.as_bytes());
            cmdline.push(0);
        }
        fs::write(base.join("cmdline"), cmdline).unwrap();
    }

    #[test]
    fn parses_stat_state_and_cmdline_pure_helpers() {
        assert_eq!(parse_stat_state_char("123 (gpclient) S 1 2 3"), Some('S'));
        // The comm field itself may contain spaces and parentheses; the state
        // follows the last ')'.
        assert_eq!(
            parse_stat_state_char("123 (weird) name) Z 1 2 3"),
            Some('Z')
        );
        assert_eq!(
            parse_process_state("7 (x) R 0 0"),
            Some(ProcessState::Running)
        );
        assert_eq!(parse_process_state("garbage"), None);
        assert_eq!(
            parse_cmdline(b"gpclient\0connect\0--cookie-on-stdin\0"),
            vec!["gpclient", "connect", "--cookie-on-stdin"]
        );
        assert!(parse_cmdline(b"").is_empty());
        assert!(parse_cmdline(b"\0").is_empty());
        assert_eq!(parse_cmdline(b"a\0\0b"), vec!["a", "", "b"]);
        assert_eq!(
            parse_status_uid("Name:\tgpclient\nUid:\t1000\t1000\t1000\t1000\n"),
            Some(1000)
        );
        assert_eq!(parse_status_uid("Name:\tgpclient\n"), None);
        assert_eq!(ProcessState::from_stat_char('Z'), ProcessState::Zombie);
        assert!(!ProcessState::Zombie.is_alive());
        assert!(ProcessState::Sleeping.is_alive());
    }

    #[test]
    fn parses_and_reads_stat_start_ticks() {
        let stat = "123 (gpclient) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 99999\n";
        assert_eq!(parse_stat_start_ticks(stat), Some(99999));
        assert_eq!(parse_stat_start_ticks("123 (gpclient) S 1 2"), None);

        let root = TempDir::new("procfs-ticks");
        let base = root.join("proc/321");
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("stat"),
            "321 (gpclient) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 424242\n",
        )
        .unwrap();
        let inspector = LinuxProcessInspector::with_proc_root(root.join("proc"));
        assert_eq!(inspector.start_ticks(321), Ok(Some(424242)));
        assert_eq!(
            inspector.start_ticks(999),
            Err(ProcessError::NotFound { pid: 999 })
        );
    }

    #[test]
    fn parses_stat_lineage_including_awkward_comm() {
        let stat = "55 (a) b) c) S 11 22 33 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 777\n";
        assert_eq!(
            parse_stat_lineage(55, stat),
            Some(ProcessLineage {
                pid: 55,
                ppid: 11,
                pgrp: 22,
                session: 33,
                start_ticks: 777,
            })
        );
        assert_eq!(parse_stat_lineage(55, "55 (x) S 1 2"), None);
        assert_eq!(parse_stat_lineage(55, "garbage"), None);
    }

    fn write_stat(
        root: &TempDir,
        pid: u32,
        state: char,
        ppid: u32,
        pgrp: u32,
        sid: u32,
        ticks: u64,
    ) {
        let base = root.join(format!("proc/{pid}"));
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("stat"),
            format!("{pid} (proc) {state} {ppid} {pgrp} {sid} 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 {ticks}\n"),
        )
        .unwrap();
    }

    #[test]
    fn lineage_and_list_lineage_read_a_synthetic_procfs() {
        let root = TempDir::new("procfs-lineage");
        write_stat(&root, 200, 'S', 1, 200, 200, 5000);
        write_stat(&root, 201, 'S', 200, 200, 200, 5001);
        write_stat(&root, 300, 'Z', 201, 300, 300, 6000);
        // Non-numeric and malformed entries are skipped by the scan.
        fs::create_dir_all(root.join("proc/self")).unwrap();
        fs::create_dir_all(root.join("proc/400")).unwrap();
        fs::write(root.join("proc/400/stat"), "400 (broken) S\n").unwrap();

        let inspector = LinuxProcessInspector::with_proc_root(root.join("proc"));
        assert_eq!(
            inspector.lineage(201),
            Ok(ProcessLineage {
                pid: 201,
                ppid: 200,
                pgrp: 200,
                session: 200,
                start_ticks: 5001,
            })
        );
        assert_eq!(
            inspector.lineage(999),
            Err(ProcessError::NotFound { pid: 999 })
        );
        assert!(matches!(
            inspector.lineage(400),
            Err(ProcessError::Io { pid: Some(400), .. })
        ));

        let all = inspector.list_lineage().unwrap();
        assert_eq!(
            all.iter().map(|entry| entry.pid).collect::<Vec<_>>(),
            vec![200, 201, 300]
        );
        assert_eq!(all[2].ppid, 201);
        assert_eq!(all[2].start_ticks, 6000);

        let missing_root = TempDir::new("procfs-lineage-missing");
        let missing = LinuxProcessInspector::with_proc_root(missing_root.join("no-proc"));
        assert!(matches!(
            missing.list_lineage(),
            Err(ProcessError::Unsupported { .. })
        ));
    }

    #[test]
    fn synthetic_procfs_supports_inspect_and_list_named() {
        let root = TempDir::new("procfs");
        write_fixture(
            &root,
            4242,
            "gpclient",
            1000,
            'S',
            &[
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "vpn.example.com",
            ],
        );
        write_fixture(&root, 4300, "gpclient", 1000, 'Z', &["gpclient", "connect"]);
        write_fixture(&root, 999, "bash", 1000, 'R', &["bash", "-l"]);
        // Non-numeric entries are ignored.
        fs::create_dir_all(root.join("proc/self")).unwrap();

        let inspector = LinuxProcessInspector::with_proc_root(root.join("proc"));
        let info = inspector.inspect(4242).unwrap();
        assert_eq!(info.pid, 4242);
        assert_eq!(info.name, "gpclient");
        assert_eq!(info.uid, 1000);
        assert_eq!(info.state, ProcessState::Sleeping);
        assert_eq!(
            info.argv,
            vec![
                "gpclient",
                "connect",
                "--cookie-on-stdin",
                "vpn.example.com"
            ]
        );

        let zombie = inspector.inspect(4300).unwrap();
        assert_eq!(zombie.state, ProcessState::Zombie);

        let named = inspector.list_named("gpclient").unwrap();
        assert_eq!(named.len(), 2);
        assert_eq!(named[0].pid, 4242);
        assert_eq!(named[1].pid, 4300);
        assert!(inspector.list_named("missing").unwrap().is_empty());
    }

    #[test]
    fn inspect_reports_not_found_and_unreadable_errors() {
        let root = TempDir::new("procfs-errors");
        fs::create_dir_all(root.join("proc")).unwrap();
        let inspector = LinuxProcessInspector::with_proc_root(root.join("proc"));
        assert_eq!(
            inspector.inspect(1234),
            Err(ProcessError::NotFound { pid: 1234 })
        );

        // Missing procfs root is a typed unsupported error, not a panic.
        let missing_root = TempDir::new("procfs-missing");
        let missing = LinuxProcessInspector::with_proc_root(missing_root.join("no-proc"));
        assert!(matches!(
            missing.list_named("gpclient"),
            Err(ProcessError::Unsupported { .. })
        ));

        write_fixture(&root, 77, "gpclient", 0, 'S', &["gpclient"]);
        let comm = root.join("proc/77/comm");
        fs::set_permissions(&comm, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        // Root bypasses mode bits; only assert the permission mapping for an
        // unprivileged test user.
        if inspector.current_uid() != 0 {
            assert!(matches!(
                inspector.inspect(77),
                Err(ProcessError::PermissionDenied { pid: Some(77), .. })
            ));
        }
    }

    #[test]
    fn malformed_status_is_a_typed_io_error() {
        let root = TempDir::new("procfs-malformed");
        let base = root.join("proc/88");
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("comm"), "gpclient\n").unwrap();
        fs::write(base.join("status"), "Name:\tgpclient\n").unwrap();
        fs::write(base.join("stat"), "88 (gpclient) S 1\n").unwrap();
        fs::write(base.join("cmdline"), b"gpclient\0").unwrap();
        let inspector = LinuxProcessInspector::with_proc_root(root.join("proc"));
        assert!(matches!(
            inspector.inspect(88),
            Err(ProcessError::Io { pid: Some(88), .. })
        ));
    }

    #[test]
    fn current_uid_uses_geteuid() {
        let inspector = LinuxProcessInspector::new();
        // SAFETY: geteuid has no preconditions or side effects.
        let expected = unsafe { libc::geteuid() as u32 };
        assert_eq!(inspector.current_uid(), expected);
    }

    fn exited(pid: u32) -> bool {
        !Path::new(&format!("/proc/{pid}")).exists()
    }

    #[test]
    fn signal_pid_terminates_a_child_and_esrch_is_benign() {
        let control = LinuxProcessControl::new();
        let mut child = Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        control.signal_pid(pid, Signal::Term).expect("signal child");
        let status = child.wait().expect("reap child");
        assert!(!status.success());
        assert!(exited(pid));

        // A PID that has exited / is out of range yields ESRCH, treated as OK.
        assert_eq!(control.signal_pid(999_999_999, Signal::Term), Ok(()));

        for target in [0, 1, u32::MAX] {
            assert_eq!(
                control.signal_pid(target, Signal::Term),
                Err(SignalError::InvalidTarget { target })
            );
            assert_eq!(
                control.signal_group(target, Signal::Term),
                Err(SignalError::InvalidTarget { target })
            );
        }
    }

    #[test]
    fn signal_group_terminates_a_process_group() {
        let control = LinuxProcessControl::new();
        let mut child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("spawn grouped sleep");
        let pid = child.id();
        control
            .signal_group(pid, Signal::Term)
            .expect("signal group");
        let status = child.wait().expect("reap grouped child");
        assert!(!status.success());
        assert!(exited(pid));

        let deadline = Instant::now() + Duration::from_secs(2);
        while !exited(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(exited(pid));
    }

    #[test]
    fn maps_signal_errno_values_to_typed_errors() {
        let eperm = io::Error::from_raw_os_error(libc::EPERM);
        assert!(matches!(
            map_signal_result(42, -1, Some(eperm)),
            Err(SignalError::PermissionDenied { target: 42, .. })
        ));
        let esrch = io::Error::from_raw_os_error(libc::ESRCH);
        assert_eq!(map_signal_result(42, -1, Some(esrch)), Ok(()));
        let einval = io::Error::from_raw_os_error(libc::EINVAL);
        assert_eq!(
            map_signal_result(42, -1, Some(einval)),
            Err(SignalError::InvalidTarget { target: 42 })
        );
    }
}
