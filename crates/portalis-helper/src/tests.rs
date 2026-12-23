use super::*;
use portalis_core::config::{ClientOs, ConnectMode, ConnectTarget, ConnectionOptions};
use portalis_core::helper::encode_hex;
use std::fs;
use std::io::{self, Cursor, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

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
    let mut command = Command::new("sh");
    command.arg("-c").arg("kill -HUP $$; echo survived");
    // SAFETY: the closure only calls async-signal-safe signal(2).
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            reset_signals_to_default();
            Ok(())
        });
    }
    let output = command.output().expect("spawn child");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("survived"));
    assert_eq!(output.status.signal(), Some(libc::SIGHUP));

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
fn child_pre_exec_resets_signals_and_unblocks_mask() {
    let mut command = Command::new("sh");
    command.arg("-c").arg("kill -TERM $$; echo survived");
    // SAFETY: the closure only calls async-signal-safe signal and sigprocmask calls.
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
            let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
            libc::sigemptyset(set.as_mut_ptr());
            libc::sigaddset(set.as_mut_ptr(), libc::SIGTERM);
            libc::sigprocmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut());
            reset_signals_to_default();
            unblock_all_signals();
            Ok(())
        });
    }
    let status = command.status().expect("spawn child");
    assert_eq!(status.signal(), Some(libc::SIGTERM));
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
    assert!(may_disconnect(1000, 1000));
    assert!(!may_disconnect(1000, 1001));
    assert!(!may_disconnect(0, 1000));
    assert!(may_disconnect(1000, 0));
    assert!(may_disconnect(0, 0));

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

    let empty = TempDir::new("helper-disconnect-empty");
    let missing = TempDir::new("helper-disconnect-missing").join("run");
    for base in [empty.path(), missing.as_path()] {
        assert_eq!(
            run_with_base(
                &["disconnect".to_string()],
                Cursor::new(Vec::new()),
                1001,
                "bob",
                base,
            ),
            0
        );
    }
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
    let mut retries = 0;
    loop {
        // Another test may have forked before its exec closed the inherited CLOEXEC lock descriptor.
        match acquire_connect_lock_at(&base) {
            Ok(_second) => break,
            Err(error) => {
                assert_eq!(error, "another connection is already running");
                retries += 1;
                assert!(retries < 200, "lock was not released after close");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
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

#[test]
fn run_dir_rejects_symlinks_wrong_owner_and_group_write() {
    let dir = TempDir::new("helper-run-dir");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    assert_eq!(
        fs::metadata(&base).unwrap().permissions().mode() & 0o777,
        0o755
    );
    drop(run);

    assert!(RunDir::open(&base, current_euid().wrapping_add(1), true).is_err());

    let writable = dir.mkdir("writable");
    fs::set_permissions(&writable, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(RunDir::open(&writable, current_euid(), true).is_err());

    let target = dir.mkdir("target");
    let link = dir.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(RunDir::open(&link, current_euid(), true).is_err());
}

#[test]
fn owner_and_lock_paths_reject_symlinks() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("helper-symlink-files");
    let base = dir.join("run");
    RunDir::open(&base, current_euid(), true).unwrap();

    let outside = dir.join("outside-owner");
    fs::write(&outside, b"1234").unwrap();
    let owner_link = owner_path(&base);
    symlink(&outside, &owner_link).unwrap();
    assert!(read_owner_at(&base).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "1234");

    write_owner_at(&base, 42).unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "1234");
    assert_eq!(read_owner_at(&base).unwrap(), Some(42));

    let outside_lock = dir.join("outside-lock");
    fs::write(&outside_lock, b"").unwrap();
    symlink(&outside_lock, connect_lock_path(&base)).unwrap();
    assert!(acquire_connect_lock_at(&base).is_err());
    assert!(fs::metadata(&outside_lock).unwrap().len() == 0);
}

#[test]
fn owner_file_is_written_before_spawn_and_removed_on_spawn_failure() {
    let dir = TempDir::new("helper-owner-spawn");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    let code = spawn_connect(
        Path::new("/definitely/missing/gpclient"),
        &["connect".to_string()],
        b"cookie".to_vec(),
        false,
        Cursor::new(Vec::new()),
        current_euid(),
        &run,
    );
    assert_eq!(code, 1);
    assert_eq!(read_owner_at(&base).unwrap(), None);

    let marker = dir.join("marker");
    let open = Arc::new(AtomicBool::new(false));
    let script = format!(
        "IFS= read -r line\n[ -f '{}' ] || exit 3\ntouch '{}'\nexit 0",
        owner_path(&base).display(),
        marker.display()
    );
    let code = spawn_connect(
        Path::new("/bin/sh"),
        &["-c".to_string(), script],
        b"cookie".to_vec(),
        false,
        GateReader {
            open: Arc::clone(&open),
        },
        current_euid(),
        &run,
    );
    open.store(true, Ordering::SeqCst);
    assert_eq!(code, 0);
    assert!(marker.exists());
    assert_eq!(read_owner_at(&base).unwrap(), None);
}

struct GateReader {
    open: Arc<AtomicBool>,
}

impl Read for GateReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl BufRead for GateReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while !self.open.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(&[])
    }

    fn consume(&mut self, _amount: usize) {}
}

fn other_uid(uid: u32) -> u32 {
    if uid == u32::MAX {
        1
    } else {
        uid + 1
    }
}

