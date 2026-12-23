use super::*;

#[test]
fn dropping_a_child_guard_terminates_and_reaps_the_child() {
    let child = sleeper();
    let pid = child.id();
    {
        let _guard = ChildGuard::new(managed_std_child(child, false));
    }
    assert!(exited(pid));
}

#[test]
fn dropping_a_grouped_child_guard_terminates_the_group() {
    use std::os::unix::process::CommandExt;

    let child = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .expect("spawn test child");
    let pid = child.id();
    {
        let _guard = ChildGuard::new_group(managed_std_child(child, true));
    }
    assert!(exited(pid));
}

#[test]
fn grouped_termination_kills_members_after_the_leader_exits() {
    use std::os::unix::process::CommandExt;

    let path = std::env::temp_dir().join(format!("portalis-group-member-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "trap 'exit 0' TERM; sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; wait",
        path.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn grouped test child");
    let mut member = None;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&path) {
            member = text.trim().parse::<u32>().ok();
            if member.is_some() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let member = member.expect("background group member pid");

    let mut guard = ChildGuard::new_group(managed_std_child(child, true));
    guard.terminate();

    let mut gone = false;
    for _ in 0..100 {
        if exited(member) {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "background group member survived termination");
    let _ = std::fs::remove_file(path);
}

#[test]
fn grouped_reap_kills_members_after_the_leader_exits() {
    use std::os::unix::process::CommandExt;

    let path = std::env::temp_dir().join(format!("portalis-reap-member-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 0",
        path.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn grouped test child");
    let mut member = None;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&path) {
            member = text.trim().parse::<u32>().ok();
            if member.is_some() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let member = member.expect("background group member pid");

    let mut connection = Connection::new(VpnState::Disconnected);
    connection.start_gpclient(ChildGuard::new_group(managed_std_child(child, true)));
    let mut status = None;
    for _ in 0..100 {
        status = connection.reap_child();
        if status.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(status.expect("leader should be reaped").success());

    let mut gone = false;
    for _ in 0..100 {
        if exited(member) {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "background group member survived reap");
    let _ = std::fs::remove_file(path);
}

#[test]
fn grouped_termination_kills_descendant_in_a_new_session() {
    use std::os::unix::process::CommandExt;

    let path = std::env::temp_dir().join(format!(
        "portalis-session-descendant-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
        path.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn grouped test child");
    let leader = child.id();
    let descendant = wait_for_pid_file(&path);
    let lineage = linux_platform()
        .1
        .lineage(descendant)
        .expect("descendant lineage");
    let (pgrp, session) = (lineage.pgrp, lineage.session);
    assert_ne!(pgrp, leader);
    assert_eq!(session, descendant);

    let mut bystander = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn bystander");
    let bystander_pid = bystander.id();

    let mut guard = ChildGuard::new_group(managed_std_child(child, true));
    let report = guard.terminate().expect("termination report");

    assert!(
        report.survivors.is_empty(),
        "survivors: {:?}",
        report.survivors
    );
    assert!(
        stopped(descendant),
        "new-session descendant survived termination"
    );
    assert!(stopped(leader));
    assert!(
        process_state(&*linux_platform().1, bystander_pid).is_some_and(ProcessState::is_alive),
        "unrelated bystander was killed"
    );

    let _ = bystander.kill();
    let _ = bystander.wait();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn grouped_termination_kills_descendant_that_outlives_its_leader() {
    use std::os::unix::process::CommandExt;

    let path =
        std::env::temp_dir().join(format!("portalis-orphan-descendant-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let script = format!(
        "trap 'exit 0' TERM; setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
        path.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn grouped test child");
    let leader = child.id();
    let descendant = wait_for_pid_file(&path);

    let mut guard = ChildGuard::new_group(managed_std_child(child, true));
    let report = guard.terminate().expect("termination report");

    assert!(
        report.survivors.is_empty(),
        "survivors: {:?}",
        report.survivors
    );
    assert!(stopped(leader), "leader survived termination");
    assert!(
        stopped(descendant),
        "descendant outlived leader termination"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn protected_processes_in_the_tree_are_never_signalled() {
    for (name, argv) in [
        ("gpservice", vec!["gpservice"]),
        ("gpgui", vec!["gpgui"]),
        ("gpgui-helper", vec!["gpgui-helper"]),
        ("gpclient", vec!["gpclient", "launch-gui"]),
    ] {
        let (child, descendant) = spawn_stubborn_tree("protected");
        let leader = child.id();
        let inspector = Arc::new(RenamingInspector {
            inner: linux_platform().1,
            renamed: vec![(
                descendant,
                name.to_string(),
                argv.iter().map(|arg| (*arg).to_string()).collect(),
            )],
        });
        let control = Arc::new(SpyControl {
            inner: linux_platform().0,
            pids: Default::default(),
            groups: Default::default(),
        });
        let mut guard = ChildGuard::with_process_platform(
            managed_std_child(child, true),
            true,
            control.clone(),
            inspector,
        );
        guard.refresh_tracked();
        let _ = guard.terminate();

        assert!(stopped(leader));
        assert!(
            !control.pids.lock().unwrap().contains(&descendant),
            "{name} was signalled by pid"
        );
        assert!(!control.groups.lock().unwrap().contains(&descendant));
        assert!(
            process_state(&*linux_platform().1, descendant).is_some_and(ProcessState::is_alive),
            "protected {name} was killed"
        );
        // SAFETY: plain kill(2) on a pid this test spawned.
        unsafe { libc::kill(descendant as libc::pid_t, libc::SIGKILL) };
        assert!(stopped(descendant));
    }
}

#[test]
fn a_recycled_pid_in_the_tracked_set_is_never_signalled() {
    let mut bystander = sleeper();
    let bystander_pid = bystander.id();
    let real = process_identity(&*linux_platform().1, bystander_pid).expect("bystander identity");
    let (child, descendant) = spawn_stubborn_tree("recycle");
    let leader = child.id();
    let control = Arc::new(SpyControl {
        inner: linux_platform().0,
        pids: Default::default(),
        groups: Default::default(),
    });
    let mut guard = ChildGuard::with_process_platform(
        managed_std_child(child, true),
        true,
        control.clone(),
        linux_platform().1,
    );
    guard.tracked.push(ProcessIdentity {
        pid: bystander_pid,
        start_ticks: real.start_ticks.wrapping_add(1),
    });
    let report = guard.terminate().expect("report");

    assert_no_orphans(leader, descendant);
    assert!(report.survivors.is_empty());
    assert!(!control.pids.lock().unwrap().contains(&bystander_pid));
    assert!(!exited(bystander_pid) && bystander.try_wait().unwrap().is_none());
    let _ = bystander.kill();
    let _ = bystander.wait();
}
