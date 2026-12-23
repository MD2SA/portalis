use super::*;

#[test]
fn parses_tun_addresses_fallback_helper() {
    assert_eq!(
        parse_tun_ip("tun0             UP             10.8.0.2/24\n").as_deref(),
        Some("10.8.0.2")
    );
    assert_eq!(
        parse_tun_ip("eth0 UP 192.168.1.20/24\nwg0 UNKNOWN 10.9.0.1/24\ntun12 UP 172.16.0.5/16\n")
            .as_deref(),
        Some("172.16.0.5")
    );
    assert_eq!(
        parse_tun_ip("lo UNKNOWN 127.0.0.1/8\nwg0 UNKNOWN 10.9.0.1/24\n"),
        None
    );
    assert_eq!(parse_tun_ip("tunnel0 UP 10.8.0.2/24\n"), None);
}

#[test]
fn stale_lock_with_dead_pid_probes_disconnected() {
    let dir = TempDir::new("gpclient-stale-lock");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Disconnected");
    assert!(snapshot.details.ip.is_empty());
    assert!(snapshot.error.is_none());
    assert!(snapshot.tunnel_process.is_none());
}

#[test]
fn snapshot_requires_verified_process_before_using_tun_ip() {
    let dir = TempDir::new("gpclient-snapshot-verified");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(
        4242,
        98765,
        &["/usr/bin/gpclient", "connect", "--cookie-on-stdin", "vpn"],
    );
    let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connected");
    assert_eq!(snapshot.details.ip, "10.8.0.2");
    assert_eq!(snapshot.details.protocol, "SSL");
    assert!(snapshot.error.is_none());
    assert_eq!(
        snapshot.tunnel_process,
        Some(ProcessIdentity {
            pid: 4242,
            start_ticks: 98765
        })
    );
}

#[test]
fn snapshot_ignores_unrelated_tun_ip_when_the_lock_pid_is_reused() {
    let dir = TempDir::new("gpclient-snapshot-reused");
    let lock = lock_file(&dir, "gpclient.lock", std::process::id());
    let processes = FakeProcessInspector::new(1000).with_process(
        fake_process(
            std::process::id(),
            "unrelated",
            1000,
            ProcessState::Sleeping,
            &["unrelated"],
        ),
        1,
    );
    let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Disconnected");
    assert!(snapshot.details.ip.is_empty());
    assert!(snapshot.error.is_none());
    assert!(snapshot.tunnel_process.is_none());
}

#[test]
fn snapshot_surfaces_tunnel_address_probe_failure_instead_of_guessing() {
    let dir = TempDir::new("gpclient-snapshot-ip-error");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(4242, 7, &["gpclient", "connect"]);
    let network = FakeNetworkProbe::from_result(Err(NetworkError::Io {
        operation: "getifaddrs",
        raw_os_error: Some(libc::EIO),
        detail: "timed out".to_string(),
    }));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Unknown");
    assert!(snapshot.error.as_ref().is_some_and(|error| error
        .technical_text()
        .contains("tunnel address probe failed")
        && error.technical_text().contains("getifaddrs")
        && error.technical_text().contains("timed out")));
    assert!(snapshot.details.ip.is_empty());
}

