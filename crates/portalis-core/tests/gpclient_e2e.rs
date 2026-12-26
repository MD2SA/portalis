#[path = "gpclient_e2e/support.rs"]
mod support;

#[path = "gpclient_e2e/browser_sign_in.rs"]
mod browser_sign_in;

use portalis_core::config::{ClientOs, ConnectMode, ConnectTarget};
use portalis_core::failure::FailureKind;
use portalis_core::helper::{encode_hex, ConnectRequest};
use portalis_core::vpn_state::VpnState;
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use support::*;

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_connect_disconnect() {
    require_container_harness();
    let name = "scenario_connect_disconnect";
    let server = FakeServer::start(name);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();
    assert!(
        gpclient_pids().is_empty(),
        "gpclient was already running: {:?}",
        gpclient_pids()
    );

    let mut scenario = Scenario::new(server.port);
    let connect_started = Instant::now();
    scenario.connect(PASSWORD);
    println!(
        "connect reached Connected in {:.3}s",
        connect_started.elapsed().as_secs_f64()
    );

    let after_tun = tun_interfaces();
    assert_eq!(
        after_tun.len(),
        before_tun.len() + 1,
        "expected one new tunnel interface, before={before_tun:?} after={after_tun:?}"
    );
    let tun_name = after_tun
        .iter()
        .find(|name| !before_tun.contains(name))
        .expect("new tunnel interface")
        .clone();
    let address = interface_ipv4(&tun_name);
    assert!(
        address.contains(EXPECTED_IP),
        "tunnel interface {tun_name} has unexpected address: {address}"
    );
    assert!(
        scenario.engine.snapshot().details.ip.contains(EXPECTED_IP),
        "engine details missing tunnel address: {:?}",
        scenario.engine.snapshot().details
    );
    assert!(
        wait_until("VPN DNS applied", Duration::from_secs(5), || {
            resolv_contains(FAKE_DNS)
        }),
        "resolv.conf was not updated with the VPN DNS server: {}",
        String::from_utf8_lossy(&read_resolv())
    );
    assert!(
        wait_until("VPN route applied", Duration::from_secs(5), route_present),
        "VPN route was not installed: {}",
        ip_output(&["route", "show"])
    );
    assert!(
        wait_until("tunnel start and DPD", Duration::from_secs(10), || {
            server.tunnel_metric("started") >= 1 && server.tunnel_metric("dpd_requests") >= 1
        }),
        "tunnel did not stay up or answer DPD: {}",
        server.log_text()
    );
    assert_eq!(
        scenario.engine.snapshot().state,
        VpnState::Connected,
        "engine dropped the tunnel while the server answered DPD"
    );

    let disconnect_elapsed = scenario.disconnect_to_disconnected(Duration::from_secs(15));
    println!(
        "disconnect reached Disconnected in {:.3}s",
        disconnect_elapsed.as_secs_f64()
    );
    let clean = wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(10));
    assert!(
        clean,
        "tunnel cleanup incomplete: {} server_log={}",
        describe_cleanup(&before_tun, &original_resolv),
        server.log_text()
    );
    assert!(
        wait_until(
            "server logout and tunnel close",
            Duration::from_secs(5),
            || {
                server.request_count("logout", Some("ok")) >= 1
                    && server.tunnel_metric("closed") >= 1
                    && server.tunnel_metric("active") == 0
            }
        ),
        "server did not observe logout and tunnel close: {}",
        server.log_text()
    );
    for endpoint in [
        "portal_prelogin",
        "portal_getconfig",
        "gateway_prelogin",
        "gateway_login",
        "gateway_getconfig",
        "hip_check",
        "tunnel_get",
        "logout",
    ] {
        assert!(
            server.request_count(endpoint, None) >= 1,
            "missing server endpoint {endpoint}: {}",
            server.log_text()
        );
    }
    assert!(
        server.request_count("tunnel_get", Some("started")) >= 1,
        "tunnel endpoint did not start: {}",
        server.log_text()
    );
    assert_eq!(
        server.request_count("portal_getconfig", Some("rejected_credentials")),
        0,
        "valid password was rejected"
    );
    server.assert_log_has_no_secrets();
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_wrong_password() {
    require_container_harness();
    let name = "scenario_wrong_password";
    let server = FakeServer::start(name);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::new(server.port);
    scenario.request_password();
    scenario.submit_password(WRONG_PASSWORD);
    let failure = scenario.wait_error("wrong password error", Duration::from_secs(25));
    scenario.assert_failure_kind(
        &failure,
        &[FailureKind::WrongCredentials, FailureKind::SignInRejected],
        "wrong password",
    );
    let text = failure.technical_text().to_string();
    assert!(!text.is_empty(), "wrong password error message is empty");
    assert!(
        !text.contains(WRONG_PASSWORD),
        "wrong password leaked into failure: {text}"
    );
    assert!(
        scenario
            .seen
            .iter()
            .all(|event| !format!("{event:?}").contains(WRONG_PASSWORD)),
        "wrong password leaked into engine events"
    );
    assert!(
        !fs::read_to_string(gpclient_log_path())
            .unwrap_or_default()
            .contains(WRONG_PASSWORD),
        "wrong password leaked into the gpclient log"
    );
    assert_eq!(
        server.tunnel_metric("started"),
        0,
        "wrong password started a tunnel: {}",
        server.log_text()
    );
    assert!(
        server.request_count("portal_getconfig", Some("rejected_credentials")) >= 1
            || server.request_count("gateway_login", Some("rejected_credentials")) >= 1,
        "server did not reject credentials: {}",
        server.log_text()
    );
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(5)),
        "wrong password left system state: {} server_log={}",
        describe_cleanup(&before_tun, &original_resolv),
        server.log_text()
    );
    server.assert_log_has_no_secrets();
    scenario.disconnect_to_disconnected(Duration::from_secs(15));
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(5)),
        "disconnect after error left system state: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_server_gone() {
    require_container_harness();
    let name = "scenario_server_gone";
    let mut server = FakeServer::start(name);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::new(server.port);
    scenario.connect(PASSWORD);
    assert!(
        wait_until("VPN DNS applied", Duration::from_secs(5), || {
            resolv_contains(FAKE_DNS)
        }),
        "resolv.conf was not updated with the VPN DNS server"
    );

    server.stop();
    let gone_started = Instant::now();
    let mut max_refresh = Duration::ZERO;
    while gone_started.elapsed() < Duration::from_secs(4) {
        let start = Instant::now();
        scenario.pump_once();
        let elapsed = start.elapsed();
        if elapsed > max_refresh {
            max_refresh = elapsed;
        }
        assert!(
            elapsed < Duration::from_secs(2),
            "engine refresh stalled for {:.3}s after the server went away",
            elapsed.as_secs_f64()
        );
        thread::sleep(Duration::from_millis(50));
    }
    println!(
        "after server loss state={:?} max refresh {:.3}s",
        scenario.engine.snapshot().state,
        max_refresh.as_secs_f64()
    );

    let disconnect_elapsed = scenario.disconnect_to_disconnected(Duration::from_secs(15));
    println!(
        "disconnect after server loss reached Disconnected in {:.3}s",
        disconnect_elapsed.as_secs_f64()
    );
    let clean = wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(10));
    assert!(
        clean,
        "cleanup after server loss incomplete: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
    print_gpclient_output("server gone");
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_server_unreachable() {
    require_container_harness();
    let listener = TcpListener::bind("127.0.0.1:0").expect("reserve a closed port");
    let port = listener.local_addr().expect("closed port address").port();
    drop(listener);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::new(port);
    scenario.request_password();
    scenario.submit_password(PASSWORD);
    let failure = scenario.wait_error("server unreachable error", Duration::from_secs(25));
    scenario.assert_failure_kind(
        &failure,
        &[FailureKind::ServerUnavailable],
        "server unreachable",
    );
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(5)),
        "unreachable server left system state: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
    scenario.disconnect_to_disconnected(Duration::from_secs(15));
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_host_unresolvable() {
    require_container_harness();
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::from_config(test_config_for_host("portalis-e2e.invalid"));
    scenario.request_password();
    scenario.submit_password(PASSWORD);
    let failure = scenario.wait_error("unresolvable host error", Duration::from_secs(25));
    scenario.assert_failure_kind(
        &failure,
        &[FailureKind::ServerUnavailable],
        "unresolvable host",
    );
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(5)),
        "unresolvable host left system state: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
    scenario.disconnect_to_disconnected(Duration::from_secs(15));
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_untrusted_certificate() {
    require_container_harness();
    let name = "scenario_untrusted_certificate";
    let server = FakeServer::start_untrusted(name);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::new(server.port);
    scenario.request_password();
    scenario.submit_password(PASSWORD);
    let failure = scenario.wait_error("untrusted certificate error", Duration::from_secs(25));
    scenario.assert_failure_kind(
        &failure,
        &[FailureKind::TlsCertificate],
        "untrusted certificate",
    );
    assert_eq!(
        server.tunnel_metric("started"),
        0,
        "untrusted certificate started a tunnel: {}",
        server.log_text()
    );
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(5)),
        "untrusted certificate left system state: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
    scenario.disconnect_to_disconnected(Duration::from_secs(15));
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_helper_stop_cleanup() {
    require_container_harness();
    let name = "scenario_helper_stop_cleanup";
    assert!(
        Path::new(HELPER_PATH).is_file(),
        "helper binary is not installed at {HELPER_PATH}"
    );
    let server = FakeServer::start(name);
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();
    let uid = current_uid();
    let log_path = artifact_dir().join(format!("{name}-helper.log"));
    let log = fs::File::create(&log_path).expect("create helper log");

    let target = ConnectTarget {
        mode: ConnectMode::Portal,
        host: format!("127.0.0.1:{}", server.port),
        username: USERNAME.to_string(),
        client_os: ClientOs::Linux,
        options: e2e_options(),
    };
    let request = ConnectRequest {
        target,
        payload_hex: encode_hex(PASSWORD.as_bytes()),
    };
    let mut line = serde_json::to_vec(&request).expect("serialize helper request");
    line.push(b'\n');

    let mut child = Command::new("sudo")
        .args([
            "-n",
            "env",
            &format!("PKEXEC_UID={uid}"),
            HELPER_PATH,
            "connect",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::from(log.try_clone().expect("clone helper log")))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start portalis-helper through sudo");
    let mut stdin = child.stdin.take().expect("helper stdin");
    stdin.write_all(&line).expect("write helper request");
    stdin.flush().expect("flush helper request");
    line.fill(0);

    let up = wait_until("helper tunnel up", Duration::from_secs(25), || {
        server.tunnel_metric("started") >= 1
            && tun_interfaces().len() == before_tun.len() + 1
            && resolv_contains(FAKE_DNS)
            && route_present()
            && !gpclient_pids().is_empty()
    });
    assert!(
        up,
        "helper tunnel did not come up: helper_log={} server_log={}",
        fs::read_to_string(&log_path).unwrap_or_default(),
        server.log_text()
    );

    let stop_started = Instant::now();
    stdin.write_all(b"stop\n").expect("write helper stop");
    stdin.flush().expect("flush helper stop");
    drop(stdin);
    let stopped = wait_until("helper stop cleanup", Duration::from_secs(12), || {
        gpclient_pids().is_empty()
            && tun_interfaces() == before_tun
            && read_resolv() == original_resolv
            && resolv_backups().is_empty()
            && !route_present()
    });
    let cleanup_elapsed = stop_started.elapsed();
    println!(
        "helper stop cleanup took {:.3}s",
        cleanup_elapsed.as_secs_f64()
    );
    assert!(
        stopped,
        "helper stop did not clean up: elapsed={:.3}s {} helper_log={} server_log={}",
        cleanup_elapsed.as_secs_f64(),
        describe_cleanup(&before_tun, &original_resolv),
        fs::read_to_string(&log_path).unwrap_or_default(),
        server.log_text()
    );
    let status = wait_until("helper exit", Duration::from_secs(6), || {
        matches!(child.try_wait(), Ok(Some(_)))
    });
    assert!(status, "helper did not exit after stop");
    let exit = child.wait().expect("wait for helper");
    println!("helper exit status: {exit}");
    assert!(exit.success(), "helper exited with {exit}");
    assert!(
        cleanup_elapsed < Duration::from_secs(5),
        "helper stop cleanup took {:.3}s, over the 5 second kill delay",
        cleanup_elapsed.as_secs_f64()
    );
    assert!(
        wait_until(
            "server logout after helper stop",
            Duration::from_secs(3),
            || {
                server.request_count("logout", Some("ok")) >= 1
                    && server.tunnel_metric("closed") >= 1
            }
        ),
        "cleanup did not finish logout gracefully: {}",
        server.log_text()
    );
    server.assert_log_has_no_secrets();
}
