use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use portalis_core::platform::InstallMethod;

use super::*;

fn arg_strings(args: Vec<OsString>) -> Vec<String> {
    args.into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn command_args_pass_only_the_fixed_script_and_method() {
    for (method, token) in [
        (InstallMethod::Arch, "arch"),
        (InstallMethod::Ubuntu, "ubuntu"),
        (InstallMethod::Fedora, "fedora"),
    ] {
        let args = arg_strings(root_install_args(method));
        assert_eq!(
            &args[..4],
            ["/bin/sh", "-c", ROOT_INSTALL_SCRIPT, "portalis-install"]
        );
        assert_eq!(args[4], token);
        assert_eq!(args.len(), 5);
    }
}

#[test]
fn confirmations_name_exactly_what_changes() {
    assert_eq!(
        confirmation(InstallMethod::Ubuntu),
        "This adds the yuezk PPA and installs globalprotect-openconnect. Your system will ask for your password."
    );
    assert_eq!(
        confirmation(InstallMethod::Arch),
        "This installs globalprotect-openconnect. Your system will ask for your password."
    );
    assert_eq!(
        confirmation(InstallMethod::Fedora),
        "This adds the yuezk/globalprotect-openconnect COPR and installs globalprotect-openconnect. Your system will ask for your password."
    );
}

#[test]
fn error_mapping_handles_cancel_auth_arch_and_details() {
    assert_eq!(
        classify_failure(InstallMethod::Ubuntu, Some(126), ""),
        InstallError::Cancelled
    );
    assert_eq!(
        classify_failure(InstallMethod::Ubuntu, Some(127), ""),
        InstallError::NotAuthorized
    );
    assert_eq!(
        classify_failure(InstallMethod::Arch, Some(1), "error: target not found"),
        InstallError::Failed(
            "Install failed: target not found. Update your system with sudo pacman -Syu, then try again."
                .to_string()
        )
    );
    assert_eq!(
        classify_failure(
            InstallMethod::Ubuntu,
            Some(1),
            "E: Unable to locate package globalprotect-openconnect"
        ),
        InstallError::Failed(
            "Install failed: Unable to locate package globalprotect-openconnect.".to_string()
        )
    );
    assert_eq!(
        classify_failure(
            InstallMethod::Fedora,
            Some(1),
            "portalis-install: upstream error."
        ),
        InstallError::Failed("Install failed: upstream error.".to_string())
    );
    assert_eq!(
        classify_failure(InstallMethod::Fedora, Some(1), ""),
        InstallError::Failed("Install failed.".to_string())
    );
    assert_eq!(
        classify_failure(InstallMethod::Ubuntu, None, "killed"),
        InstallError::Failed("Install failed: killed.".to_string())
    );
}

#[test]
fn quit_is_blocked_only_while_installing() {
    assert!(!quit_blocked_by_install(&State::Idle { note: None }));
    assert!(!quit_blocked_by_install(&State::Confirm {
        method: InstallMethod::Arch
    }));
    assert!(quit_blocked_by_install(&State::Installing {
        method: InstallMethod::Arch
    }));
    assert!(!quit_blocked_by_install(&State::Failed {
        message: "failed".to_string(),
    }));
    assert!(!quit_blocked_by_install(&State::Done));
}

fn wait_for_poll(installer: &mut Installer) -> Poll {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match installer.poll() {
            Poll::Unchanged if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            poll => return poll,
        }
    }
}

#[test]
fn request_cancel_and_confirm_transitions() {
    let mut fresh = Installer::new();
    assert!(fresh.start_with(InstallMethod::Arch, |_| Ok(())).is_err());
    assert_eq!(fresh.snapshot(), State::Idle { note: None });

    let mut installer = Installer::new();
    assert_eq!(installer.snapshot(), State::Idle { note: None });
    installer.request(InstallMethod::Arch);
    assert_eq!(
        installer.snapshot(),
        State::Confirm {
            method: InstallMethod::Arch
        }
    );
    installer.cancel();
    assert_eq!(installer.snapshot(), State::Idle { note: None });

    installer.request(InstallMethod::Ubuntu);
    assert!(installer
        .start_with(InstallMethod::Arch, |_| Ok(()))
        .is_err());
    assert_eq!(
        installer.snapshot(),
        State::Confirm {
            method: InstallMethod::Ubuntu
        }
    );
}