#[test]
fn snapshot_surfaces_process_probe_failure_when_lock_is_missing() {
    let dir = TempDir::new("gpclient-snapshot-proc-error");
    let missing_lock = dir.join("missing.lock");
    let processes = FakeProcessInspector::new(1000).with_scan_error(ProcessError::Io {
        pid: None,
        path: PathBuf::from("/proc"),
        detail: "timed out".to_string(),
    });
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![missing_lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Unknown");
    assert!(snapshot.error.as_ref().is_some_and(|error| error
        .technical_text()
        .contains("process inspection failed")
        && error.technical_text().contains("timed out")));
}

#[test]
fn snapshot_without_process_or_tun_is_disconnected() {
    let dir = TempDir::new("gpclient-snapshot-none");
    let missing_lock = dir.join("missing.lock");
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![missing_lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Disconnected");
    assert!(snapshot.details.ip.is_empty());
    assert!(snapshot.error.is_none());
}

#[test]
fn snapshot_ignores_launch_gui_and_accepts_background_worker_connect() {
    let dir = TempDir::new("gpclient-snapshot-subcommands");
    let launch_lock = dir.join("launch.lock");
    let launch_processes = verified_inspector(5001, 1, &["/usr/bin/gpclient", "launch-gui"]);
    let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 2));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(launch_processes),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![launch_lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Disconnected");
    assert!(snapshot.details.ip.is_empty());
    assert!(snapshot.error.is_none());
    assert!(snapshot.tunnel_process.is_none());

    let bg_lock = dir.join("bg.lock");
    let bg_processes = verified_inspector(
        5002,
        2,
        &[
            "/usr/bin/gpclient",
            "--background-worker-fd",
            "3",
            "connect",
            "--background",
            "vpn.example.com",
        ],
    );
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(bg_processes),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![bg_lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connecting");
    assert_eq!(
        snapshot.tunnel_process.map(|identity| identity.pid),
        Some(5002)
    );
}

#[test]
fn snapshot_filters_other_uid_and_zombie_but_allows_root() {
    let dir = TempDir::new("gpclient-snapshot-uid");
    let other_lock = dir.join("other.lock");
    let other = FakeProcessInspector::new(1000).with_process(
        fake_process(
            6001,
            "gpclient",
            1001,
            ProcessState::Sleeping,
            &["gpclient", "connect"],
        ),
        1,
    );
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(other),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![other_lock.clone()]);
    assert_eq!(backend.snapshot().status, "Disconnected");

    let zombie = FakeProcessInspector::new(1000).with_process(
        fake_process(
            6002,
            "gpclient",
            1000,
            ProcessState::Zombie,
            &["gpclient", "connect"],
        ),
        1,
    );
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(zombie),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![other_lock.clone()]);
    assert_eq!(backend.snapshot().status, "Disconnected");

    let root = FakeProcessInspector::new(1000).with_process(
        fake_process(
            6003,
            "gpclient",
            0,
            ProcessState::Sleeping,
            &["gpclient", "connect"],
        ),
        77,
    );
    let network = FakeNetworkProbe::with_ipv4(Ipv4Addr::new(10, 8, 0, 3));
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(root),
        Arc::new(network),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![other_lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connected");
    assert_eq!(snapshot.details.ip, "10.8.0.3");
    assert_eq!(
        snapshot.tunnel_process,
        Some(ProcessIdentity {
            pid: 6003,
            start_ticks: 77
        })
    );
}

#[test]
fn snapshot_falls_back_across_lock_candidates_and_unreadable_lock() {
    let dir = TempDir::new("gpclient-lock-candidates");
    let missing = dir.join("missing.lock");
    let stale = lock_file(&dir, "stale.lock", 999);
    let valid = lock_file(&dir, "valid.lock", 4242);
    let processes = verified_inspector(4242, 55, &["gpclient", "connect"]);
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![missing, stale, valid]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connecting");
    assert_eq!(
        snapshot.tunnel_process.map(|identity| identity.pid),
        Some(4242)
    );

    let unreadable = dir.mkdir("unreadable.lock");
    let processes = verified_inspector(4243, 66, &["gpclient", "connect"]);
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![unreadable.clone()]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connecting");
    assert_eq!(
        snapshot.tunnel_process.map(|identity| identity.pid),
        Some(4243)
    );

    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![unreadable]);
    assert_eq!(backend.snapshot().status, "Disconnected");
}

#[test]
fn snapshot_identity_falls_back_to_zero_ticks_for_scripted_inspectors() {
    let dir = TempDir::new("gpclient-identity-fallback");
    let lock = lock_file(&dir, "gpclient.lock", 2_147_000_001);
    let processes = FakeProcessInspector::new(1000)
        .with_process(
            fake_process(
                2_147_000_001,
                "gpclient",
                1000,
                ProcessState::Sleeping,
                &["gpclient", "connect"],
            ),
            123,
        )
        .without_start_ticks();
    let backend = GpclientBackend::new(snapshot_platform(
        &dir,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        EnvSnapshot::new(),
    ))
    .with_lock_candidates(vec![lock]);
    let snapshot = backend.snapshot();
    assert_eq!(snapshot.status, "Connecting");
    assert_eq!(
        snapshot.tunnel_process,
        Some(ProcessIdentity {
            pid: 2_147_000_001,
            start_ticks: 0
        })
    );
}
