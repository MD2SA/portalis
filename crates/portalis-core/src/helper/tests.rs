use super::*;
use crate::backend::gpclient::gpclient_connect_args_for;
use crate::config::{ClientOs, ConnectMode, ConnectionOptions};
use crate::platform::linux::test_support::TempDir;
use std::sync::Arc;

fn sample_target() -> ConnectTarget {
    ConnectTarget {
        mode: ConnectMode::Portal,
        host: "vpn.example.com".to_string(),
        username: "alice".to_string(),
        client_os: ClientOs::Linux,
        options: ConnectionOptions::default(),
    }
}

fn request(target: ConnectTarget, payload: &[u8]) -> ConnectRequest {
    ConnectRequest {
        target,
        payload_hex: encode_hex(payload),
    }
}

fn valid_request() -> ConnectRequest {
    request(sample_target(), b"cookie-value")
}

fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

#[test]
fn hex_round_trips_and_rejects_bad_input() {
    for bytes in [
        &b""[..],
        &b"\x00"[..],
        &b"hello world"[..],
        &[0xff, 0x00, 0x7f, 0x80][..],
    ] {
        let encoded = encode_hex(bytes);
        assert_eq!(decode_hex(&encoded).unwrap(), bytes);
    }
    assert_eq!(encode_hex(&[0x0a, 0xff]), "0aff");
    assert_eq!(decode_hex("0AFF").unwrap(), vec![0x0a, 0xff]);
    assert!(decode_hex("abc").is_err());
    assert!(decode_hex("zz").is_err());
    assert!(decode_hex("0g").is_err());
    assert!(decode_hex(" 0a").is_err());
}