#[test]
fn stages_credentials_into_run_dir_and_removes_them_on_drop() {
    let dir = TempDir::new("helper-stage");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    let cert = dir.join("client.pem");
    let key = dir.join("client.key");
    fs::write(&cert, b"CERTDATA").unwrap();
    fs::write(&key, b"KEYDATA").unwrap();
    fs::set_permissions(&cert, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();

    let mut staged = StagedFiles::new(&run).unwrap();
    let staged_cert = staged
        .stage_credential(&cert, "certificate", current_euid(), true)
        .unwrap();
    let staged_key = staged
        .stage_credential(&key, "ssl_key", current_euid(), true)
        .unwrap();
    assert!(staged_cert.parent().is_some_and(|parent| parent == base));
    assert!(staged_key.parent().is_some_and(|parent| parent == base));
    assert_ne!(staged_cert, staged_key);
    assert!(!staged_cert.ends_with("client.pem"));
    assert!(staged_cert
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with(".pem"));
    assert!(staged_key
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with(".key"));
    assert_eq!(fs::read(&staged_cert).unwrap(), b"CERTDATA");
    assert_eq!(fs::read(&staged_key).unwrap(), b"KEYDATA");
    assert_eq!(
        fs::metadata(&staged_cert).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&staged_key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(staged);
    assert!(!staged_cert.exists());
    assert!(!staged_key.exists());
}

#[test]
fn staged_credentials_reject_missing_symlink_foreign_fifo_and_oversized_sources() {
    let dir = TempDir::new("helper-stage-reject");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    let mut staged = StagedFiles::new(&run).unwrap();
    let expected = "certificate: file is missing or not allowed";

    let missing = dir.join("missing.pem");
    assert_eq!(
        staged
            .stage_credential(&missing, "certificate", current_euid(), true)
            .unwrap_err(),
        expected
    );

    let cert = dir.join("client.pem");
    fs::write(&cert, b"CERTDATA").unwrap();
    let link = dir.join("client-link.pem");
    std::os::unix::fs::symlink(&cert, &link).unwrap();
    assert_eq!(
        staged
            .stage_credential(&link, "certificate", current_euid(), true)
            .unwrap_err(),
        expected
    );
    assert_eq!(
        staged
            .stage_credential(&cert, "certificate", other_uid(current_euid()), true)
            .unwrap_err(),
        expected
    );

    let fifo = dir.join("client-fifo.pem");
    let fifo_c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a valid NUL-terminated C string in a writable temp directory.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    assert_eq!(
        staged
            .stage_credential(&fifo, "certificate", current_euid(), true)
            .unwrap_err(),
        expected
    );

    let big = dir.join("big.pem");
    fs::write(&big, vec![b'x'; MAX_CREDENTIAL_BYTES + 1]).unwrap();
    assert_eq!(
        staged
            .stage_credential(&big, "certificate", current_euid(), true)
            .unwrap_err(),
        expected
    );
    assert!(staged.names.is_empty());
}

#[test]
fn hip_script_verification_requires_invoking_user_regular_file() {
    let dir = TempDir::new("helper-hip-verify");
    let hip = dir.join("hip.sh");
    fs::write(&hip, b"#!/bin/sh\n").unwrap();
    assert!(verify_hip_script(&hip, current_euid()).is_ok());
    assert_eq!(
        verify_hip_script(&hip, other_uid(current_euid())).unwrap_err(),
        "hip_script: file is missing or not allowed"
    );

    let link = dir.join("hip-link.sh");
    std::os::unix::fs::symlink(&hip, &link).unwrap();
    assert!(verify_hip_script(&link, current_euid()).is_err());

    let fifo = dir.join("hip-fifo.sh");
    let fifo_c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a valid NUL-terminated C string in a writable temp directory.
    assert_eq!(unsafe { libc::mkfifo(fifo_c.as_ptr(), 0o600) }, 0);
    assert!(verify_hip_script(&fifo, current_euid()).is_err());
}

#[test]
fn cleanup_removes_stale_helper_files_and_keeps_other_entries() {
    let dir = TempDir::new("helper-cleanup");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    let staged = base.join(".portalis-credential-stale.pem");
    let owner_temp = base.join(".portalis-owner-stale");
    let keep = base.join("keep");
    fs::write(&staged, b"secret").unwrap();
    fs::write(&owner_temp, b"1").unwrap();
    fs::write(&keep, b"keep").unwrap();

    run.cleanup_stale().unwrap();
    assert!(!staged.exists());
    assert!(!owner_temp.exists());
    assert!(keep.exists());
}

#[test]
fn request_line_reader_accepts_max_length_and_rejects_one_more_byte() {
    let max = vec![b'a'; MAX_REQUEST_LINE_BYTES];
    let mut reader = Cursor::new(max);
    assert_eq!(
        read_request_line(&mut reader).unwrap().len(),
        MAX_REQUEST_LINE_BYTES
    );

    let mut too_long = vec![b'a'; MAX_REQUEST_LINE_BYTES + 1];
    too_long.push(b'\n');
    let mut reader = Cursor::new(too_long);
    assert_eq!(
        read_request_line(&mut reader).unwrap_err(),
        "request line is too long"
    );
}

#[test]
fn spawn_connect_writes_password_line_to_child_stdin() {
    let dir = TempDir::new("helper-spawn-password-line");
    let base = dir.join("run");
    let run = RunDir::open(&base, current_euid(), true).unwrap();
    let marker = dir.join("stdin");
    let script = format!("cat > '{}'", marker.display());
    let open = Arc::new(AtomicBool::new(false));
    let code = spawn_connect(
        Path::new("/bin/sh"),
        &["-c".to_string(), script],
        b"secret".to_vec(),
        true,
        GateReader {
            open: Arc::clone(&open),
        },
        current_euid(),
        &run,
    );
    open.store(true, Ordering::SeqCst);
    assert_eq!(code, 0);
    assert_eq!(fs::read(&marker).unwrap(), b"secret\n");
}
