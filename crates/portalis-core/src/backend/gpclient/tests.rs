use super::*;
use crate::backend::test_support::{
    fake_process, locator_for, ok_output, platform_with, unused_runner, FakeNetworkProbe,
    FakePrivilegeBroker, FakeProcessInspector, FakeServiceManager, PrivilegeCall,
};
use crate::backend::AUTH_CANCELLED;
use crate::connection::managed_std_child;
use crate::helper::{decode_hex, ConnectRequest, HELPER_PATH, MAX_PAYLOAD_BYTES};
use crate::platform::linux::test_support::{
    fake_output, write_fake_executable, FakeRunner, TempDir,
};
use crate::platform::{
    CommandError, CommandOutput, CommandRunner, EnvSnapshot, LinuxCommandRunner, NetworkError,
    NetworkProbe, Platform, PrivilegeBroker, PrivilegeError, PrivilegeKind, ProcessError,
    ProcessInspector, ProcessState, StdioConfig, SudoPrivilegeBroker,
};
use std::net::Ipv4Addr;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;

fn target(host: &str, mode: ConnectMode, client_os: ClientOs) -> ConnectTarget {
    ConnectTarget {
        mode,
        host: host.to_string(),
        username: String::new(),
        client_os,
        options: Default::default(),
    }
}

fn no_privileges() -> Arc<dyn PrivilegeBroker> {
    Arc::new(FakePrivilegeBroker::new(PrivilegeKind::None, None))
}

fn snapshot_platform(
    dir: &TempDir,
    processes: Arc<dyn ProcessInspector>,
    network: Arc<dyn NetworkProbe>,
    env: EnvSnapshot,
) -> Arc<Platform> {
    let commands: Arc<dyn CommandRunner> = unused_runner();
    platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        processes,
        network,
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    )
}

fn verified_inspector(pid: u32, start_ticks: u64, argv: &[&str]) -> FakeProcessInspector {
    FakeProcessInspector::new(1000).with_process(
        fake_process(pid, "gpclient", 1000, ProcessState::Sleeping, argv),
        start_ticks,
    )
}

fn lock_file(dir: &TempDir, name: &str, pid: u32) -> PathBuf {
    dir.write_file(name, format!("{pid}:1234\n").as_bytes(), 0o600)
}

#[test]
fn parses_gpclient_lock_and_status() {
    assert_eq!(lock_pid("1234\n"), Some(1234));
    assert_eq!(lock_pid("1234:8080"), Some(1234));
    assert_eq!(lock_pid("not-a-pid"), None);
    assert_eq!(gpclient_status(true, true), "Connected");
    assert_eq!(gpclient_status(true, false), "Connecting");
    assert_eq!(gpclient_status(false, true), "Disconnected");
    assert_eq!(gpclient_status(false, false), "Disconnected");
    assert!(process_uid_allowed(0, Some(1000)));
    assert!(process_uid_allowed(1000, Some(1000)));
    assert!(!process_uid_allowed(1001, Some(1000)));
}

#[test]
fn builds_gpclient_and_gpauth_args() {
    let portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    assert_eq!(
        gpclient_args(&portal),
        vec![
            "gpclient",
            "connect",
            "--cookie-on-stdin",
            "--browser=auto",
            "--auto-gateway",
            "vpn.example.com"
        ]
    );
    let mut with_user = portal.clone();
    with_user.username = "user@example.com".to_string();
    assert_eq!(
        gpclient_args(&with_user),
        vec![
            "gpclient",
            "connect",
            "--cookie-on-stdin",
            "--browser=auto",
            "--auto-gateway",
            "--user",
            "user@example.com",
            "vpn.example.com"
        ]
    );

    let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
    assert_eq!(
        gpauth_args(&direct),
        vec![
            "vpn.iscte-iul.pt",
            "--browser",
            "--gateway",
            "--os",
            "Windows"
        ]
    );
    assert_eq!(
        gpclient_args(&direct),
        vec![
            "gpclient",
            "connect",
            "--cookie-on-stdin",
            "--as-gateway",
            "--os",
            "Windows",
            "vpn.iscte-iul.pt",
            "--browser"
        ]
    );
    assert_eq!(
        gpclient_connect_args(&direct),
        vec![
            "connect",
            "--cookie-on-stdin",
            "--as-gateway",
            "--os",
            "Windows",
            "vpn.iscte-iul.pt",
            "--browser"
        ]
    );
}

#[test]
fn maps_profile_options_onto_gpclient_and_gpauth_args() {
    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    portal.username = "alice".to_string();
    portal.options = ConnectionOptions {
        hip: true,
        certificate: "/certs/client.pem".to_string(),
        ssl_key: "/certs/client.key".to_string(),
        ignore_tls_errors: true,
        client_version: "6.2.4-49".to_string(),
        mtu: Some(1300),
        dpd_interval: Some(30),
        reconnect_timeout: Some(120),
        no_dtls: true,
        extra_args: vec!["--disable-ipv6".to_string()],
        selected_gateway: "gw2.example.com".to_string(),
        ..ConnectionOptions::default()
    };
    assert_eq!(
        gpclient_connect_args_for(&portal, Some("alice".to_string())),
        vec![
            "--ignore-tls-errors",
            "connect",
            "--disable-ipv6",
            "--hip",
            "--cookie-on-stdin",
            "--browser=auto",
            "--gateway=gw2.example.com",
            "--client-version=6.2.4-49",
            "--certificate=/certs/client.pem",
            "--sslkey=/certs/client.key",
            "--mtu=1300",
            "--force-dpd=30",
            "--reconnect-timeout=120",
            "--no-dtls",
            "--user",
            "alice",
            "vpn.example.com",
        ]
    );
    assert!(is_gpclient_tunnel_cmdline(
        gpclient_args(&portal).join("\0").as_bytes()
    ));
    assert_eq!(
        gpauth_args(&portal),
        vec![
            "vpn.example.com",
            "--browser",
            "--client-version=6.2.4-49",
            "--certificate=/certs/client.pem",
            "--sslkey=/certs/client.key",
            "--ignore-tls-errors",
        ]
    );
}