#[test]
fn debug_redacts_payload() {
    let req = request(sample_target(), b"super-secret-cookie");
    let debug = format!("{req:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains(&req.payload_hex));
    assert!(!debug.contains("super-secret-cookie"));
}

#[test]
fn ownership_predicates_enforce_root_and_invoking_uid() {
    assert!(root_protected(0, 0o755));
    assert!(root_protected(0, 0o700));
    assert!(!root_protected(0, 0o775));
    assert!(!root_protected(0, 0o757));
    assert!(!root_protected(1000, 0o755));
    assert!(owner_allowed(1000, 0o600, 1000, true));
    assert!(owner_allowed(1000, 0o600, 1000, false));
    assert!(owner_allowed(0, 0o644, 1000, true));
    assert!(owner_allowed(0, 0o604, 1000, true));
    assert!(!owner_allowed(0, 0o600, 1000, true));
    assert!(!owner_allowed(0, 0o640, 1000, true));
    assert!(!owner_allowed(0, 0o644, 1000, false));
    assert!(!owner_allowed(1001, 0o644, 1000, true));
}

#[test]
fn accepts_valid_request_with_owned_files() {
    let dir = TempDir::new("helper-valid");
    let cert = dir.write_file("client.pem", b"cert", 0o600);
    let key = dir.write_file("client.key", b"key", 0o600);
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let uid = current_uid();
    let mut req = valid_request();
    req.target.options.certificate = cert.display().to_string();
    req.target.options.ssl_key = key.display().to_string();
    req.target.options.hip = true;
    req.target.options.hip_script = hip.display().to_string();
    assert!(validate_request(&req, uid).is_ok());
}

#[test]
fn rejects_invalid_options() {
    let mut req = valid_request();
    req.target.options.mtu = Some(0);
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.options.certificate = "/definitely/missing/portalis-cert.pem".to_string();
    assert!(validate_request(&req, current_uid()).is_err());
}

#[test]
fn rejects_bad_host_and_username() {
    let mut req = valid_request();
    req.target.host.clear();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.host = "-oops.example.com".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.host = "vpn.example.com extra".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.host = "vpn.example.com\n".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.username = "-alice".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.username = "al ice".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.username = "alice\x07".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.target.username.clear();
    assert!(validate_request(&req, current_uid()).is_ok());
}

#[test]
fn rejects_user_owned_vpnc_script() {
    let dir = TempDir::new("helper-vpnc");
    let script = dir.write_file("vpnc.sh", b"#!/bin/sh\n", 0o755);
    let mut req = valid_request();
    req.target.options.vpnc_script = script.display().to_string();
    let error = validate_request(&req, current_uid()).unwrap_err();
    assert_eq!(error, "vpnc_script: file is missing or not allowed");
}

#[test]
fn rejects_non_vpnc_scripts_even_when_root_owned() {
    for script in ["/bin/sh", "/bin/bash", "/usr/bin/python3"] {
        if !Path::new(script).exists() {
            continue;
        }
        let mut req = valid_request();
        req.target.options.vpnc_script = script.to_string();
        let error = validate_request(&req, current_uid()).unwrap_err();
        assert_eq!(
            error, "vpnc_script: file is missing or not allowed",
            "{script}"
        );
    }
}

#[test]
fn default_vpnc_script_uses_first_candidate_that_validates() {
    let seen = std::cell::RefCell::new(Vec::new());
    let selected = select_default_vpnc_script(&["/first", "/second", "/third"], |candidate| {
        seen.borrow_mut().push(candidate.to_string());
        match candidate {
            "/first" => Err("missing".to_string()),
            "/second" => Ok(PathBuf::from("/canonical/second")),
            _ => panic!("must stop at the first valid script"),
        }
    });
    assert_eq!(selected, Some(PathBuf::from("/canonical/second")));
    assert_eq!(*seen.borrow(), vec!["/first", "/second"]);

    let none = select_default_vpnc_script(&["/first", "/second"], |_| Err("missing".to_string()));
    assert_eq!(none, None);
}

#[test]
fn default_vpnc_script_is_added_to_argv_only_when_configured_empty() {
    let mut req = valid_request();
    ensure_vpnc_script(&mut req, || {
        Some(PathBuf::from("/usr/libexec/gpclient/vpnc-script"))
    })
    .unwrap();
    let argv = build_argv(&req, "alice");
    assert!(argv.contains(&"--script=/usr/libexec/gpclient/vpnc-script".to_string()));

    let mut req = valid_request();
    req.target.options.vpnc_script = "/etc/vpnc/custom-script".to_string();
    ensure_vpnc_script(&mut req, || {
        panic!("configured script must not be replaced")
    })
    .unwrap();
    assert_eq!(req.target.options.vpnc_script, "/etc/vpnc/custom-script");

    let mut req = valid_request();
    let error = ensure_vpnc_script(&mut req, || None).unwrap_err();
    assert_eq!(error, NO_TRUSTED_VPNC_SCRIPT);
    assert!(req.target.options.vpnc_script.is_empty());
    assert_eq!(error, "No trusted vpnc-script found. Install vpnc-scripts.");
}

#[test]
fn rejects_non_absolute_and_tilde_paths() {
    let dir = TempDir::new("helper-relative");
    let cert = dir.write_file("client.pem", b"cert", 0o600);
    let key = dir.write_file("client.key", b"key", 0o600);
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let uid = current_uid();

    for (field, value) in [
        ("certificate", "~/client.pem"),
        ("certificate", "relative.pem"),
        ("certificate", "~"),
        ("ssl_key", "~/client.key"),
        ("hip_script", "~/hip.sh"),
        ("vpnc_script", "~/vpnc.sh"),
    ] {
        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        req.target.options.ssl_key = key.display().to_string();
        req.target.options.hip = true;
        req.target.options.hip_script = hip.display().to_string();
        let target_field = match field {
            "certificate" => &mut req.target.options.certificate,
            "ssl_key" => &mut req.target.options.ssl_key,
            "hip_script" => &mut req.target.options.hip_script,
            "vpnc_script" => &mut req.target.options.vpnc_script,
            _ => unreachable!(),
        };
        *target_field = value.to_string();
        let error = validate_request(&req, uid).unwrap_err();
        assert!(
            error.starts_with(field) && error.contains("absolute"),
            "{field} {value}: {error}"
        );
    }
}

#[test]
fn file_validation_errors_do_not_leak_existence_or_ownership() {
    let dir = TempDir::new("helper-generic-errors");
    let cert = dir.write_file("client.pem", b"cert", 0o600);
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let uid = current_uid();

    let missing = dir.join("does-not-exist.pem");
    let mut req = valid_request();
    req.target.options.certificate = missing.display().to_string();
    let error = validate_request(&req, uid).unwrap_err();
    assert_eq!(error, "certificate: file is missing or not allowed");
    assert!(!error.contains(&missing.display().to_string()));

    let mut req = valid_request();
    req.target.options.hip = true;
    req.target.options.hip_script = missing.display().to_string();
    let error = validate_request(&req, uid).unwrap_err();
    assert_eq!(error, "hip_script: file is missing or not allowed");

    let mut req = valid_request();
    req.target.options.certificate = cert.display().to_string();
    req.target.options.ssl_key = dir.join("missing.key").display().to_string();
    let error = validate_request(&req, uid).unwrap_err();
    assert_eq!(error, "ssl_key: file is missing or not allowed");

    if uid != 0 {
        let foreign_uid = if uid == u32::MAX { 1 } else { uid + 1 };
        let mut req = valid_request();
        req.target.options.certificate = cert.display().to_string();
        let error = validate_request(&req, foreign_uid).unwrap_err();
        assert_eq!(error, "certificate: file is missing or not allowed");
    }

    let mut req = valid_request();
    req.target.options.certificate = cert.display().to_string();
    req.target.options.hip_script = hip.display().to_string();
    assert!(validate_request(&req, uid).is_ok());
}

#[test]
fn canonical_paths_replace_symlinks_before_building_argv() {
    let dir = TempDir::new("helper-canonical");
    let cert = dir.write_file("client.pem", b"cert", 0o600);
    let key = dir.write_file("client.key", b"key", 0o600);
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let cert_link = dir.join("client-link.pem");
    let key_link = dir.join("client-link.key");
    let hip_link = dir.join("hip-link.sh");
    use std::os::unix::fs::symlink;
    symlink(&cert, &cert_link).unwrap();
    symlink(&key, &key_link).unwrap();
    symlink(&hip, &hip_link).unwrap();

    let mut req = valid_request();
    req.target.options.certificate = cert_link.display().to_string();
    req.target.options.ssl_key = key_link.display().to_string();
    req.target.options.hip = true;
    req.target.options.hip_script = hip_link.display().to_string();
    // Cover the root-only vpnc-script path when the system has one.
    let vpnc_expected = VPNC_SCRIPT_ALLOWLIST
        .iter()
        .find_map(|candidate| validate_vpnc_script(candidate).ok());
    if let Some(expected) = &vpnc_expected {
        let vpnc_link = dir.join("vpnc-link.sh");
        symlink(expected, &vpnc_link).unwrap();
        req.target.options.vpnc_script = vpnc_link.display().to_string();
    }

    let paths = validate_request(&req, current_uid()).expect("request validates");
    apply_canonical_paths(&mut req, &paths);
    let canonical_cert = fs::canonicalize(&cert).unwrap();
    let canonical_key = fs::canonicalize(&key).unwrap();
    let canonical_hip = fs::canonicalize(&hip).unwrap();
    assert_eq!(
        req.target.options.certificate,
        canonical_cert.display().to_string()
    );
    assert_eq!(
        req.target.options.ssl_key,
        canonical_key.display().to_string()
    );
    assert_eq!(
        req.target.options.hip_script,
        canonical_hip.display().to_string()
    );

    let argv = build_argv(&req, "alice");
    assert!(argv.contains(&format!("--certificate={}", canonical_cert.display())));
    assert!(argv.contains(&format!("--sslkey={}", canonical_key.display())));
    assert!(argv.contains(&format!("--hip={}", canonical_hip.display())));
    assert!(!argv
        .iter()
        .any(|arg| arg.contains(&cert_link.display().to_string())));
    if let Some(expected) = &vpnc_expected {
        assert_eq!(
            req.target.options.vpnc_script,
            expected.display().to_string()
        );
        assert!(argv.contains(&format!("--script={}", expected.display())));
    }
}

#[test]
fn rejects_foreign_owned_certificate_key_and_hip() {
    let dir = TempDir::new("helper-owner");
    let cert = dir.write_file("client.pem", b"cert", 0o600);
    let key = dir.write_file("client.key", b"key", 0o600);
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let uid = current_uid();
    if uid == 0 {
        // Root-owned files are always allowed; the predicate covers rejection as root.
        assert!(owner_allowed(uid, 0o644, 1234, true));
        return;
    }
    let foreign_uid = uid.checked_add(1).unwrap_or(1);
    let foreign_uid = if foreign_uid == 0 { 1 } else { foreign_uid };

    let mut req = valid_request();
    req.target.options.certificate = cert.display().to_string();
    assert!(validate_request(&req, foreign_uid).is_err());

    let mut req = valid_request();
    req.target.options.certificate = cert.display().to_string();
    req.target.options.ssl_key = key.display().to_string();
    assert!(validate_request(&req, uid).is_ok());
    assert!(validate_request(&req, foreign_uid).is_err());

    let mut req = valid_request();
    req.target.options.hip = true;
    req.target.options.hip_script = hip.display().to_string();
    assert!(validate_request(&req, uid).is_ok());
    assert!(validate_request(&req, foreign_uid).is_err());
}

#[test]
fn rejects_bad_payloads() {
    let mut req = valid_request();
    req.payload_hex = String::new();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.payload_hex = "not-hex".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let mut req = valid_request();
    req.payload_hex = "abc".to_string();
    assert!(validate_request(&req, current_uid()).is_err());

    let max_payload = vec![b'x'; MAX_PAYLOAD_BYTES];
    let mut req = request(sample_target(), &max_payload);
    assert!(validate_request(&req, current_uid()).is_ok());
    let too_large = vec![b'x'; MAX_PAYLOAD_BYTES + 1];
    req.payload_hex = encode_hex(&too_large);
    assert!(validate_request(&req, current_uid()).is_err());
}

#[test]
fn rejects_multiline_or_nul_payloads() {
    for payload in [&b"pw\nrest"[..], &b"pw\r"[..], &b"a\0b"[..]] {
        let req = request(sample_target(), payload);
        let error = validate_request(&req, current_uid()).unwrap_err();
        assert_eq!(error, "invalid payload", "{payload:?}");
        let error = validate_request_with_payload(&req, current_uid(), payload).unwrap_err();
        assert_eq!(error, "invalid payload", "{payload:?}");
    }
}

#[test]
fn validate_request_with_payload_checks_decoded_bytes() {
    let req = request(sample_target(), b"cookie-value");
    assert!(validate_request_with_payload(&req, current_uid(), b"decoded").is_ok());
    assert_eq!(
        validate_request_with_payload(&req, current_uid(), b"").unwrap_err(),
        "payload must not be empty"
    );
    assert_eq!(
        validate_request_with_payload(&req, current_uid(), &vec![b'x'; MAX_PAYLOAD_BYTES + 1])
            .unwrap_err(),
        "payload is too large"
    );
}

#[test]
fn build_argv_matches_shared_builder() {
    let req = valid_request();
    assert_eq!(
        build_argv(&req, "alice"),
        gpclient_connect_args_for(&req.target, Some("alice".to_string()))
    );

    let dir = TempDir::new("helper-hip-argv");
    let hip = dir.write_file("hip.sh", b"#!/bin/sh\n", 0o755);
    let mut req = valid_request();
    req.target.mode = ConnectMode::Gateway;
    req.target.options.hip = true;
    req.target.options.hip_script = hip.display().to_string();
    let argv = build_argv(&req, "alice");
    assert_eq!(
        argv,
        gpclient_connect_args_for(&req.target, Some("alice".to_string()))
    );
    assert!(argv.contains(&format!("--hip={}", hip.display())));
    assert!(argv.contains(&"--hip-user=alice".to_string()));
}

#[test]
fn helper_available_requires_helper_policy_and_pkexec() {
    use crate::backend::test_support::locator_for;
    use crate::platform::{EnvSnapshot, LinuxToolLocator};

    let dir = TempDir::new("helper-available");
    let helper = dir.write_file("portalis-helper", b"#!/bin/sh\nexit 0\n", 0o755);
    let policy = dir.write_file("policy", b"<policy/>", 0o644);
    let env = EnvSnapshot::new();
    let tools = locator_for(dir.path());

    assert!(!helper_available_at(&env, &tools, &helper, &policy));

    let pkexec = dir.write_script("pkexec", "exit 0");
    // The locator caches misses; rebuild it after adding pkexec.
    let tools = locator_for(dir.path());
    assert!(helper_available_at(&env, &tools, &helper, &policy));
    assert!(find_pkexec(&env, &tools).is_some());

    assert!(!helper_available_at(
        &env,
        &tools,
        &helper,
        &dir.join("missing.policy")
    ));
    assert!(!helper_available_at(
        &env,
        &tools,
        &dir.join("missing-helper"),
        &policy
    ));
    let helper_dir = dir.mkdir("helper-dir");
    assert!(!helper_available_at(&env, &tools, &helper_dir, &policy));

    for forced in ["sudo", "doas", "none", " SUDO "] {
        let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", forced);
        assert!(!helper_available_at(&env, &tools, &helper, &policy));
        assert!(!helper_available_for(&env, &tools));
    }
    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper");
    assert!(helper_available_for(&env, &tools));
    assert!(helper_available_at(
        &env,
        &tools,
        &dir.join("missing-helper"),
        &dir.join("missing.policy")
    ));

    let empty = TempDir::new("helper-available-empty");
    let fallback_tools = LinuxToolLocator::new(EnvSnapshot::new(), Vec::new())
        .with_common_dirs(Vec::<PathBuf>::new());
    let path_env = EnvSnapshot::new().with("PATH", dir.path().to_string_lossy().into_owned());
    assert!(helper_available_at(
        &path_env,
        &fallback_tools,
        &helper,
        &policy
    ));
    assert_eq!(find_pkexec(&path_env, &fallback_tools), Some(pkexec));
    assert!(!helper_available_at(
        &EnvSnapshot::new(),
        &fallback_tools,
        &helper,
        &policy
    ));
    assert!(!helper_available_at(
        &EnvSnapshot::new().with("PATH", empty.path().to_string_lossy().into_owned()),
        &fallback_tools,
        &helper,
        &policy
    ));
}

struct SharedStdin(Arc<std::sync::Mutex<Vec<u8>>>);

impl Write for SharedStdin {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FakeManagedChild {
    stdin: Option<Box<dyn Write + Send>>,
    written: Arc<std::sync::Mutex<Vec<u8>>>,
    stop_wait: Option<Instant>,
}

impl ManagedChild for FakeManagedChild {
    fn pid(&self) -> u32 {
        4242
    }
    fn take_stdin(&mut self) -> Option<Box<dyn Write + Send>> {
        self.stdin.take()
    }
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        None
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        None
    }
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let _ = &self.stop_wait;
        let bytes = self.written.lock().unwrap();
        if bytes.ends_with(b"stop\n") {
            use std::os::unix::process::ExitStatusExt;
            Ok(Some(ExitStatus::from_raw(0)))
        } else {
            Ok(None)
        }
    }
    fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn terminate(&mut self) -> io::Result<Option<ExitStatus>> {
        Ok(None)
    }
    fn is_grouped(&self) -> bool {
        true
    }
}