#[test]
fn start_polls_to_done_without_a_second_start() {
    let mut installer = Installer::new();
    installer.request(InstallMethod::Fedora);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    installer
        .start_with(InstallMethod::Fedora, move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        installer.snapshot(),
        State::Installing {
            method: InstallMethod::Fedora
        }
    );
    assert!(installer
        .start_with(InstallMethod::Fedora, |_| Ok(()))
        .is_ok());
    assert_eq!(wait_for_poll(&mut installer), Poll::Done);
    assert_eq!(installer.snapshot(), State::Done);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        installer.start(InstallMethod::Fedora),
        Err("Confirm the install first.".to_string())
    );
}

#[test]
fn cancelled_prompt_returns_to_idle_with_a_note() {
    let mut installer = Installer::new();
    installer.request(InstallMethod::Arch);
    installer
        .start_with(InstallMethod::Arch, |_| Err(InstallError::Cancelled))
        .unwrap();
    assert_eq!(wait_for_poll(&mut installer), Poll::Cancelled);
    assert_eq!(
        installer.snapshot(),
        State::Idle {
            note: Some(CANCELLED_NOTE.to_string())
        }
    );
}

#[test]
fn failed_install_records_the_message() {
    let mut installer = Installer::new();
    installer.request(InstallMethod::Fedora);
    installer
        .start_with(InstallMethod::Fedora, |_| {
            Err(InstallError::Failed("broken".to_string()))
        })
        .unwrap();
    assert_eq!(
        wait_for_poll(&mut installer),
        Poll::Failed {
            message: "broken".to_string()
        }
    );
    assert_eq!(
        installer.snapshot(),
        State::Failed {
            message: "broken".to_string()
        }
    );
}

#[test]
fn a_failed_authorization_has_its_own_message() {
    let mut installer = Installer::new();
    installer.request(InstallMethod::Ubuntu);
    installer
        .start_with(InstallMethod::Ubuntu, |_| Err(InstallError::NotAuthorized))
        .unwrap();
    assert_eq!(
        wait_for_poll(&mut installer),
        Poll::Failed {
            message: AUTH_FAILED.to_string()
        }
    );
}

fn system_tool(name: &str) -> PathBuf {
    for dir in ["/usr/bin", "/bin"] {
        let path = PathBuf::from(dir).join(name);
        if path.exists() {
            return path;
        }
    }
    panic!("missing system tool {name}");
}

fn make_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    for tool in ["mktemp", "tail", "rm", "cp", "chmod"] {
        symlink(system_tool(tool), bin.join(tool)).unwrap();
    }
    bin
}

fn write_stub(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    let script = format!(
        "#!/bin/sh\n\
         printf 'cmd %s' \"${{0##*/}}\" >> \"$STUB_LOG\"\n\
         for arg in \"$@\"; do printf ' %s' \"$arg\" >> \"$STUB_LOG\"; done\n\
         printf '\\n' >> \"$STUB_LOG\"\n\
         printf 'env DEBIAN_FRONTEND=%s\\n' \"${{DEBIAN_FRONTEND-}}\" >> \"$STUB_LOG\"\n\
         printf 'umask %s\\n' \"$(umask)\" >> \"$STUB_LOG\"\n\
         {body}\n"
    );
    fs::write(&path, script).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
}

fn run_script(
    script: &str,
    bin: &Path,
    args: &[&str],
    log: &Path,
    extra_env: &[(&str, &str)],
) -> Output {
    let path_line = format!("PATH={}", bin.display());
    let script = script.replace("PATH=/usr/sbin:/usr/bin:/sbin:/bin", &path_line);
    assert!(
        script.contains(&path_line),
        "test copy must replace the fixed PATH"
    );
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(script)
        .arg("portalis-install")
        .args(args)
        .env("STUB_LOG", log)
        .stdin(Stdio::null());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    command.output().unwrap()
}

fn log_lines(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn logged_commands(log: &Path) -> Vec<String> {
    log_lines(log)
        .into_iter()
        .filter_map(|line| line.strip_prefix("cmd ").map(str::to_string))
        .collect()
}

#[test]
fn arch_script_installs_from_extra_without_sync_flag() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    write_stub(&bin, "pacman", "printf 'installed\\n'");
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["arch"], &log, &[]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let commands = logged_commands(&log);
    assert_eq!(
        commands,
        ["pacman -S --needed --noconfirm globalprotect-openconnect"]
    );
    assert!(!commands[0]
        .split_whitespace()
        .any(|arg| arg == "-y" || arg == "-Sy" || arg == "-Syu"));
    let umasks: Vec<String> = log_lines(&log)
        .into_iter()
        .filter_map(|line| line.strip_prefix("umask ").map(str::to_string))
        .collect();
    assert!(!umasks.is_empty());
    assert!(umasks.iter().all(|mask| mask.ends_with("022")));
}