#[test]
fn maps_new_connection_options_onto_gpclient_and_gpauth_args() {
    let options = ConnectionOptions {
        ignore_tls_errors: true,
        disable_ipv6: true,
        no_xmlpost: true,
        local_hostname: " myhost.example.com ".to_string(),
        interface: " tun9 ".to_string(),
        vpnc_script: " /opt/vpnc.sh ".to_string(),
        csc: CscMode::Yes,
        verbose: true,
        browser: AuthBrowser::Chrome,
        fix_openssl: true,
        auth_method: crate::config::AuthMethod::Sso,
        ..ConnectionOptions::default()
    };

    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    portal.options = options.clone();
    assert_eq!(
        gpclient_connect_args_for(&portal, None),
        vec![
            "--ignore-tls-errors",
            "--fix-openssl",
            "connect",
            "--cookie-on-stdin",
            "--browser=chrome",
            "--auto-gateway",
            "--disable-ipv6",
            "--no-xmlpost",
            "--local-hostname=myhost.example.com",
            "--interface=tun9",
            "--script=/opt/vpnc.sh",
            "--csc=yes",
            "-v",
            "vpn.example.com",
        ]
    );
    assert_eq!(
        gpauth_args(&portal),
        vec![
            "vpn.example.com",
            "--browser=chrome",
            "--ignore-tls-errors",
            "--fix-openssl",
        ]
    );

    let mut gateway = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    gateway.options = options;
    assert_eq!(
        gpclient_connect_args_for(&gateway, None),
        vec![
            "--ignore-tls-errors",
            "--fix-openssl",
            "connect",
            "--cookie-on-stdin",
            "--as-gateway",
            "--disable-ipv6",
            "--no-xmlpost",
            "--local-hostname=myhost.example.com",
            "--interface=tun9",
            "--script=/opt/vpnc.sh",
            "--csc=yes",
            "-v",
            "gw.example.com",
            "--browser=chrome",
        ]
    );
    assert_eq!(
        gpauth_args(&gateway),
        vec![
            "gw.example.com",
            "--browser=chrome",
            "--gateway",
            "--ignore-tls-errors",
            "--fix-openssl",
        ]
    );
}

#[test]
fn password_auth_uses_passwd_on_stdin_without_browser() {
    let options = ConnectionOptions {
        browser: AuthBrowser::Chrome,
        auth_method: crate::config::AuthMethod::Password,
        ..ConnectionOptions::default()
    };
    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    portal.options = options.clone();
    assert_eq!(
        gpclient_connect_args_for(&portal, None),
        vec![
            "connect",
            "--passwd-on-stdin",
            "--auto-gateway",
            "vpn.example.com"
        ]
    );

    let mut selected = portal.clone();
    selected.options.selected_gateway = "gw2.example.com".to_string();
    assert_eq!(
        gpclient_connect_args_for(&selected, None),
        vec![
            "connect",
            "--passwd-on-stdin",
            "--gateway=gw2.example.com",
            "vpn.example.com"
        ]
    );

    let mut gateway = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    gateway.username = "alice".to_string();
    gateway.options = options;
    let args = gpclient_connect_args_for(&gateway, None);
    assert_eq!(
        args,
        vec![
            "connect",
            "--passwd-on-stdin",
            "--as-gateway",
            "--user",
            "alice",
            "gw.example.com"
        ]
    );
    assert!(!args.iter().any(|arg| arg.contains("browser")));
}

#[test]
fn embedded_browser_omits_browser_flag() {
    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    portal.options.browser = AuthBrowser::Embedded;
    assert_eq!(
        gpclient_connect_args_for(&portal, None),
        vec![
            "connect",
            "--cookie-on-stdin",
            "--auto-gateway",
            "vpn.example.com"
        ]
    );
    assert_eq!(gpauth_args(&portal), vec!["vpn.example.com"]);

    let mut gateway = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    gateway.options.browser = AuthBrowser::Embedded;
    assert_eq!(
        gpclient_connect_args_for(&gateway, None),
        vec![
            "connect",
            "--cookie-on-stdin",
            "--as-gateway",
            "gw.example.com"
        ]
    );
    assert_eq!(gpauth_args(&gateway), vec!["gw.example.com", "--gateway"]);
}

#[test]
fn firefox_browser_and_openssl_fix_are_plumbed() {
    let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    direct.options.browser = AuthBrowser::Firefox;
    direct.options.ignore_tls_errors = true;
    direct.options.fix_openssl = true;

    let gpclient = gpclient_connect_args_for(&direct, None);
    assert!(gpclient.contains(&"--browser=firefox".to_string()));
    assert!(gpclient.contains(&"--fix-openssl".to_string()));
    let gpauth = gpauth_args(&direct);
    assert!(gpauth.contains(&"--browser=firefox".to_string()));
    let ignore = gpauth
        .iter()
        .position(|arg| arg == "--ignore-tls-errors")
        .expect("ignore-tls-errors flag");
    assert_eq!(gpauth[ignore + 1], "--fix-openssl");

    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    portal.options.browser = AuthBrowser::Firefox;
    assert!(gpclient_connect_args_for(&portal, None).contains(&"--browser=firefox".to_string()));
    assert!(gpauth_args(&portal).contains(&"--browser=firefox".to_string()));
    assert!(!gpauth_args(&portal).contains(&"--fix-openssl".to_string()));
    assert!(!gpclient_connect_args_for(&portal, None)
        .iter()
        .any(|arg| arg.contains("fix-openssl")));
}

#[test]
fn fix_openssl_is_a_top_level_gpclient_flag_before_connect() {
    let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    direct.options.ignore_tls_errors = true;
    direct.options.fix_openssl = true;
    let args = gpclient_connect_args_for(&direct, None);
    assert_eq!(
        &args[..3],
        ["--ignore-tls-errors", "--fix-openssl", "connect"]
    );
    assert!(is_gpclient_tunnel_cmdline(
        gpclient_args(&direct).join("\0").as_bytes()
    ));

    direct.options.ignore_tls_errors = false;
    let args = gpclient_connect_args_for(&direct, None);
    assert_eq!(&args[..2], ["--fix-openssl", "connect"]);
}

#[test]
fn custom_hip_script_runs_as_the_invoking_user() {
    let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    direct.options.hip = true;
    direct.options.hip_script = "/opt/hip/report.sh".to_string();
    let args = gpclient_connect_args_for(&direct, Some("alice".to_string()));
    assert_eq!(
        args,
        vec![
            "connect",
            "--hip=/opt/hip/report.sh",
            "--hip-user=alice",
            "--cookie-on-stdin",
            "--as-gateway",
            "gw.example.com",
            "--browser",
        ]
    );
    let args = gpclient_connect_args_for(&direct, Some("root".to_string()));
    assert!(!args.iter().any(|arg| arg.starts_with("--hip-user")));
    direct.options.hip = false;
    assert!(!gpclient_connect_args_for(&direct, None)
        .iter()
        .any(|arg| arg.starts_with("--hip")));
}

#[test]
fn pkcs12_certificate_maps_without_a_key_and_defaults_add_nothing() {
    let mut portal = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    let plain = gpclient_connect_args_for(&portal, None);
    portal.options.certificate = "/certs/me.p12".to_string();
    let mut expected = plain.clone();
    expected.insert(
        expected.len() - 1,
        "--certificate=/certs/me.p12".to_string(),
    );
    assert_eq!(gpclient_connect_args_for(&portal, None), expected);
    assert!(!gpclient_connect_args_for(&portal, None)
        .iter()
        .any(|arg| arg.contains("key")));
}

