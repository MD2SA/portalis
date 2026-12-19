use super::*;
use crate::platform::linux::command::LinuxCommandRunner;
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::linux::tools::LinuxToolLocator;
use crate::platform::{SpawnStdio, ToolSource};
use std::ffi::OsStr;
use std::fs;

fn locator(path_dir: &Path) -> LinuxToolLocator {
    LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.to_path_buf()])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
}

fn unused_runner() -> Arc<FakeRunner> {
    FakeRunner::new(|_| {
        Err(CommandError::Spawn {
            program: PathBuf::from("unused"),
            raw_os_error: None,
            detail: "unused".to_string(),
        })
    })
}

#[test]
fn selects_sudo_then_doas_then_none_with_override() {
    let bin = TempDir::new("privilege-select");
    let runner: Arc<dyn CommandRunner> = unused_runner();

    let doas_path = write_fake_executable(bin.path(), "doas");
    let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::Doas);
    assert_eq!(broker.executable(), Some(doas_path.as_path()));
    assert!(!broker.supports_password_auth());
    assert!(!broker.probe_ready(Path::new("/bin/true"), &[]));

    let sudo_path = write_fake_executable(bin.path(), "sudo");
    let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::Sudo);
    assert_eq!(broker.executable(), Some(sudo_path.as_path()));
    assert!(broker.supports_password_auth());

    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "doas");
    let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::Doas);

    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "none");
    let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::None);
    assert_eq!(broker.executable(), None);
    assert!(!broker.supports_password_auth());

    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "bogus");
    let broker = detect_privilege_broker(&env, &locator(bin.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::Sudo);

    let empty = TempDir::new("privilege-select-empty");
    write_fake_executable(empty.path(), "doas");
    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo");
    let broker = detect_privilege_broker(&env, &locator(empty.path()), runner.clone());
    assert_eq!(broker.kind(), PrivilegeKind::None);
    let error = broker
        .run_privileged(Duration::from_secs(1), Path::new("/bin/true"), &[])
        .unwrap_err();
    assert!(matches!(error, PrivilegeError::Unsupported { .. }));
    assert!(error.message().contains("sudo"));
}

#[test]
fn no_helper_returns_unavailable_guidance() {
    let bin = TempDir::new("privilege-none");
    let runner: Arc<dyn CommandRunner> = unused_runner();
    let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator(bin.path()), runner);
    assert_eq!(broker.kind(), PrivilegeKind::None);
    assert!(broker.executable().is_none());
    assert!(!broker.supports_password_auth());
    let error = broker
        .authenticate(b"secret")
        .expect_err("no broker should reject authentication");
    assert!(matches!(error, PrivilegeError::Unsupported { .. }));
    assert!(error.message().contains("sudo"));
    assert!(error.message().contains("doas"));
    assert!(!error.message().contains("secret"));
    let prepared = broker
        .prepare_command(Path::new("/bin/true"), &[])
        .unwrap_err();
    assert!(matches!(prepared, PrivilegeError::Unsupported { .. }));
    assert_eq!(
        broker
            .classify_failure(&fake_output(1, "", "boom"))
            .message(),
        error.message()
    );
    assert_eq!(
        broker.describe(Path::new("/usr/bin/gpclient"), &["disconnect".to_string()]),
        "/usr/bin/gpclient disconnect"
    );
}

#[test]
fn sudo_authenticate_passes_password_on_stdin_and_checks_flags() {
    let runner = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let broker = SudoPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/sudo"));
    broker.authenticate(b"secret").expect("auth ok");

    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    let spec = &calls[0];
    assert_eq!(spec.program, PathBuf::from("/usr/bin/sudo"));
    assert_eq!(
        spec.args,
        vec![
            OsString::from("-S"),
            OsString::from("-p"),
            OsString::from(""),
            OsString::from("-v"),
        ]
    );
    assert_eq!(spec.stdin, StdioConfig::Piped);
    assert_eq!(spec.input, b"secret\n");
    assert_eq!(spec.timeout, Duration::from_secs(60));
    assert_eq!(
        spec.env.get(OsStr::new("LC_ALL")),
        Some(&OsString::from("C"))
    );
    // Debug output must not leak the password bytes.
    assert!(!format!("{spec:?}").contains("secret"));
}

