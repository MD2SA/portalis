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

fn write_stat(root: &TempDir, pid: u32, state: char, ppid: u32, pgrp: u32, sid: u32, ticks: u64) {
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