#[test]
fn parses_gateways_from_the_gpclient_log() {
    let log = "\
[2026-12-15T15:19:30Z INFO  gpapi::portal::config] Found 3 gateways in portal config
[2026-12-15T15:19:30Z INFO  gpclient::connect] Auto-gateway mode: trying 3 gateway(s) in priority order
[2026-12-15T15:19:30Z INFO  gpclient::connect] Auto-gateway: attempting gateway VPN East (gw1.example.com)
[2026-12-15T15:19:31Z WARN  gpclient::connect] Gateway login failed
[2026-12-15T15:19:31Z INFO  gpclient::connect] Auto-gateway: attempting gateway VPN (West) (gw2.example.com)
[2026-12-15T15:19:32Z INFO  gpclient::connect] Connecting to the selected gateway: VPN East (gw1.example.com)
[2026-12-15T15:19:33Z INFO  gpclient::connect] Connecting to the only available gateway: gw3.example.com
[2026-12-15T15:19:33Z INFO  gpclient::connect] Connecting to the only available gateway: not a host name
";
    let parsed = parse_gateway_log(log);
    assert_eq!(parsed.portal_count, Some(3));
    assert_eq!(
        parsed.gateways,
        vec![
            KnownGateway {
                name: "VPN East".to_string(),
                address: "gw1.example.com".to_string(),
            },
            KnownGateway {
                name: "VPN (West)".to_string(),
                address: "gw2.example.com".to_string(),
            },
            KnownGateway {
                name: String::new(),
                address: "gw3.example.com".to_string(),
            },
        ]
    );
    assert_eq!(
        parsed.current.as_ref().map(KnownGateway::label).as_deref(),
        Some("gw3.example.com")
    );
    assert_eq!(parse_gateway_log("no gateways here"), GatewayLog::default());
}

#[test]
fn recognizes_only_connect_subcommand_in_gpclient_cmdline() {
    assert!(is_gpclient_tunnel_cmdline(b"gpclient\0connect\0"));
    assert!(is_gpclient_tunnel_cmdline(
        b"/usr/bin/gpclient\0connect\0--portal\0vpn.example.com\0"
    ));
    assert!(is_gpclient_tunnel_cmdline(
        b"/usr/bin/gpclient\0--fix-openssl\0--ignore-tls-errors\0-v\0-vv\0-vvv\0-q\0-qq\0--lock-file=/tmp/gp.lock\0--log-format=json\0--lock-file\0/tmp/gp2.lock\0--log-format\0text\0connect\0"
    ));
    assert!(is_gpclient_tunnel_cmdline(
        b"/usr/bin/gpclient\x00--background-worker-fd\x003\x00connect\x00--background\x00vpn.example.com\x00"
    ));
    assert!(is_gpclient_tunnel_cmdline(
        b"/usr/bin/gpclient\0--background-worker-fd=3\0connect\0--background\0vpn.example.com\0"
    ));

    assert!(!is_gpclient_tunnel_cmdline(b""));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--lock-file\0"));
    assert!(!is_gpclient_tunnel_cmdline(
        b"gpclient\0--lock-file\0connect\0"
    ));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0launch-gui\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-vv\0launch-gui\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0disconnect\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0hip\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0diagnostics\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0help\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0help\0connect\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-h\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--help\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0-V\0"));
    assert!(!is_gpclient_tunnel_cmdline(b"gpclient\0--version\0"));
}

#[test]
fn rejects_gpauth_failure_payloads() {
    assert_eq!(
        gpauth_failure(r#"{"failure":"No such file or directory"}"#).as_deref(),
        Some("gpauth failed: No such file or directory")
    );
    assert!(gpauth_failure(r#"{"success":{"username":"user"}}"#).is_none());
    assert!(gpauth_failure("plain-cookie").is_none());
}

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

#[test]
fn gpclient_auth_success_runs_gpauth_and_probes_sudo_ready() {
    let dir = TempDir::new("gpclient-auth-ok");
    dir.write_script(
        "gpauth",
        "printf 'cookie-value\\n'; printf 'log line\\n' >&2",
    );
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_probe_ready(false),
    );
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let control = Arc::new(AuthControl::new());
    let result = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            control.clone(),
        )
        .expect("auth result");
    assert_eq!(result.cookie, "cookie-value");
    assert_eq!(result.logs, vec!["log line"]);
    assert!(!result.sudo_ready);
    assert_eq!(control.pid(), 0);
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::ProbeReady {
            program: gpclient_path,
            args: vec!["connect".to_string(), "--help".to_string()],
        }]
    );
}

#[test]
fn sudo_probe_args_match_connect_shape() {
    let mut options = ConnectionOptions::default();
    assert_eq!(sudo_probe_args(&options), ["connect", "--help"]);
    options.ignore_tls_errors = true;
    assert_eq!(
        sudo_probe_args(&options),
        ["--ignore-tls-errors", "connect", "--help"]
    );
    options.fix_openssl = true;
    assert_eq!(
        sudo_probe_args(&options),
        ["--ignore-tls-errors", "--fix-openssl", "connect", "--help"]
    );
    options.ignore_tls_errors = false;
    assert_eq!(
        sudo_probe_args(&options),
        ["--fix-openssl", "connect", "--help"]
    );
}

#[test]
fn gpclient_auth_rejects_failure_payloads_and_reports_exit_errors() {
    let setup = |name: &str, body: &str| {
        let dir = TempDir::new(name);
        dir.write_script("gpauth", body);
        write_fake_executable(dir.path(), "gpclient");
        let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
        let platform = platform_with(
            EnvSnapshot::new(),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(FakeProcessInspector::new(1000)),
            Arc::new(FakeNetworkProbe::none()),
            Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
            Arc::new(FakeServiceManager::new()),
        );
        (dir, GpclientBackend::new(platform))
    };

    let (_dir, backend) = setup(
        "gpclient-auth-json",
        "printf '{\"failure\":\"No such file or directory\"}'",
    );
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(error.message(), "gpauth failed: No such file or directory");

    let (_dir, backend) = setup("gpclient-auth-stderr", "printf 'bad auth' >&2; exit 2");
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(error.message(), "bad auth");

    let (_dir, backend) = setup("gpclient-auth-empty", "exit 2");
    let error = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert!(error.message().contains("gpauth failed (exit"));
}

