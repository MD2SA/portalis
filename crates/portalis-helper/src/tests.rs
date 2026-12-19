use super::*;
use portalis_core::config::{ClientOs, ConnectMode, ConnectTarget, ConnectionOptions};
use portalis_core::helper::encode_hex;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let sequence = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "portalis-helper-{}-{sequence}-{label}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.path.join(relative)
    }

    fn mkdir(&self, relative: impl AsRef<Path>) -> PathBuf {
        let path = self.join(relative);
        fs::create_dir_all(&path).expect("create nested test directory");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn valid_request() -> ConnectRequest {
    ConnectRequest {
        target: ConnectTarget {
            mode: ConnectMode::Portal,
            host: "vpn.example.com".to_string(),
            username: "alice".to_string(),
            client_os: ClientOs::Linux,
            options: ConnectionOptions::default(),
        },
        payload_hex: encode_hex(b"cookie-value"),
    }
}

#[test]
fn status_code_remaps_gpclient_126_and_127_to_1() {
    use std::os::unix::process::ExitStatusExt;
    for (raw, expected) in [
        (0, 0),
        (2 << 8, 2),
        (125 << 8, 125),
        (126 << 8, 1),
        (127 << 8, 1),
        (libc::SIGKILL, 128 + libc::SIGKILL),
    ] {
        // `from_raw` expects a wait status: exit codes live in the high byte.

        assert_eq!(status_code(ExitStatus::from_raw(raw)), expected, "{raw}");
    }
}

#[test]
fn gpclient_pre_exec_resets_sighup_to_default() {
    // Child ignores SIGHUP, then runs our reset in pre_exec. If the reset
    // works, the shell dies from SIGHUP instead of printing "survived".
    let mut command = Command::new("sh");
    command.arg("-c").arg("kill -HUP $$; echo survived");
    // SAFETY: the closure only calls async-signal-safe signal(2).
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            reset_sighup_to_default();
            Ok(())
        });
    }
    let output = command.output().expect("spawn child");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("survived"));
    assert_eq!(output.status.signal(), Some(libc::SIGHUP));

    // A child that keeps SIGHUP ignored survives and prints.
    let mut command = Command::new("sh");
    command.arg("-c").arg("kill -HUP $$; echo survived");
    // SAFETY: the closure only calls async-signal-safe signal(2).
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            Ok(())
        });
    }
    let output = command.output().expect("spawn child");
    assert!(String::from_utf8_lossy(&output.stdout).contains("survived"));
}

#[test]
fn parent_death_signal_can_be_cleared() {
    // SAFETY: prctl with PR_SET/GET_PDEATHSIG only touches this process's
    // parent-death signal.
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        let mut current: libc::c_int = -1;
        libc::prctl(libc::PR_GET_PDEATHSIG, &mut current);
        assert_eq!(current, libc::SIGTERM);
        libc::prctl(libc::PR_SET_PDEATHSIG, 0);
        let mut cleared: libc::c_int = -1;
        libc::prctl(libc::PR_GET_PDEATHSIG, &mut cleared);
        assert_eq!(cleared, 0);
    }
}

#[test]
fn resolve_gpclient_rejects_unsafe_predicate_values() {
    assert!(!root_protected(1000, 0o755));
    assert!(!root_protected(0, 0o775));
    assert!(root_protected(0, 0o755));
}

#[test]
fn resolve_gpclient_requires_executable_root_protected_candidate_and_ancestors() {
    let error =
        resolve_gpclient_from(&["/definitely/missing/gpclient", "/etc/passwd"]).unwrap_err();
    assert!(error.contains("not executable"), "{error}");

    let dir = TempDir::new("helper-gpclient-ancestors");
    let open = dir.mkdir("open");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let error = validate_root_ancestors(&open.join("gpclient"), "gpclient").unwrap_err();
    assert!(error.contains("must be owned by root"), "{error}");
}

