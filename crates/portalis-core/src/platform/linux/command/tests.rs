use super::*;
use crate::platform::linux::test_support::TempDir;
use crate::platform::SpawnStdio;
use std::fs;
use std::io::Read;

fn path_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn wait_gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !path_exists(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn run_captures_output_status_and_default_locale() {
    let runner = LinuxCommandRunner::new();
    let output = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "printf out; printf err >&2; exit 7"])
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(output.code(), Some(7));
    assert!(!output.success());
    assert_eq!(output.stdout_lossy(), "out");
    assert_eq!(output.stderr_lossy(), "err");

    let locale = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "printf '%s|%s' \"$LC_ALL\" \"$GP_TEST_VAR\""])
                .env("GP_TEST_VAR", "value")
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(locale.stdout_lossy(), "C|value");

    let overridden = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "printf '%s' \"$LC_ALL\""])
                .env("LC_ALL", "C.UTF-8")
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(overridden.stdout_lossy(), "C.UTF-8");
}

#[test]
fn run_survives_concurrent_fresh_script_writes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("command-etxtbsy");
    let handles: Vec<_> = (0..8)
        .map(|worker| {
            let base = dir.path().to_path_buf();
            thread::spawn(move || {
                let runner = LinuxCommandRunner::new();
                for round in 0..25 {
                    let script = base.join(format!("script-{worker}-{round}"));
                    fs::write(&script, b"#!/bin/sh\nexit 0\n").unwrap();
                    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
                    let output = runner
                        .run(&CommandSpec::new(&script).timeout(Duration::from_secs(5)))
                        .unwrap_or_else(|error| panic!("{}: {error:?}", script.display()));
                    assert!(output.success());
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
}

#[test]
fn run_supports_cwd_and_piped_stdin() {
    let dir = TempDir::new("command-run-cwd");
    let runner = LinuxCommandRunner::new();
    let cwd = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "pwd"])
                .cwd(dir.path())
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(
        Path::new(cwd.stdout_lossy().trim()),
        fs::canonicalize(dir.path()).unwrap().as_path()
    );

    let piped = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "cat"])
                .input(b"secret cookie\n".to_vec())
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(piped.stdout_lossy(), "secret cookie\n");

    let early_exit = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", "exit 3"])
                .input(vec![b'x'; 128 * 1024])
                .timeout(Duration::from_secs(5)),
        )
        .unwrap();
    assert_eq!(early_exit.code(), Some(3));
}

#[test]
fn run_reports_missing_program() {
    let runner = LinuxCommandRunner::new();
    let error = runner
        .run(&CommandSpec::new("/definitely/missing/portalis-binary"))
        .unwrap_err();
    assert!(error.is_not_found());
    assert!(error.to_string().contains("not found"));
}

#[test]
fn run_times_out_kills_reaps_and_reports_typed_error() {
    let dir = TempDir::new("command-run-timeout");
    let pid_file = dir.join("pid");
    let runner = LinuxCommandRunner::new();
    let started = Instant::now();
    let error = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args([
                    "-c",
                    &format!("echo $$ > {}; exec sleep 30", pid_file.display()),
                ])
                .timeout(Duration::from_millis(150)),
        )
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(2));
    let CommandError::Timeout { timeout, .. } = &error else {
        panic!("unexpected error: {error:?}");
    };
    assert_eq!(*timeout, Duration::from_millis(150));
    let pid: u32 = fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid");
    assert!(wait_gone(pid), "timed-out child {pid} was not reaped");
}