#[test]
fn gpclient_auth_cancellation_terminates_and_reaps_child() {
    let dir = TempDir::new("gpclient-auth-cancel");
    let pid_file = dir.join("pid");
    let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
    dir.write_script("gpauth", &script);
    write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        Arc::new(FakePrivilegeBroker::new(PrivilegeKind::Sudo, None)),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = Arc::new(GpclientBackend::new(platform));
    let control = Arc::new(AuthControl::new());
    let worker = {
        let backend = Arc::clone(&backend);
        let control = Arc::clone(&control);
        std::thread::spawn(move || {
            backend.gpclient_auth(
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
                control,
            )
        })
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while !pid_file.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    control.cancel();
    let result = worker.join().expect("auth worker");
    let error = result.expect_err("cancelled auth should fail");
    assert_eq!(error, BackendError::Cancelled);
    assert_eq!(error.to_string(), AUTH_CANCELLED);
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid");
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(control.pid(), 0);
}

fn start_fixture(dir: &TempDir, env: EnvSnapshot, sudo_body: &str) -> (GpclientBackend, PathBuf) {
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let sudo_path = dir.write_script("sudo", sudo_body);
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges: Arc<dyn PrivilegeBroker> =
        Arc::new(SudoPrivilegeBroker::new(commands.clone(), sudo_path));
    let env = env.with("PORTALIS_PRIVILEGE", "sudo");
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    (GpclientBackend::new(platform), gpclient_path)
}

#[test]
fn gpclient_start_reports_immediate_sudo_exit_as_password_required() {
    let dir = TempDir::new("gpclient-start-sudo-exit");
    let marker = dir.join("sudo-args");
    let script = format!(
        "echo \"$*\" >> '{}'\ncase \"$*\" in\n  *--help*) echo 'sudo: a password is required' >&2; exit 1 ;;\nesac\necho 'sudo: a password is required' >&2\nexit 1",
        marker.display()
    );
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, gpclient_path) = start_fixture(&dir, env, &script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => {
            assert!(!exit.status.success());
            assert!(exit.needs_sudo);
            assert!(exit
                .log
                .iter()
                .any(|line| line.contains("password is required")));
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("sudo exited immediately but was reported as a running tunnel");
        }
    }
    let invoked = std::fs::read_to_string(&marker).unwrap_or_default();
    assert!(invoked.lines().any(|line| line.starts_with("-n ")
        && line.contains(&gpclient_path.display().to_string())
        && line.contains("connect --cookie-on-stdin")));
    let log_path = dir.join("cache/portalis/gpclient.log");
    let mode = std::fs::metadata(&log_path)
        .expect("log metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn gpclient_start_distinguishes_real_early_failure_from_sudo_password() {
    let dir = TempDir::new("gpclient-start-real-failure");
    let script =
        "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\necho 'gpclient: cookie rejected' >&2\nexit 2";
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => {
            assert_eq!(exit.status.code(), Some(2));
            assert!(!exit.needs_sudo);
            assert!(exit.log.iter().any(|line| line.contains("cookie rejected")));
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("failing gpclient was reported as a running tunnel");
        }
    }
}

#[test]
fn gpclient_start_password_mode_sends_a_line_and_omits_browser() {
    let dir = TempDir::new("gpclient-start-password");
    let marker = dir.join("stdin");
    let args_marker = dir.join("args");
    let script = format!(
        "echo \"$*\" >> '{}'\ncase \"$*\" in\n  *--help*) exit 0 ;;\nesac\ncat > '{}'\nexit 3",
        args_marker.display(),
        marker.display()
    );
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, &script);
    let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    target.options.auth_method = crate::config::AuthMethod::Password;
    match backend
        .gpclient_start("secret", &target)
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => assert_eq!(exit.status.code(), Some(3)),
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("password start was reported as a running tunnel");
        }
    }
    assert_eq!(
        std::fs::read_to_string(&marker).expect("stdin payload"),
        "secret\n"
    );
    let invoked = std::fs::read_to_string(&args_marker).unwrap_or_default();
    let line = invoked
        .lines()
        .find(|line| line.starts_with("-n "))
        .expect("sudo invocation");
    assert!(line.contains("connect --passwd-on-stdin"));
    assert!(!line.contains("--browser"));
    assert!(!line.contains("--cookie-on-stdin"));
}

#[test]
fn gpclient_start_returns_child_that_survives_grace_period() {
    let dir = TempDir::new("gpclient-start-running");
    let script = "case \"$*\" in\n  *--help*) exit 0 ;;\nesac\nexec sleep 30";
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let (backend, _) = start_fixture(&dir, env, script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("start result")
    {
        GpclientStart::Running(child) => {
            let pid = child.pid();
            {
                let mut guard = ChildGuard::new_group(child);
                let _ = guard.terminate();
            }
            assert!(!Path::new(&format!("/proc/{pid}")).exists());
        }
        GpclientStart::EarlyExit(exit) => {
            panic!("live tunnel reported as early exit: {exit:?}")
        }
    }
}

#[test]
fn gpclient_start_reports_missing_cache_directory() {
    let dir = TempDir::new("gpclient-start-no-cache");
    write_fake_executable(dir.path(), "gpclient");
    dir.write_script("sudo", "exit 0");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let privileges: Arc<dyn PrivilegeBroker> =
        Arc::new(SudoPrivilegeBroker::new(commands.clone(), dir.join("sudo")));
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let error = backend
        .gpclient_start(
            "cookie",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .unwrap_err();
    assert!(matches!(error, BackendError::Unavailable { .. }));
    assert_eq!(error.message(), "cannot determine cache directory");
}

#[test]
fn tool_resolution_only_uses_no_backend_when_the_tool_is_missing() {
    use crate::failure::FailureKind;
    use crate::platform::{ResolvedTool, ToolId, ToolLocator, Unavailable, UnavailableReason};

    struct DeniedTools;

    impl ToolLocator for DeniedTools {
        fn resolve(&self, tool: ToolId) -> Result<ResolvedTool, Unavailable> {
            Err(Unavailable::new(
                tool,
                UnavailableReason::PermissionDenied {
                    path: PathBuf::from("/usr/bin/gpclient"),
                    detail: "denied".to_string(),
                },
            ))
        }
    }

    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(DeniedTools),
        unused_runner(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let denied = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(denied.failure().kind, FailureKind::Unknown);
    assert!(
        denied.message().contains("permission denied"),
        "{}",
        denied.message()
    );

    let empty = TempDir::new("gpclient-tool-missing");
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(empty.path())),
        unused_runner(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let missing = backend
        .gpclient_auth(
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            Arc::new(AuthControl::new()),
        )
        .unwrap_err();
    assert_eq!(missing.failure().kind, FailureKind::NoBackend);
}

#[test]
fn early_start_exit_kills_surviving_process_group_members() {
    let pid_file =
        std::env::temp_dir().join(format!("portalis-early-exit-member-{}", std::process::id()));
    let _ = std::fs::remove_file(&pid_file);
    let script = format!(
        "sh -c 'trap \"\" TERM; sleep 30' & echo $! > {}; exit 17",
        pid_file.display()
    );
    let child = Command::new("sh")
        .args(["-c", &script])
        .process_group(0)
        .spawn()
        .expect("spawn early-exit test process");
    let mut guard = ChildGuard::new_group(managed_std_child(child, true));
    let member_pid = loop {
        if let Ok(value) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = value.trim().parse::<u32>() {
                break pid;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    let status = wait_for_early_exit(&mut guard, Duration::from_secs(2))
        .expect("leader should exit during startup grace");
    assert_eq!(status.code(), Some(17));
    let mut stopped = false;
    for _ in 0..100 {
        let state = std::fs::read_to_string(format!("/proc/{member_pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.trim_start().chars().next())
            });
        if !matches!(state, Some('R' | 'S' | 'D' | 'T')) {
            stopped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(stopped, "early-exit helper is still running");
    let _ = std::fs::remove_file(pid_file);
}

fn disconnect_platform(
    dir: &TempDir,
    processes: FakeProcessInspector,
    privileges: Arc<FakePrivilegeBroker>,
) -> (Arc<Platform>, PathBuf) {
    let gpclient = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    (platform, gpclient)
}

fn sudo_fake_with_run(result: Result<CommandOutput, PrivilegeError>) -> Arc<FakePrivilegeBroker> {
    Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(result),
    )
}

#[test]
fn gpclient_disconnect_refuses_connecting_process_without_lock_file() {
    let dir = TempDir::new("gpclient-disconnect-no-lock");
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(Ok(ok_output())),
    );
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let missing = dir.join("missing.lock");
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing.clone()]);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(error.message().contains("without a valid lock file"));
    assert!(error.message().contains(&missing.display().to_string()));
    assert!(privileges.calls().is_empty());
}

#[test]
fn gpclient_disconnect_is_noop_when_no_tunnel_is_running() {
    let dir = TempDir::new("gpclient-disconnect-noop");
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let (platform, _) = disconnect_platform(
        &dir,
        FakeProcessInspector::new(1000),
        Arc::clone(&privileges),
    );
    let backend =
        GpclientBackend::new(platform).with_lock_candidates(vec![dir.join("missing.lock")]);
    backend
        .gpclient_disconnect()
        .expect("nothing to disconnect");
    assert!(privileges.calls().is_empty());
}

#[test]
fn gpclient_disconnect_uses_privilege_broker_when_lock_verifies_tunnel() {
    let dir = TempDir::new("gpclient-disconnect-lock");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, gpclient) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
    backend
        .gpclient_disconnect()
        .expect("verified lock disconnects");
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::RunPrivileged {
            timeout: Duration::from_secs(30),
            program: gpclient,
            args: vec!["disconnect".to_string()],
        }]
    );
}

