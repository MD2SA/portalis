use super::*;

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