#[test]
fn sudo_authenticate_reports_failed_and_timeout() {
    let runner = FakeRunner::new(|_| Ok(fake_output(1, "", "Sorry, try again.")));
    let broker = SudoPrivilegeBroker::new(runner, PathBuf::from("/usr/bin/sudo"));
    let error = broker.authenticate(b"wrong").unwrap_err();
    match error {
        PrivilegeError::Failed { message, exit_code } => {
            assert!(message.contains("Sorry, try again."));
            assert_eq!(exit_code, Some(1));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let empty_stderr = FakeRunner::new(|_| Ok(fake_output(1, "", "")));
    let broker = SudoPrivilegeBroker::new(empty_stderr, PathBuf::from("/usr/bin/sudo"));
    assert_eq!(
        broker.authenticate(b"wrong").unwrap_err().message(),
        "sudo authentication failed"
    );

    let timeout = FakeRunner::new(|spec| {
        Err(CommandError::Timeout {
            program: spec.program.clone(),
            timeout: spec.timeout,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let broker = SudoPrivilegeBroker::new(timeout, PathBuf::from("/usr/bin/sudo"));
    let error = broker.authenticate(b"pw").unwrap_err();
    assert!(matches!(error, PrivilegeError::Timeout { .. }));
    assert_eq!(error.message(), "sudo authentication timed out after 60s");
}

#[test]
fn sudo_run_privileged_requires_absolute_program_and_uses_n() {
    let runner = FakeRunner::new(|_| Ok(fake_output(0, "ok", "")));
    let broker = SudoPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/sudo"));

    let relative = broker
        .run_privileged(
            Duration::from_secs(5),
            Path::new("gpclient"),
            &["disconnect".to_string()],
        )
        .unwrap_err();
    assert!(matches!(relative, PrivilegeError::InvalidCommand { .. }));
    assert!(runner.calls().is_empty());

    let output = broker
        .run_privileged(
            Duration::from_secs(5),
            Path::new("/opt/vendor/gpclient"),
            &["disconnect".to_string()],
        )
        .expect("successful elevated run");
    assert_eq!(output.stdout_lossy(), "ok");
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    let spec = &calls[0];
    assert_eq!(spec.program, PathBuf::from("/usr/bin/sudo"));
    assert_eq!(
        spec.args,
        vec![
            OsString::from("-n"),
            OsString::from("/opt/vendor/gpclient"),
            OsString::from("disconnect"),
        ]
    );
    assert_eq!(spec.timeout, Duration::from_secs(5));
    assert_eq!(
        spec.env.get(OsStr::new("LC_ALL")),
        Some(&OsString::from("C"))
    );
    assert_eq!(
        broker.describe(
            Path::new("/opt/vendor/gpclient"),
            &["disconnect".to_string()]
        ),
        "/usr/bin/sudo -n /opt/vendor/gpclient disconnect"
    );
}

#[test]
fn sudo_classifies_password_required_and_other_failures() {
    let runner = FakeRunner::new(|_| Ok(fake_output(1, "", "sudo: a password is required\n")));
    let broker = SudoPrivilegeBroker::new(runner, PathBuf::from("/usr/bin/sudo"));
    let error = broker
        .run_privileged(Duration::from_secs(5), Path::new("/bin/true"), &[])
        .unwrap_err();
    match error {
        PrivilegeError::CredentialsRequired { message } => {
            assert!(message.contains("password is required"))
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let failed = broker.classify_failure(&fake_output(1, "", "policy denied"));
    match failed {
        PrivilegeError::Failed { message, exit_code } => {
            assert_eq!(message, "policy denied");
            assert_eq!(exit_code, Some(1));
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let empty = broker.classify_failure(&fake_output(2, "", ""));
    assert!(matches!(empty, PrivilegeError::Failed { .. }));
    assert!(empty.message().contains("2"));

    let combined = broker.classify_failure(&fake_output(
        1,
        "cmd stdout\n",
        "\x1b[31msudo: a password is required\x1b[0m\n",
    ));
    assert!(matches!(
        combined,
        PrivilegeError::CredentialsRequired { .. }
    ));
}

#[test]
fn doas_is_noninteractive_only_and_does_not_pretend_password_support() {
    let runner = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let broker = DoasPrivilegeBroker::new(runner.clone(), PathBuf::from("/usr/bin/doas"));
    assert_eq!(broker.kind(), PrivilegeKind::Doas);
    assert!(!broker.supports_password_auth());
    let error = broker.authenticate(b"secret").unwrap_err();
    assert!(matches!(error, PrivilegeError::Unsupported { .. }));
    assert!(!error.message().contains("secret"));

    broker
        .run_privileged(
            Duration::from_secs(7),
            Path::new("/usr/bin/gpclient"),
            &["connect".to_string()],
        )
        .expect("doas run succeeds");
    let calls = runner.calls();
    assert_eq!(
        calls[0].args,
        vec![
            OsString::from("-n"),
            OsString::from("/usr/bin/gpclient"),
            OsString::from("connect"),
        ]
    );
    assert_eq!(calls[0].timeout, Duration::from_secs(7));
    assert_eq!(
        broker.describe(Path::new("/usr/bin/gpclient"), &["connect".to_string()]),
        "/usr/bin/doas -n /usr/bin/gpclient connect"
    );

    let failure = broker.classify_failure(&fake_output(1, "", "doas: Authentication failed"));
    assert!(matches!(
        failure,
        PrivilegeError::CredentialsRequired { .. }
    ));
    let failed = broker.classify_failure(&fake_output(1, "", "doas: not allowed"));
    assert!(matches!(failed, PrivilegeError::Failed { .. }));
}

#[test]
fn spawn_privileged_builds_elevated_spec_and_uses_real_runner() {
    let fake = FakeRunner::new(|_| Ok(fake_output(0, "", "")));
    let broker = SudoPrivilegeBroker::new(fake.clone(), PathBuf::from("/usr/bin/sudo"));
    let result = broker.spawn_privileged(
        Path::new("/usr/bin/gpclient"),
        &["connect".to_string()],
        SpawnOptions::new().process_group(true),
    );
    assert!(matches!(result, Err(PrivilegeError::Io { .. })));
    let spawn_calls = fake.spawn_calls();
    assert_eq!(spawn_calls.len(), 1);
    assert_eq!(spawn_calls[0].0, PathBuf::from("/usr/bin/sudo"));
    assert_eq!(
        spawn_calls[0].1,
        vec![
            OsString::from("-n"),
            OsString::from("/usr/bin/gpclient"),
            OsString::from("connect"),
        ]
    );

    // Real runner + fake sudo script to verify stdin, log redirection and
    // process group setup end-to-end.
    let dir = TempDir::new("privilege-spawn");
    let fake_sudo = dir.write_script(
        "sudo",
        "if [ \"$1\" = \"-n\" ]; then shift; fi\nexec \"$@\"",
    );
    let log_path = dir.join("gpclient.log");
    let log = fs::File::create(&log_path).unwrap();
    let runner: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let broker = SudoPrivilegeBroker::new(runner, fake_sudo);
    let mut options = SpawnOptions::new()
        .process_group(true)
        .stdin(SpawnStdio::Piped)
        .stdout(SpawnStdio::File(log));
    options.stderr = SpawnStdio::Null;
    let mut child = broker
        .spawn_privileged(
            Path::new("/bin/sh"),
            &[
                "-c".to_string(),
                "IFS= read -r line; printf 'got:%s' \"$line\"".to_string(),
            ],
            options,
        )
        .expect("spawn privileged child");
    let pid = child.pid();
    assert!(child.is_grouped());
    // SAFETY: getpgid takes a pid and has no side effects.
    let group = unsafe { libc::getpgid(pid as libc::pid_t) };
    assert_eq!(group, pid as libc::pid_t);
    child.write_stdin(b"cookie\n").expect("write cookie");
    assert!(child.wait().expect("wait child").success());
    let text = fs::read_to_string(&log_path).unwrap();
    assert_eq!(text, "got:cookie");
}

#[test]
fn selection_uses_resolved_source_paths() {
    let bin = TempDir::new("privilege-source");
    let sudo_path = write_fake_executable(bin.path(), "sudo");
    let locator = locator(bin.path());
    let resolved = locator.resolve(ToolId::Sudo).unwrap();
    assert_eq!(resolved.source, ToolSource::Path);
    let runner: Arc<dyn CommandRunner> = unused_runner();
    let broker = detect_privilege_broker(&EnvSnapshot::new(), &locator, runner);
    assert_eq!(broker.executable(), Some(sudo_path.as_path()));
}