#[test]
fn gpclient_disconnect_falls_back_across_lock_candidates() {
    let dir = TempDir::new("gpclient-disconnect-candidates");
    let missing = dir.join("missing.lock");
    let valid = lock_file(&dir, "valid.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![missing, valid]);
    backend
        .gpclient_disconnect()
        .expect("second candidate verifies");
    assert_eq!(privileges.calls().len(), 1);
}

#[test]
fn helperless_detached_disconnect_spawns_sudo_gpclient_disconnect() {
    let dir = TempDir::new("gpclient-detached-disconnect");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let sudo_path = dir.write_script("sudo", "exit 0");
    let runner = FakeRunner::new(|_| Ok(ok_output()));
    let commands: Arc<dyn CommandRunner> = runner.clone();
    let privileges: Arc<dyn PrivilegeBroker> = Arc::new(SudoPrivilegeBroker::new(
        Arc::clone(&commands),
        sudo_path.clone(),
    ));
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges,
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);

    backend
        .gpclient_disconnect_detached()
        .expect("detached disconnect");

    let calls = runner.detached_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].program, sudo_path);
    let args: Vec<String> = calls[0]
        .args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec![
            "-n".to_string(),
            gpclient_path.display().to_string(),
            "disconnect".to_string(),
        ]
    );
    assert_eq!(calls[0].stdin, StdioConfig::Null);
    assert_eq!(
        calls[0].env.get(std::ffi::OsStr::new("LC_ALL")),
        Some(&"C".into())
    );
    assert!(runner.calls().is_empty());
}

#[test]
fn gpclient_disconnect_classifies_credentials_timeout_and_failure() {
    let dir = TempDir::new("gpclient-disconnect-errors");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_run_result(Err(PrivilegeError::CredentialsRequired {
                message: "sudo: a password is required".to_string(),
            }))
            .with_run_result(Err(PrivilegeError::Timeout {
                message: "sudo command timed out after 30s".to_string(),
            }))
            .with_run_result(Err(PrivilegeError::Failed {
                message: "sudo failed (exit status: 1)".to_string(),
                exit_code: Some(1),
            })),
    );
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock.clone()]);

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::CredentialsRequired { .. }));
    assert_eq!(error.message(), "sudo: a password is required");

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Timeout { .. }));
    assert_eq!(error.message(), "gpclient disconnect timed out after 30s");

    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(
        error.message(),
        "sudo gpclient disconnect failed (exit status: 1)"
    );
}

#[test]
fn gpclient_disconnect_refuses_unknown_lock_pid_and_proceeds_on_unreadable_lock() {
    let dir = TempDir::new("gpclient-disconnect-unknown");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let privileges = sudo_fake_with_run(Ok(ok_output()));
    let processes = FakeProcessInspector::new(1000).with_inspect_error(
        4242,
        ProcessError::PermissionDenied {
            pid: Some(4242),
            path: PathBuf::from("/proc/4242/comm"),
            detail: "denied".to_string(),
        },
    );
    let (platform, _) = disconnect_platform(&dir, processes, Arc::clone(&privileges));
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![lock]);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(error
        .message()
        .contains("cannot verify gpclient state before disconnect"));
    assert!(privileges.calls().is_empty());

    // A root-only lock file is handed to sudo, which can read it itself.
    let dir = TempDir::new("gpclient-disconnect-unreadable");
    let unreadable = dir.write_file("gpclient.lock", b"4242:1234\n", 0o000);
    if std::fs::read_to_string(&unreadable).is_err() {
        let privileges = sudo_fake_with_run(Ok(ok_output()));
        let (platform, _) = disconnect_platform(
            &dir,
            FakeProcessInspector::new(1000),
            Arc::clone(&privileges),
        );
        let backend = GpclientBackend::new(platform).with_lock_candidates(vec![unreadable]);
        backend
            .gpclient_disconnect()
            .expect("unreadable lock should still invoke sudo");
        assert_eq!(privileges.calls().len(), 1);
    }
}