#[test]
fn run_timeout_kills_whole_process_group_after_term_grace() {
    let dir = TempDir::new("command-run-group-timeout");
    let member_file = dir.join("member");
    let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
    let script = format!(
        "trap '' TERM; sh -c 'sleep 30' & echo $! > {}; wait",
        member_file.display()
    );
    let started = Instant::now();
    let error = runner
        .run(
            &CommandSpec::new("/bin/sh")
                .args(["-c", &script])
                .timeout(Duration::from_millis(200)),
        )
        .unwrap_err();
    assert!(error.is_timeout(), "unexpected error: {error:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
    let member: u32 = fs::read_to_string(&member_file)
        .expect("member pid file")
        .trim()
        .parse()
        .expect("member pid");
    assert!(
        wait_gone(member),
        "TERM-ignoring group member {member} survived timeout"
    );
}

#[test]
fn spawn_pipes_stdin_and_stdout() {
    let runner = LinuxCommandRunner::new();
    let mut child = runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args(["-c", "IFS= read -r line; printf 'got:%s' \"$line\""])
                .stdin(SpawnStdio::Piped)
                .stdout(SpawnStdio::Piped)
                .stderr(SpawnStdio::Piped),
        )
        .unwrap();
    child.write_stdin(b"hello\n").expect("write stdin");
    let mut stdout = String::new();
    child
        .take_stdout()
        .expect("piped stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    assert_eq!(stdout, "got:hello");
    let status = child.wait().expect("wait child");
    assert!(status.success());
    assert!(!child.is_grouped());
}

#[test]
fn spawn_redirects_stdout_and_stderr_to_log_files() {
    let dir = TempDir::new("command-spawn-log");
    let log_path = dir.join("gpclient.log");
    let log = fs::File::create(&log_path).unwrap();
    let log_err = log.try_clone().unwrap();
    let runner = LinuxCommandRunner::new();
    let mut child = runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args(["-c", "printf out; printf err >&2"])
                .stdout(SpawnStdio::File(log))
                .stderr(SpawnStdio::File(log_err)),
        )
        .unwrap();
    assert!(child.wait().unwrap().success());
    let text = fs::read_to_string(&log_path).unwrap();
    assert!(text.contains("out"));
    assert!(text.contains("err"));
}

#[test]
fn spawn_group_termination_kills_descendants() {
    let dir = TempDir::new("command-spawn-group");
    let member_file = dir.join("member");
    let script = format!(
        "trap '' TERM; sh -c 'sleep 30' & echo $! > {}; wait",
        member_file.display()
    );
    let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
    let mut child = runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args(["-c", &script])
                .process_group(true),
        )
        .unwrap();
    let pid = child.pid();
    assert!(child.is_grouped());
    // SAFETY: getpgid takes a pid and has no side effects.
    let pgid = unsafe { libc::getpgid(pid as libc::pid_t) };
    assert_eq!(pgid, pid as libc::pid_t);

    let mut member = None;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&member_file) {
            member = text.trim().parse::<u32>().ok();
            if member.is_some() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    let member = member.expect("background group member pid");

    let status = child.terminate().unwrap();
    assert!(status.is_some());
    assert!(wait_gone(pid));
    assert!(
        wait_gone(member),
        "background group member {member} survived terminate"
    );
}

#[test]
fn dropping_managed_child_terminates_and_reaps_it() {
    let runner = LinuxCommandRunner::new();
    let child = runner.spawn(&SpawnSpec::new("sleep").arg("30")).unwrap();
    let pid = child.pid();
    drop(child);
    assert!(wait_gone(pid));
}

