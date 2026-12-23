use super::child_guard::{
    discover_tree, identity_alive, linux_platform, process_comm, process_state, protected_process,
    signal_group, signal_pid,
};
use super::*;
use crate::platform::{
    ProcessControl, ProcessInspector, ProcessLineage, ProcessState, Signal, SignalError,
};
use crate::platform::{ProcessError, ProcessInfo};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn sleeper() -> Child {
    Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn test child")
}

fn exited(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

fn fake_tree() -> crate::backend::test_support::FakeProcessInspector {
    use crate::backend::test_support::{fake_process, FakeProcessInspector};
    let live =
        |pid, name, argv: &[&str]| fake_process(pid, name, 1000, ProcessState::Running, argv);
    FakeProcessInspector::new(1000)
        // Leader (sudo) with its own group.
        .with_process(live(5000, "sudo", &["sudo", "gpclient"]), 100)
        .with_lineage(5000, 1, 5000, 5000)
        // Monitor in a new session/group, child of the leader.
        .with_process(live(5001, "sudo", &["sudo"]), 101)
        .with_lineage(5001, 5000, 5001, 5001)
        // Real tunnel: child of the monitor in yet another group.
        .with_process(live(5002, "gpclient", &["gpclient", "connect"]), 102)
        .with_lineage(5002, 5001, 5002, 5001)
        // Unrelated bystander.
        .with_process(live(6000, "sleep", &["sleep", "30"]), 200)
        .with_lineage(6000, 1, 6000, 6000)
}

fn grouped_sleeper() -> Child {
    use std::os::unix::process::CommandExt;
    Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("spawn grouped test child")
}

fn stopped(pid: u32) -> bool {
    let inspector = linux_platform().1;
    let mut gone = false;
    for _ in 0..200 {
        if !process_state(&*inspector, pid).is_some_and(ProcessState::is_alive) {
            gone = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    gone
}

fn wait_for_pid_file(path: &Path) -> u32 {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                return pid;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("pid file was not written: {}", path.display());
}

#[derive(Default)]
struct RecordingControl {
    pid_calls: std::sync::Mutex<Vec<(u32, Signal)>>,
    group_calls: std::sync::Mutex<Vec<(u32, Signal)>>,
    fail_esrch: bool,
    inner: Option<Arc<dyn ProcessControl>>,
}

impl ProcessControl for RecordingControl {
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
        self.pid_calls.lock().unwrap().push((pid, signal));
        if self.fail_esrch {
            return Err(SignalError::Io {
                target: pid,
                raw_os_error: Some(libc::ESRCH),
                detail: "gone".to_string(),
            });
        }
        match &self.inner {
            Some(inner) => inner.signal_pid(pid, signal),
            None => Ok(()),
        }
    }

    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
        self.group_calls.lock().unwrap().push((pgid, signal));
        if self.fail_esrch {
            return Err(SignalError::Io {
                target: pgid,
                raw_os_error: Some(libc::ESRCH),
                detail: "gone".to_string(),
            });
        }
        match &self.inner {
            Some(inner) => inner.signal_group(pgid, signal),
            None => Ok(()),
        }
    }
}

struct DeniedControl;

impl ProcessControl for DeniedControl {
    fn signal_pid(&self, pid: u32, _signal: Signal) -> Result<(), SignalError> {
        Err(SignalError::PermissionDenied {
            target: pid,
            detail: "denied".to_string(),
        })
    }

    fn signal_group(&self, pgid: u32, _signal: Signal) -> Result<(), SignalError> {
        Err(SignalError::PermissionDenied {
            target: pgid,
            detail: "denied".to_string(),
        })
    }
}

struct FakeInspector;

impl FakeInspector {
    fn info(pid: u32, name: &str, state: ProcessState, argv: &[&str]) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: name.to_string(),
            uid: 1000,
            state,
            argv: argv.iter().map(|arg| (*arg).to_string()).collect(),
        }
    }
}