#[test]
fn sudo_authenticate_and_ready_delegate_to_platform_privilege_broker() {
    let dir = TempDir::new("gpclient-sudo");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let privileges = Arc::new(
        FakePrivilegeBroker::new(PrivilegeKind::Sudo, Some(PathBuf::from("/usr/bin/sudo")))
            .with_probe_ready(true)
            .with_authenticate_result(Ok(()))
            .with_authenticate_result(Err(PrivilegeError::Failed {
                message: "Sorry, try again.".to_string(),
                exit_code: Some(1),
            })),
    );
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    assert!(backend.sudo_connect_ready());
    backend.sudo_authenticate(b"secret").expect("first auth ok");
    let error = backend.sudo_authenticate(b"wrong").unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(error.message(), "Sorry, try again.");
    assert_eq!(
        privileges.calls(),
        vec![
            PrivilegeCall::ProbeReady {
                program: gpclient_path.clone(),
                args: vec!["connect".to_string(), "--help".to_string()],
            },
            PrivilegeCall::Authenticate { password_len: 6 },
            PrivilegeCall::Authenticate { password_len: 5 },
        ]
    );

    let empty = TempDir::new("gpclient-sudo-missing");
    let privileges = Arc::new(FakePrivilegeBroker::new(
        PrivilegeKind::Sudo,
        Some(PathBuf::from("/usr/bin/sudo")),
    ));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(empty.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    assert!(!GpclientBackend::new(platform).sudo_connect_ready());
    assert!(privileges.calls().is_empty());
}

#[test]
fn describe_uses_resolved_tools_and_privilege_broker() {
    let dir = TempDir::new("gpclient-describe");
    let gpclient_path = write_fake_executable(dir.path(), "gpclient");
    let gpauth_path = write_fake_executable(dir.path(), "gpauth");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let privileges = Arc::new(FakePrivilegeBroker::new(
        PrivilegeKind::Sudo,
        Some(PathBuf::from("/usr/bin/sudo")),
    ));
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        privileges.clone(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let direct = target("vpn.iscte-iul.pt", ConnectMode::Gateway, ClientOs::Windows);
    let described = backend.describe_gpclient(&direct);
    assert!(described.starts_with(&format!("sudo -n {}", gpclient_path.display())));
    assert!(described.contains("connect --cookie-on-stdin --as-gateway"));
    assert!(described.contains("vpn.iscte-iul.pt"));
    assert_eq!(
        privileges.calls(),
        vec![PrivilegeCall::Describe {
            program: gpclient_path,
            args: gpclient_connect_args(&direct),
        }]
    );

    let described_auth = backend.describe_gpauth(&direct);
    assert_eq!(
        described_auth,
        format!(
            "{} vpn.iscte-iul.pt --browser --gateway --os Windows",
            gpauth_path.display()
        )
    );
    assert!(!described_auth.contains("sudo"));
}

#[test]
fn log_path_and_tail_use_platform_paths() {
    let dir = TempDir::new("gpclient-log");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let expected = dir.join("cache/portalis/gpclient.log");
    assert_eq!(backend.gpclient_log_path(), Some(expected.clone()));
    assert!(backend
        .gpclient_log_tail(2)
        .unwrap_err()
        .message()
        .contains("reading"));
    std::fs::create_dir_all(expected.parent().unwrap()).unwrap();
    std::fs::write(&expected, "a\nb\nc\n").unwrap();
    assert_eq!(backend.gpclient_log_tail(2).unwrap(), vec!["b", "c"]);
    assert_eq!(backend.gpclient_log_tail(10).unwrap(), vec!["a", "b", "c"]);

    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        EnvSnapshot::new(),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    assert_eq!(backend.gpclient_log_path(), None);
    assert_eq!(
        backend.gpclient_log_tail(1).unwrap_err().message(),
        "cannot determine cache directory"
    );
}

#[test]
fn vpn_backend_trait_delegates_to_gpclient_backend() {
    let dir = TempDir::new("gpclient-trait");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform).with_lock_candidates(vec![]);
    let trait_backend: &dyn VpnBackend = &backend;
    assert_eq!(trait_backend.kind(), Backend::Gpclient);
    assert!(trait_backend.gpclient_disconnect().is_ok());
    assert!(trait_backend.gpclient_log_path().is_some());
}

fn helper_fixture(dir: &TempDir, pkexec_body: &str) -> (GpclientBackend, PathBuf) {
    let pkexec = dir.write_script("pkexec", pkexec_body);
    let env = EnvSnapshot::new()
        .with("XDG_CACHE_HOME", dir.join("cache"))
        .with("PORTALIS_PRIVILEGE", "helper");
    let commands: Arc<dyn CommandRunner> = Arc::new(LinuxCommandRunner::new());
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend =
        GpclientBackend::new(platform).with_helper_path(PathBuf::from("/fake/portalis-helper"));
    (backend, pkexec)
}

#[test]
fn helper_mode_spawns_pkexec_helper_writes_request_and_stops_via_stdin() {
    let dir = TempDir::new("gpclient-helper-start");
    let args_marker = dir.join("pkexec-args");
    let request_marker = dir.join("request");
    let control_marker = dir.join("control");
    let script = format!(
        "printf '%s\\n' \"$@\" > '{}'\n\
         IFS= read -r line\n\
         printf '%s' \"$line\" > '{}'\n\
         while IFS= read -r cmd; do\n\
           printf '%s\\n' \"$cmd\" >> '{}'\n\
           [ \"$cmd\" = stop ] && exit 0\n\
         done\n\
         exit 0",
        args_marker.display(),
        request_marker.display(),
        control_marker.display()
    );
    let (backend, pkexec) = helper_fixture(&dir, &script);

    assert!(backend.helper_path().is_some());
    assert!(backend.sudo_connect_ready());
    assert!(backend.sudo_connect_ready_for(&ConnectionOptions::default()));
    let target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    let described = backend.describe_gpclient(&target);
    assert_eq!(
        described,
        "pkexec /fake/portalis-helper connect (gpclient connect --cookie-on-stdin \
         --browser=auto --auto-gateway vpn.example.com)"
    );

    let child = match backend.gpclient_start("cookie-value", &target).unwrap() {
        GpclientStart::Running(child) => child,
        GpclientStart::EarlyExit(exit) => panic!("helper reported early exit: {exit:?}"),
    };

    let invoked = std::fs::read_to_string(&args_marker).expect("pkexec args");
    assert_eq!(
        invoked.lines().collect::<Vec<_>>(),
        vec!["/fake/portalis-helper", "connect"]
    );
    let _ = pkexec;

    let request_text = std::fs::read_to_string(&request_marker).expect("request line");
    assert_eq!(request_text.lines().count(), 1);
    let request: ConnectRequest =
        serde_json::from_str(&request_text).expect("ConnectRequest JSON line");
    assert_eq!(
        decode_hex(&request.payload_hex).expect("hex payload"),
        b"cookie-value"
    );
    assert_eq!(request.target.host, "vpn.example.com");
    assert_eq!(request.target.username, target.username);
    assert_eq!(request.target.mode, target.mode);

    let mut guard = ChildGuard::new_group(child);
    let report = guard.terminate().expect("termination report");
    assert!(report.status.unwrap().success());
    let control = std::fs::read_to_string(&control_marker).expect("control lines");
    assert_eq!(control, "stop\n");
}

#[test]
fn helper_mode_expands_tilde_paths_before_serializing_request() {
    let dir = TempDir::new("gpclient-helper-tilde");
    let request_marker = dir.join("request");
    let script = format!(
        "IFS= read -r line\n\
         printf '%s' \"$line\" > '{}'\n\
         while IFS= read -r cmd; do\n\
           [ \"$cmd\" = stop ] && exit 0\n\
         done\n\
         exit 0",
        request_marker.display()
    );
    let (backend, _) = helper_fixture(&dir, &script);
    let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
    target.options.certificate = "~/certs/client.pem".to_string();
    target.options.ssl_key = "~/certs/client.key".to_string();
    target.options.hip = true;
    target.options.hip_script = "~/bin/hip.sh".to_string();
    target.options.vpnc_script = "~/bin/vpnc.sh".to_string();

    let child = match backend.gpclient_start("cookie-value", &target).unwrap() {
        GpclientStart::Running(child) => child,
        GpclientStart::EarlyExit(exit) => panic!("helper reported early exit: {exit:?}"),
    };
    let request_text = std::fs::read_to_string(&request_marker).expect("request line");
    let request: ConnectRequest =
        serde_json::from_str(&request_text).expect("ConnectRequest JSON line");
    assert_eq!(
        request.target.options.certificate,
        expand_home("~/certs/client.pem")
    );
    assert_eq!(
        request.target.options.ssl_key,
        expand_home("~/certs/client.key")
    );
    assert_eq!(
        request.target.options.hip_script,
        expand_home("~/bin/hip.sh")
    );
    assert_eq!(
        request.target.options.vpnc_script,
        expand_home("~/bin/vpnc.sh")
    );
    for value in [
        &request.target.options.certificate,
        &request.target.options.ssl_key,
        &request.target.options.hip_script,
        &request.target.options.vpnc_script,
    ] {
        assert!(!value.contains('~'));
        assert!(value.starts_with('/'));
    }

    let mut guard = ChildGuard::new_group(child);
    let _ = guard.terminate();
}

#[test]
fn helper_mode_rejects_oversized_cookie_or_password_before_spawning() {
    for auth_method in [
        crate::config::AuthMethod::Sso,
        crate::config::AuthMethod::Password,
    ] {
        let dir = TempDir::new("gpclient-helper-oversized");
        let marker = dir.join("spawned");
        let script = format!("touch '{}'\nexit 0", marker.display());
        let (backend, _) = helper_fixture(&dir, &script);
        let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
        target.options.auth_method = auth_method;
        let oversized = "x".repeat(MAX_PAYLOAD_BYTES + 1);
        let error = backend
            .gpclient_start(&oversized, &target)
            .expect_err("oversized credential must be rejected");
        assert!(matches!(error, BackendError::Failed { .. }));
        assert!(error.message().contains("too large"), "{}", error.message());
        assert!(!marker.exists(), "pkexec must not be spawned");
    }
}

#[test]
fn helper_mode_rejects_invalid_credentials_before_spawning() {
    for auth_method in [
        crate::config::AuthMethod::Sso,
        crate::config::AuthMethod::Password,
    ] {
        for credential in ["pw\nrest", "pw\r", "a\0b"] {
            let dir = TempDir::new("gpclient-helper-credential");
            let marker = dir.join("spawned");
            let script = format!("touch '{}'\nexit 0", marker.display());
            let (backend, _) = helper_fixture(&dir, &script);
            let mut target = target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux);
            target.options.auth_method = auth_method;
            let error = backend
                .gpclient_start(credential, &target)
                .expect_err("unsafe credential must be rejected");
            assert!(matches!(error, BackendError::Failed { .. }));
            assert!(
                error.message().contains("newline or NUL"),
                "{}",
                error.message()
            );
            assert!(!marker.exists(), "pkexec must not be spawned");
        }
    }
}

