use super::support::*;
use portalis_core::config::{AuthBrowser, AuthMethod, Config, ConnectMode, ConnectionOptions};
use portalis_core::failure::FailureKind;
use portalis_core::vpn_state::VpnState;
use std::fs;
use std::time::Duration;

// Read by packaging/tests/e2e/fake_browser.py.
const IDLE_BROWSER_FLAG: &str = "/tmp/portalis-e2e-browser-idle";

fn browser_config(port: u16, mode: ConnectMode) -> Config {
    let mut config = test_config(port);
    config.set_mode(mode);
    if mode == ConnectMode::Gateway {
        config.set_gateway(format!("127.0.0.1:{port}"));
    }
    config.set_username(String::new());
    config.set_options(ConnectionOptions {
        auth_method: AuthMethod::Sso,
        browser: AuthBrowser::Firefox,
        ..e2e_options()
    });
    config
}

fn assert_browser_sign_in_connects(name: &str, mode: ConnectMode) -> FakeServer {
    require_container_harness();
    let server = FakeServer::start_browser_sign_in(name, "accept");
    let original_resolv = read_resolv();
    let before_tun = tun_interfaces();

    let mut scenario = Scenario::from_config(browser_config(server.port, mode));
    scenario.engine.connect();
    let finished = scenario.pump_until("connect result", Duration::from_secs(40), |engine, _| {
        matches!(
            engine.snapshot().state,
            VpnState::Connected | VpnState::Error
        )
    });
    print_gpclient_output(name);
    assert!(
        finished && scenario.engine.snapshot().state == VpnState::Connected,
        "browser sign-in did not connect: snapshot={:?} server_log={}",
        scenario.engine.snapshot(),
        server.log_text()
    );
    assert_eq!(server.request_count("idp_login", Some("ok")), 1);
    assert!(
        wait_until("VPN DNS applied", Duration::from_secs(5), || {
            resolv_contains(FAKE_DNS)
        }),
        "resolv.conf was not updated with the VPN DNS server"
    );

    scenario.disconnect_to_disconnected(Duration::from_secs(15));
    assert!(
        wait_for_clean_tunnel(&before_tun, &original_resolv, Duration::from_secs(10)),
        "tunnel cleanup incomplete: {}",
        describe_cleanup(&before_tun, &original_resolv)
    );
    server.assert_log_has_no_secrets();
    server
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_browser_portal() {
    let server = assert_browser_sign_in_connects("scenario_browser_portal", ConnectMode::Portal);
    assert!(server.request_count("portal_getconfig", Some("ok")) >= 1);
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_browser_gateway() {
    let server = assert_browser_sign_in_connects("scenario_browser_gateway", ConnectMode::Gateway);
    assert_eq!(
        server.request_count("portal_getconfig", None),
        0,
        "gateway mode contacted the portal: {}",
        server.log_text()
    );
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_browser_rejected() {
    require_container_harness();
    let server = FakeServer::start_browser_sign_in("scenario_browser_rejected", "reject");
    let mut scenario = Scenario::from_config(browser_config(server.port, ConnectMode::Portal));

    scenario.engine.connect();
    let failure = scenario.wait_error("browser sign-in rejected", Duration::from_secs(25));

    scenario.assert_failure_kind(
        &failure,
        &[FailureKind::SignInRejected],
        "browser sign-in rejected",
    );
    assert_eq!(server.tunnel_metric("started"), 0);
    assert!(pids_named("gpauth").is_empty(), "gpauth kept running");
}

#[test]
#[ignore = "requires the container harness from packaging/tests/e2e/run.sh"]
fn scenario_browser_cancelled() {
    require_container_harness();
    fs::write(IDLE_BROWSER_FLAG, "").expect("keep the fake browser idle");
    let server = FakeServer::start_browser_sign_in("scenario_browser_cancelled", "accept");
    let mut scenario = Scenario::from_config(browser_config(server.port, ConnectMode::Portal));

    scenario.engine.connect();
    let opened = scenario.pump_until("login page opened", Duration::from_secs(15), |_, _| {
        server.request_count("idp_page", Some("ok")) >= 1
    });
    assert!(opened, "the browser never opened the login page");
    assert_eq!(scenario.engine.snapshot().state, VpnState::WaitingBrowser);

    scenario.engine.cancel_auth();
    let cancelled = scenario.pump_until("Disconnected", Duration::from_secs(10), |engine, _| {
        engine.snapshot().state == VpnState::Disconnected
    });
    assert!(
        cancelled,
        "cancelling sign-in did not disconnect: {:?}",
        scenario.engine.snapshot()
    );
    assert!(
        wait_until("gpauth exit", Duration::from_secs(5), || {
            pids_named("gpauth").is_empty()
        }),
        "gpauth kept running after sign-in was cancelled"
    );
    assert_eq!(server.request_count("idp_login", None), 0);
}