#[test]
fn grouped_try_wait_cleans_up_members_after_leader_exits() {
    let dir = TempDir::new("command-group-reap");
    let member_file = dir.join("member");
    let script = format!(
        "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 0",
        member_file.display()
    );
    let runner = LinuxCommandRunner::with_term_grace(Duration::from_millis(100));
    let mut child = runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args(["-c", &script])
                .process_group(true),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut member = None;
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&member_file) {
            member = text.trim().parse::<u32>().ok();
            if member.is_some() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    let member = member.expect("background group member pid");

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut status = None;
    while Instant::now() < deadline {
        if let Some(found) = child.try_wait().expect("try_wait") {
            status = Some(found);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(status.expect("leader should exit").success());
    assert!(
        wait_gone(member),
        "background group member {member} survived leader reap"
    );
}

#[test]
fn parent_thread_death_terminates_child_with_parent_death_signal() {
    let child = thread::spawn(move || {
        LinuxCommandRunner::new()
            .spawn(
                &SpawnSpec::new("sleep")
                    .arg("30")
                    .terminate_on_parent_death(true),
            )
            .expect("spawn child")
    })
    .join()
    .expect("spawn thread");
    let mut child = child;
    let status = child
        .wait_grace(Duration::from_secs(2))
        .expect("wait for orphaned child")
        .expect("child should terminate when its parent thread exits");
    assert!(!status.success());
}

#[test]
fn spawn_reports_missing_program() {
    let runner = LinuxCommandRunner::new();
    let error = runner
        .spawn(&SpawnSpec::new("/definitely/missing/portalis-binary"))
        .err()
        .expect("missing program should fail");
    assert!(error.is_not_found());
}

#[test]
fn wait_grace_returns_early_exit_status() {
    let runner = LinuxCommandRunner::new();
    let mut child = runner
        .spawn(&SpawnSpec::new("/bin/sh").args(["-c", "exit 9"]))
        .unwrap();
    let status = child
        .wait_grace(Duration::from_secs(2))
        .unwrap()
        .expect("early exit status");
    assert_eq!(status.code(), Some(9));
}

#[test]
fn command_exists_checks_paths_and_path_dirs() {
    let dir = TempDir::new("command-exists");
    let script = dir.write_script("fake-tool", "exit 0");
    assert!(command_exists(&script));
    assert!(!command_exists(&dir.join("missing-tool")));
    assert!(command_exists(Path::new("sh")));
}

#[test]
fn spawn_spec_options_use_cwd_env_and_default_locale() {
    let dir = TempDir::new("command-spawn-options");
    let runner = LinuxCommandRunner::new();
    let mut child = runner
        .spawn(
            &SpawnSpec::new("/bin/sh")
                .args([
                    "-c",
                    "printf '%s|%s|%s' \"$PWD\" \"$GP_SPAWN_VAR\" \"$LC_ALL\"",
                ])
                .cwd(dir.path())
                .env("GP_SPAWN_VAR", "v")
                .stdout(SpawnStdio::Piped),
        )
        .unwrap();
    let mut stdout = String::new();
    child
        .take_stdout()
        .expect("piped stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    assert!(child.wait().unwrap().success());
    let parts: Vec<&str> = stdout.split('|').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(
        fs::canonicalize(parts[0]).unwrap(),
        fs::canonicalize(dir.path()).unwrap()
    );
    assert_eq!(parts[1], "v");
    assert_eq!(parts[2], "C");
}

#[test]
fn spawn_detached_starts_a_new_session_with_null_stdio() {
    let dir = TempDir::new("command-detached");
    let pid_file = dir.join("info");
    let script = dir.write_script(
        "detached",
        &format!(
            "sid=$(sed 's/.*) //' /proc/$$/stat | cut -d' ' -f4); \
             echo \"$$ $sid $(readlink /proc/$$/fd/0) $(readlink /proc/$$/fd/1) $(readlink /proc/$$/fd/2)\" > {}; \
             exec sleep 30",
            pid_file.display()
        ),
    );
    let runner = LinuxCommandRunner::new();
    let started = Instant::now();
    runner
        .spawn_detached(&CommandSpec::new(&script))
        .expect("detached spawn");
    assert!(started.elapsed() < Duration::from_secs(2));

    let deadline = Instant::now() + Duration::from_secs(2);
    let info = loop {
        if let Ok(text) = fs::read_to_string(&pid_file) {
            break text;
        }
        assert!(Instant::now() < deadline, "detached script did not run");
        thread::sleep(Duration::from_millis(10));
    };
    let fields: Vec<&str> = info.split_whitespace().collect();
    assert_eq!(fields.len(), 5, "{info:?}");
    let pid: u32 = fields[0].parse().expect("pid");
    let sid: u32 = fields[1].parse().expect("session id");
    assert_eq!(pid, sid, "detached child must lead its own session");
    assert_eq!(&fields[2..], &["/dev/null", "/dev/null", "/dev/null"]);

    // SAFETY: kill sends SIGKILL to a child pid created by this test.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while path_exists(pid) && Instant::now() < deadline {
        // SAFETY: waitpid with WNOHANG reaps only this test's stopped child.
        let reaped =
            unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) };
        if reaped == pid as libc::pid_t {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !path_exists(pid),
        "detached test child {pid} was not cleaned up"
    );
}