#[test]
fn arch_failure_prints_only_the_log_tail() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    write_stub(
        &bin,
        "pacman",
        "printf 'early-line\\n'\ni=1\nwhile [ \"$i\" -le 30 ]; do printf 'late-%s\\n' \"$i\"; i=$((i + 1)); done\nexit 1",
    );
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["arch"], &log, &[]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("early-line"), "{stderr}");
    assert!(stderr.contains("late-30"), "{stderr}");
    assert!(!stderr.contains("late-10"), "{stderr}");
}

#[test]
fn ubuntu_script_adds_ppa_and_installs_noninteractively() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    write_stub(&bin, "apt-get", "");
    write_stub(&bin, "add-apt-repository", "");
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["ubuntu"], &log, &[]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        logged_commands(&log),
        [
            "apt-get update",
            "add-apt-repository -y ppa:yuezk/globalprotect-openconnect",
            "apt-get update",
            "apt-get install -y globalprotect-openconnect",
        ]
    );
    let envs: Vec<String> = log_lines(&log)
        .into_iter()
        .filter_map(|line| line.strip_prefix("env ").map(str::to_string))
        .collect();
    assert!(!envs.is_empty());
    assert!(
        envs.iter()
            .all(|env| env == "DEBIAN_FRONTEND=noninteractive"),
        "{envs:?}"
    );
}

#[test]
fn ubuntu_script_installs_software_properties_common_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    let ready_dir = dir.path().join("ready");
    fs::create_dir(&ready_dir).unwrap();
    write_stub(&ready_dir, "add-apt-repository", "");
    let ready = ready_dir.join("add-apt-repository");
    let apt_body = "if [ \"$1\" = install ] && [ \"$2\" = -y ] && [ \"$3\" = software-properties-common ]; then cp \"$STUB_READY\" \"${0%/*}/add-apt-repository\"; chmod 755 \"${0%/*}/add-apt-repository\"; fi";
    write_stub(&bin, "apt-get", apt_body);
    let output = run_script(
        ROOT_INSTALL_SCRIPT,
        &bin,
        &["ubuntu"],
        &log,
        &[("STUB_READY", ready.to_str().unwrap())],
    );
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        logged_commands(&log),
        [
            "apt-get update",
            "apt-get install -y software-properties-common",
            "add-apt-repository -y ppa:yuezk/globalprotect-openconnect",
            "apt-get update",
            "apt-get install -y globalprotect-openconnect",
        ]
    );
}

#[test]
fn fedora_script_enables_copr_and_installs() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    write_stub(&bin, "dnf", "");
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["fedora"], &log, &[]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        logged_commands(&log),
        [
            "dnf -y copr enable yuezk/globalprotect-openconnect",
            "dnf -y install globalprotect-openconnect",
        ]
    );
}

#[test]
fn script_accepts_only_one_known_method() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let log = dir.path().join("stub.log");
    write_stub(&bin, "pacman", "");
    write_stub(&bin, "apt-get", "");
    write_stub(&bin, "add-apt-repository", "");
    write_stub(&bin, "dnf", "");
    for (args, expected) in [
        (vec![], "Invalid install arguments."),
        (vec!["arch", "extra"], "Invalid install arguments."),
        (vec![""], "Unknown install method."),
        (vec!["debian"], "Unknown install method."),
    ] {
        let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &args, &log, &[]);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
    assert!(log_lines(&log).is_empty(), "no package manager may run");
}

#[test]
fn script_never_returns_pkexec_auth_codes() {
    let dir = tempfile::tempdir().unwrap();
    let bin = make_bin(dir.path());
    let arch_log = dir.path().join("arch.log");
    write_stub(&bin, "pacman", "exit 126");
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["arch"], &arch_log, &[]);
    assert_eq!(output.status.code(), Some(1));

    let ubuntu_log = dir.path().join("ubuntu.log");
    write_stub(&bin, "apt-get", "exit 127");
    write_stub(&bin, "add-apt-repository", "");
    let output = run_script(ROOT_INSTALL_SCRIPT, &bin, &["ubuntu"], &ubuntu_log, &[]);
    assert_eq!(output.status.code(), Some(1));
}