#[test]
fn disconnect_ownership_decision_and_owner_file_lifecycle() {
    assert!(may_disconnect(None, 1000));
    assert!(may_disconnect(Some(1000), 1000));
    assert!(!may_disconnect(Some(1000), 1001));
    assert!(!may_disconnect(Some(0), 1000));
    assert!(may_disconnect(Some(1000), 0));
    assert!(may_disconnect(Some(0), 0));

    let dir = TempDir::new("helper-owner-file");
    let base = dir.join("run");

    write_owner_at(&base, 1234).unwrap();
    assert_eq!(read_owner_at(&base).unwrap(), Some(1234));
    assert_eq!(
        fs::metadata(&base).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(owner_path(&base))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    let entries: Vec<_> = fs::read_dir(&base)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from(OWNER_FILE_NAME)]);

    write_owner_at(&base, 5678).unwrap();
    assert_eq!(read_owner_at(&base).unwrap(), Some(5678));

    {
        let _owner = OwnerGuard::write(&base, 4321).unwrap();
        assert_eq!(read_owner_at(&base).unwrap(), Some(4321));
    }
    assert_eq!(read_owner_at(&base).unwrap(), None);
    remove_owner_at(&base).unwrap();

    let other = TempDir::new("helper-owner-refuse");
    write_owner_at(other.path(), 1000).unwrap();
    assert_eq!(
        run_with_base(
            &["disconnect".to_string()],
            Cursor::new(Vec::new()),
            1001,
            "bob",
            other.path(),
        ),
        1
    );
}

#[test]
fn connect_lock_rejects_second_holder_until_released() {
    let dir = TempDir::new("helper-connect-lock");
    let base = dir.join("run");
    let first = acquire_connect_lock_at(&base).expect("first lock succeeds");
    assert_eq!(
        fs::metadata(connect_lock_path(&base))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let error = acquire_connect_lock_at(&base).expect_err("second lock must fail");
    assert_eq!(error, "another connection is already running");
    drop(first);
    let _second = acquire_connect_lock_at(&base).expect("lock works after release");
}

#[test]
fn run_rejects_bad_action_without_spawning() {
    let stdin = Cursor::new(Vec::new());
    assert_eq!(run(&["bogus".to_string()], stdin, 1000, "alice"), 2);
    let stdin = Cursor::new(Vec::new());
    assert_eq!(run(&[], stdin, 1000, "alice"), 2);
    let stdin = Cursor::new(Vec::new());
    assert_eq!(
        run(
            &["check".to_string(), "extra".to_string()],
            stdin,
            1000,
            "alice"
        ),
        2
    );
    let stdin = Cursor::new(Vec::new());
    assert_eq!(run(&["check".to_string()], stdin, 1000, "alice"), 0);
}

#[test]
fn run_rejects_oversized_json_without_spawning() {
    let dir = TempDir::new("helper-oversized-json");
    let mut line = vec![b' '; MAX_REQUEST_LINE_BYTES + 1];
    line.push(b'\n');
    let stdin = Cursor::new(line);
    assert_ne!(
        run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
        0
    );
}

#[test]
fn run_rejects_invalid_json_and_invalid_request_without_spawning() {
    let dir = TempDir::new("helper-invalid-json");
    let stdin = Cursor::new(b"{not json\n".to_vec());
    assert_ne!(
        run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
        0
    );

    let mut req = valid_request();
    req.target.host = "-bad.example.com".to_string();
    let json = serde_json::to_vec(&req).unwrap();
    let mut line = json;
    line.push(b'\n');
    let stdin = Cursor::new(line);
    assert_ne!(
        run_with_base(&["connect".to_string()], stdin, 1000, "alice", dir.path()),
        0
    );
}

#[test]
fn request_line_reader_splits_lines_preserving_following_commands() {
    let data = b"{\"a\":1}\nstop\n";
    let mut reader = Cursor::new(&data[..]);
    let first = read_request_line(&mut reader).unwrap();
    assert_eq!(first, b"{\"a\":1}");
    let second = read_control_line(&mut reader).unwrap().unwrap();
    assert_eq!(second, b"stop");
    assert!(read_control_line(&mut reader).unwrap().is_none());
}