#[test]
fn helper_mode_maps_polkit_cancel_and_denial_exit_codes() {
    for (code, expected) in [
        (126, "Polkit authorization was dismissed"),
        (127, "Polkit did not authorize the Portalis helper"),
    ] {
        let dir = TempDir::new(&format!("gpclient-helper-polkit-{code}"));
        let (backend, _) = helper_fixture(&dir, &format!("exit {code}"));
        let error = backend
            .gpclient_start(
                "cookie-value",
                &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
            )
            .expect_err("polkit failure must be reported");
        assert!(matches!(error, BackendError::Failed { .. }));
        assert_eq!(error.message(), expected);
        let failure = error.failure();
        assert_eq!(
            failure.kind,
            crate::failure::FailureKind::AuthorizationDismissed
        );
        assert_eq!(
            failure.summary,
            "Authorization was not granted. Connect again and approve the prompt."
        );
        assert_eq!(failure.detail.as_deref(), Some(expected));
    }
}

#[test]
fn helper_mode_early_gpclient_exit_does_not_need_sudo() {
    let dir = TempDir::new("gpclient-helper-early-exit");
    let script = format!(
        "printf '%s\\n' \"$@\" > '{}'\n\
         IFS= read -r line\n\
         echo 'gpclient: cookie rejected' >&2\n\
         exit 2",
        dir.join("pkexec-args").display()
    );
    let (backend, _) = helper_fixture(&dir, &script);
    match backend
        .gpclient_start(
            "cookie-value",
            &target("vpn.example.com", ConnectMode::Portal, ClientOs::Linux),
        )
        .expect("early exit result")
    {
        GpclientStart::EarlyExit(exit) => {
            assert_eq!(exit.status.code(), Some(2));
            assert!(!exit.needs_sudo);
        }
        GpclientStart::Running(child) => {
            let mut guard = ChildGuard::new_group(child);
            let _ = guard.terminate();
            panic!("failing helper was reported as a running tunnel");
        }
    }
}

#[test]
fn helper_mode_disconnect_runs_pkexec_helper_disconnect() {
    let dir = TempDir::new("gpclient-helper-disconnect");
    let pkexec = write_fake_executable(dir.path(), "pkexec");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);
    let commands = FakeRunner::new(|_| Ok(ok_output()));
    let env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper");
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands.clone(),
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform)
        .with_lock_candidates(vec![lock])
        .with_helper_path(HELPER_PATH);

    backend.gpclient_disconnect().expect("helper disconnect");

    let calls = commands.calls();
    assert_eq!(calls.len(), 1);
    let spec = &calls[0];
    assert_eq!(spec.program, pkexec);
    assert_eq!(
        spec.args,
        vec![
            std::ffi::OsString::from(HELPER_PATH),
            std::ffi::OsString::from("disconnect"),
        ]
    );
    assert_eq!(spec.timeout, Duration::from_secs(30));
    assert_eq!(spec.stdin, StdioConfig::Null);
    assert_eq!(
        spec.env.get(&std::ffi::OsString::from("LC_ALL")),
        Some(&std::ffi::OsString::from("C"))
    );
}