impl ProcessInspector for FakeInspector {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        match pid {
            10 => Ok(Self::info(
                pid,
                "gpclient",
                ProcessState::Running,
                &["gpclient", "connect"],
            )),
            11 => Ok(Self::info(pid, "gpclient", ProcessState::Zombie, &[])),
            12 => Ok(Self::info(pid, "gpclient", ProcessState::Dead, &[])),
            13 => Ok(Self::info(pid, "gpclient", ProcessState::Stopped, &[])),
            14 => Ok(Self::info(
                pid,
                "gpservice",
                ProcessState::Sleeping,
                &["gpservice"],
            )),
            15 => Ok(Self::info(
                pid,
                "gpclient",
                ProcessState::Running,
                &["gpclient", "launch-gui"],
            )),
            16 => Err(ProcessError::NotFound { pid }),
            17 => Err(ProcessError::PermissionDenied {
                pid: Some(pid),
                path: std::path::PathBuf::from("/proc/17"),
                detail: "denied".to_string(),
            }),
            _ => Err(ProcessError::Io {
                pid: Some(pid),
                path: std::path::PathBuf::from("/proc"),
                detail: "io".to_string(),
            }),
        }
    }

    fn list_named(&self, _name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
        Ok(Vec::new())
    }

    fn current_uid(&self) -> u32 {
        1000
    }
}

// Spawns a grouped `sh` leader with a descendant in a new session that ignores TERM.
fn spawn_stubborn_tree(tag: &str) -> (Child, u32) {
    use std::os::unix::process::CommandExt;
    let path = std::env::temp_dir().join(format!("portalis-char-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "setsid sh -c 'echo $$ > {}; trap \"\" TERM; exec sleep 30' & wait",
        path.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn tree");
    let descendant = wait_for_pid_file(&path);
    let _ = std::fs::remove_file(&path);
    (child, descendant)
}

fn assert_no_orphans(leader: u32, descendant: u32) {
    assert!(stopped(leader), "leader {leader} survived");
    assert!(
        stopped(descendant),
        "orphan descendant {descendant} survived"
    );
}

struct SpyControl {
    inner: Arc<dyn ProcessControl>,
    pids: std::sync::Mutex<Vec<u32>>,
    groups: std::sync::Mutex<Vec<u32>>,
}

impl ProcessControl for SpyControl {
    fn signal_pid(&self, pid: u32, signal: Signal) -> Result<(), SignalError> {
        self.pids.lock().unwrap().push(pid);
        self.inner.signal_pid(pid, signal)
    }
    fn signal_group(&self, pgid: u32, signal: Signal) -> Result<(), SignalError> {
        self.groups.lock().unwrap().push(pgid);
        self.inner.signal_group(pgid, signal)
    }
}

struct RenamingInspector {
    inner: Arc<dyn ProcessInspector>,
    renamed: Vec<(u32, String, Vec<String>)>,
}

impl ProcessInspector for RenamingInspector {
    fn inspect(&self, pid: u32) -> Result<ProcessInfo, ProcessError> {
        let mut info = self.inner.inspect(pid)?;
        if let Some((_, name, argv)) = self.renamed.iter().find(|(p, _, _)| *p == pid) {
            info.name = name.clone();
            info.argv = argv.clone();
        }
        Ok(info)
    }
    fn list_named(&self, name: &str) -> Result<Vec<ProcessInfo>, ProcessError> {
        self.inner.list_named(name)
    }
    fn current_uid(&self) -> u32 {
        self.inner.current_uid()
    }
    fn lineage(&self, pid: u32) -> Result<ProcessLineage, ProcessError> {
        self.inner.lineage(pid)
    }
    fn list_lineage(&self) -> Result<Vec<ProcessLineage>, ProcessError> {
        self.inner.list_lineage()
    }
}

mod child_lifecycle;
mod guard;
mod platform;
mod state;