#[test]
fn helper_child_keeps_stdin_for_initial_request_and_stop() {
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let child = FakeManagedChild {
        stdin: Some(Box::new(SharedStdin(Arc::clone(&written)))),
        written: Arc::clone(&written),
        stop_wait: None,
    };
    let mut child = HelperChild::new(Box::new(child));
    child.write_initial(b"{\"request\":true}\n").unwrap();
    assert!(child.request_stop());
    let status = child.terminate().unwrap().expect("stop exited");
    assert!(status.success());
    assert_eq!(
        written.lock().unwrap().as_slice(),
        b"{\"request\":true}\nstop\n"
    );
}

#[test]
fn helper_stop_control_is_shared_and_only_stops_once() {
    let written = Arc::new(std::sync::Mutex::new(Vec::new()));
    let child = FakeManagedChild {
        stdin: Some(Box::new(SharedStdin(Arc::clone(&written)))),
        written: Arc::clone(&written),
        stop_wait: None,
    };
    let mut child = HelperChild::new(Box::new(child));
    child.write_initial(b"{\"request\":true}\n").unwrap();
    let stop = child.stop_control().expect("helper exposes a stop control");
    assert!(stop.request_stop());
    assert!(!stop.request_stop());
    assert!(!child.request_stop());
    let status = child.terminate().unwrap().expect("stop exited");
    assert!(status.success());
    assert_eq!(
        written.lock().unwrap().as_slice(),
        b"{\"request\":true}\nstop\n"
    );
}