#[test]
fn helper_mode_disconnect_maps_polkit_and_timeout_errors() {
    let dir = TempDir::new("gpclient-helper-disconnect-errors");
    write_fake_executable(dir.path(), "pkexec");
    let lock = lock_file(&dir, "gpclient.lock", 4242);
    let processes = verified_inspector(4242, 1, &["gpclient", "connect"]);

    for (code, expected) in [
        (126, "Polkit authorization was dismissed"),
        (127, "Polkit did not authorize the Portalis helper"),
    ] {
        let commands = FakeRunner::new(move |_| Ok(fake_output(code, "", "")));
        let platform = platform_with(
            EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
            Arc::new(locator_for(dir.path())),
            commands,
            Arc::new(verified_inspector(4242, 1, &["gpclient", "connect"])),
            Arc::new(FakeNetworkProbe::none()),
            no_privileges(),
            Arc::new(FakeServiceManager::new()),
        );
        let backend = GpclientBackend::new(platform)
            .with_lock_candidates(vec![lock.clone()])
            .with_helper_path(HELPER_PATH);
        let error = backend.gpclient_disconnect().unwrap_err();
        assert_eq!(error.message(), expected);
        let failure = error.failure();
        assert_eq!(
            failure.kind,
            crate::failure::FailureKind::AuthorizationDismissed
        );
        assert_eq!(
            failure.summary,
            "Authorization was not granted. Connect again and approve the prompt."
        );
    }

    let commands = FakeRunner::new(|_| {
        Err(CommandError::Timeout {
            program: PathBuf::from("/usr/bin/pkexec"),
            timeout: Duration::from_secs(30),
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    });
    let platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(processes),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform)
        .with_lock_candidates(vec![lock])
        .with_helper_path(HELPER_PATH);
    let error = backend.gpclient_disconnect().unwrap_err();
    assert!(matches!(error, BackendError::Timeout { .. }));
    assert_eq!(error.message(), "gpclient disconnect timed out after 30s");
}

#[test]
fn privilege_override_controls_helper_detection() {
    let dir = TempDir::new("gpclient-helper-detect");
    write_fake_executable(dir.path(), "pkexec");
    write_fake_executable(dir.path(), "gpclient");

    let sudo_env = EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "sudo");
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let sudo_platform = platform_with(
        sudo_env,
        Arc::new(locator_for(dir.path())),
        commands.clone(),
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(sudo_platform);
    assert!(backend.helper_path().is_none());
    assert!(!backend.sudo_connect_ready());
    assert!(!backend
        .describe_gpclient(&target(
            "vpn.example.com",
            ConnectMode::Portal,
            ClientOs::Linux
        ))
        .starts_with("pkexec"));

    let helper_platform = platform_with(
        EnvSnapshot::new().with("PORTALIS_PRIVILEGE", "helper"),
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(helper_platform);
    assert_eq!(backend.helper_path(), Some(Path::new(HELPER_PATH)));
    assert!(backend.sudo_connect_ready());
}

#[test]
fn log_tail_decodes_invalid_utf8_and_keeps_gateway_lines() {
    let dir = TempDir::new("gpclient-log-utf8");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let path = dir.join("cache/portalis/gpclient.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        b"start \xff\nFound 2 gateways in portal config\nAuto-gateway: attempting gateway gw.example.com (192.0.2.1)\n",
    )
    .unwrap();

    let lines = backend.gpclient_log_tail(10).unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "start \u{FFFD}");
    assert_eq!(lines[1], "Found 2 gateways in portal config");

    let gateways = backend.known_gateways();
    assert_eq!(gateways.len(), 1);
    assert_eq!(gateways[0].name, "gw.example.com");
    assert_eq!(gateways[0].host, "192.0.2.1");
}

#[test]
fn log_tail_reads_only_the_last_megabyte_and_drops_the_partial_first_line() {
    let dir = TempDir::new("gpclient-log-cap");
    let env = EnvSnapshot::new().with("XDG_CACHE_HOME", dir.join("cache"));
    let commands: Arc<dyn CommandRunner> = unused_runner();
    let platform = platform_with(
        env,
        Arc::new(locator_for(dir.path())),
        commands,
        Arc::new(FakeProcessInspector::new(1000)),
        Arc::new(FakeNetworkProbe::none()),
        no_privileges(),
        Arc::new(FakeServiceManager::new()),
    );
    let backend = GpclientBackend::new(platform);
    let path = dir.join("cache/portalis/gpclient.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut contents = b"old-line\n".to_vec();
    contents.extend(std::iter::repeat_n(b'a', 1024 * 1024));
    contents.extend_from_slice(b"\ntail one\ntail two\n");
    std::fs::write(&path, contents).unwrap();

    assert_eq!(
        backend.gpclient_log_tail(2).unwrap(),
        vec!["tail one", "tail two"]
    );
    assert_eq!(
        backend.gpclient_log_tail(3).unwrap(),
        vec!["tail one", "tail two"]
    );
}

#[test]
fn custom_hip_script_requires_a_resolved_hip_user() {
    let mut direct = target("gw.example.com", ConnectMode::Gateway, ClientOs::Linux);
    direct.options.hip = true;
    direct.options.hip_script = "/opt/hip/report.sh".to_string();

    let args = gpclient_connect_args_for(&direct, None);
    assert!(!args.iter().any(|arg| arg.starts_with("--hip")));
    let args = gpclient_connect_args_for(&direct, Some(String::new()));
    assert!(!args.iter().any(|arg| arg.starts_with("--hip")));

    let error = super::args::gpclient_sudo_connect_args(&direct, None).unwrap_err();
    assert!(matches!(error, BackendError::Failed { .. }));
    assert_eq!(
        error.message(),
        "Cannot determine the current user for the custom HIP script. Clear it in Settings › Servers."
    );

    let args = super::args::gpclient_sudo_connect_args(&direct, Some("alice".to_string())).unwrap();
    assert!(args.contains(&"--hip=/opt/hip/report.sh".to_string()));
    assert!(args.contains(&"--hip-user=alice".to_string()));

    let args = super::args::gpclient_sudo_connect_args(&direct, Some("root".to_string()))
        .expect("root keeps custom script without --hip-user");
    assert!(args.contains(&"--hip=/opt/hip/report.sh".to_string()));
    assert!(!args.iter().any(|arg| arg.starts_with("--hip-user")));

    direct.options.hip_script.clear();
    assert!(gpclient_connect_args_for(&direct, None).contains(&"--hip".to_string()));
    assert!(super::args::gpclient_sudo_connect_args(&direct, None)
        .unwrap()
        .contains(&"--hip".to_string()));
}

#[test]
fn open_gpclient_log_creates_and_tightens_the_log_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("gpclient-log-create-mode");
    let path = dir.join("gpclient.log");
    let file = super::launch::open_gpclient_log(&path).expect("create log file");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    drop(file);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    std::fs::write(&path, b"old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let file = super::launch::open_gpclient_log(&path).expect("open existing log file");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    drop(file);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
