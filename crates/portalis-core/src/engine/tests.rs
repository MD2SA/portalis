use super::*;
use crate::backend::fake::FakeCall;
use crate::backend::{BackendError, FakeBackend, VpnBackend};
use crate::connection::{ChildGuard, ProcessIdentity, SudoAction};
use crate::failure::FailureKind;
use crate::platform::{
    ChildStopper, CommandRunner, LinuxCommandRunner, LinuxProcessInspector, ManagedChild,
    ProcessInspector, ProcessState, SpawnSpec,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

fn spawn_child(spec: SpawnSpec) -> Box<dyn ManagedChild> {
    LinuxCommandRunner::new()
        .spawn(&spec)
        .expect("spawn test child")
}

fn sleeper() -> Box<dyn ManagedChild> {
    spawn_child(SpawnSpec::new("sleep").arg("30"))
}

fn stopped_process(pid: u32) -> bool {
    let inspector = LinuxProcessInspector::new();
    for _ in 0..200 {
        let alive = inspector
            .inspect(pid)
            .is_ok_and(|info| info.state != ProcessState::Zombie && info.state.is_alive());
        if !alive {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn config_with(backend: &str) -> Config {
    let mut config = Config::default();
    config
        .add_profile("work".to_string(), "vpn.example.com".to_string())
        .unwrap();
    config.set_gateway("gw.example.com".to_string());
    config.set_mode(ConnectMode::Gateway);
    config.set_client_os(ClientOs::Windows);
    config.set_username("alice".to_string());
    config.set_backend(backend.to_string());
    config
}

fn snapshot() -> Snapshot {
    Snapshot {
        backend: Backend::Gpclient,
        installed: true,
        status: "Connected".to_string(),
        details: Details {
            ip: "10.0.0.5".to_string(),
            gateway: "gw.example.com".to_string(),
            gateway_ip: "203.0.113.9".to_string(),
            protocol: "ESP".to_string(),
            uptime: "01:02:03".to_string(),
            ..Details::default()
        },
        gpa_active: true,
        error: None,
        tunnel_process: None,
    }
}

fn fake_backends(installed: Backend) -> (BackendSet, Arc<FakeBackend>, Arc<FakeBackend>) {
    let official = Arc::new(
        FakeBackend::new(Backend::Official).with_installed(installed == Backend::Official),
    );
    let gpclient = Arc::new(
        FakeBackend::new(Backend::Gpclient).with_installed(installed == Backend::Gpclient),
    );
    let set = BackendSet::new(official.clone(), gpclient.clone());
    (set, official, gpclient)
}

fn test_engine_with_fakes(backend: Backend) -> (Engine, Arc<FakeBackend>, Arc<FakeBackend>) {
    let preference = match backend {
        Backend::Official => "official",
        Backend::Gpclient => "gpclient",
        Backend::None => "auto",
    };
    let (set, official, gpclient) = fake_backends(backend);
    let mut engine = Engine::with_backends(config_with(preference), set);
    assert_eq!(engine.backend, backend);
    engine.connection.reset(match backend {
        Backend::None => VpnState::NoBackend,
        _ => VpnState::Disconnected,
    });
    engine.snapshot = EngineSnapshot::from_config(&engine.config, engine.preference, backend);
    engine.snapshot.state = engine.connection.state();
    engine.events.clear();
    (engine, official, gpclient)
}

fn test_engine(backend: Backend) -> Engine {
    test_engine_with_fakes(backend).0
}

fn wait_for_events(engine: &mut Engine, done: impl Fn(&[EngineEvent]) -> bool) -> Vec<EngineEvent> {
    let mut seen = Vec::new();
    for _ in 0..500 {
        seen.extend(engine.take_events());
        if done(&seen) {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for engine events: {seen:?}");
}

fn client_snapshot(status: &str, error: Option<&str>) -> Snapshot {
    Snapshot {
        backend: Backend::Gpclient,
        installed: true,
        status: status.to_string(),
        details: Details::default(),
        gpa_active: false,
        error: error.map(Failure::unknown),
        tunnel_process: None,
    }
}

fn client_snapshot_with_tunnel(status: &str, tunnel_process: Option<ProcessIdentity>) -> Snapshot {
    let mut snapshot = client_snapshot(status, None);
    snapshot.tunnel_process = tunnel_process;
    snapshot
}

#[test]
fn maps_client_snapshot_and_config() {
    let config = config_with("gpclient");
    let mapped =
        EngineSnapshot::from_client_snapshot(&config, BackendPreference::Gpclient, &snapshot());

    assert_eq!(mapped.state, VpnState::Connected);
    assert_eq!(mapped.backend_label, "gpclient (openconnect)");
    assert_eq!(mapped.preference, BackendPreference::Gpclient);
    assert!(mapped.installed);
    assert_eq!(mapped.active_profile, "work");
    assert_eq!(mapped.portal, "vpn.example.com");
    assert_eq!(mapped.mode, ConnectMode::Gateway);
    assert_eq!(mapped.gateway, "gw.example.com");
    assert_eq!(mapped.client_os, ClientOs::Windows);
    assert_eq!(mapped.username, "alice");
    assert_eq!(mapped.details.ip, "10.0.0.5");
    assert_eq!(mapped.details.gateway, "gw.example.com");
    assert_eq!(mapped.details.gateway_ip, "203.0.113.9");
    assert_eq!(mapped.details.protocol, "ESP");
    assert_eq!(mapped.details.uptime, "01:02:03");
    assert!(mapped.gpa_active);
    assert_eq!(mapped.error, None);
    assert!(!mapped.auth_cancelling);
}

#[test]
fn maps_missing_backend_and_error_text() {
    let config = config_with("auto");
    let mut client_snapshot = snapshot();
    client_snapshot.backend = Backend::None;
    client_snapshot.installed = false;
    client_snapshot.status = "Not installed".to_string();
    client_snapshot.gpa_active = false;
    client_snapshot.error = Some(Failure::unknown("no usable backend"));

    let mapped =
        EngineSnapshot::from_client_snapshot(&config, BackendPreference::Auto, &client_snapshot);

    assert_eq!(mapped.state, VpnState::NoBackend);
    assert_eq!(mapped.backend_label, "none");
    assert!(!mapped.installed);
    assert_eq!(
        mapped.error.as_ref().map(Failure::technical_text),
        Some("no usable backend")
    );
}

#[test]
fn config_only_snapshot_depends_on_detected_backend() {
    let config = config_with("official");

    let missing = EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::None);
    assert_eq!(missing.state, VpnState::NoBackend);
    assert!(!missing.installed);
    assert_eq!(missing.backend_label, "none");
    assert_eq!(missing.active_profile, "work");
    assert_eq!(missing.mode, ConnectMode::Gateway);

    let detected =
        EngineSnapshot::from_config(&config, BackendPreference::Official, Backend::Official);
    assert_eq!(detected.state, VpnState::Unknown);
    assert!(detected.installed);
    assert_eq!(detected.backend_label, "official globalprotect CLI");
}

#[test]
fn engine_exposes_and_replaces_config_without_commands() {
    let mut engine = test_engine(Backend::Gpclient);
    assert_eq!(engine.preference(), BackendPreference::Gpclient);
    assert_eq!(engine.snapshot().active_profile, "work");
    assert_eq!(engine.snapshot().portal, "vpn.example.com");
    assert_eq!(engine.snapshot().mode, ConnectMode::Gateway);
    assert_eq!(engine.snapshot().gateway, "gw.example.com");
    assert_eq!(engine.snapshot().client_os, ClientOs::Windows);
    assert_eq!(engine.snapshot().username, "alice");
    assert_eq!(engine.snapshot().preference, BackendPreference::Gpclient);
    assert_eq!(engine.config().active_profile().unwrap().name, "work");

    let mut next = Config::default();
    next.add_profile("home".to_string(), "home.example.com".to_string())
        .unwrap();
    next.set_mode(ConnectMode::Portal);
    next.set_client_os(ClientOs::Linux);
    next.set_username("bob".to_string());
    next.set_backend("auto".to_string());

    engine.replace_config(next);

    let snapshot = engine.snapshot();
    assert_eq!(engine.preference(), BackendPreference::Auto);
    assert_eq!(engine.config().active_profile().unwrap().name, "home");
    assert_eq!(snapshot.active_profile, "home");
    assert_eq!(snapshot.portal, "home.example.com");
    assert_eq!(snapshot.mode, ConnectMode::Portal);
    assert_eq!(snapshot.gateway, "");
    assert_eq!(snapshot.client_os, ClientOs::Linux);
    assert_eq!(snapshot.username, "bob");
    assert_eq!(snapshot.preference, BackendPreference::Auto);
    assert!(!snapshot.auth_cancelling);
}

#[test]
fn sudo_purpose_maps_disconnect_and_quit_to_the_gui_actions() {
    assert_eq!(SudoPurpose::from(SudoAction::Connect), SudoPurpose::Connect);
    assert_eq!(
        SudoPurpose::from(SudoAction::Disconnect),
        SudoPurpose::Disconnect
    );
    assert_eq!(SudoPurpose::from(SudoAction::Quit), SudoPurpose::Disconnect);
    assert_eq!(SudoPurpose::Connect.label(), "connect");
    assert_eq!(SudoPurpose::Disconnect.label(), "disconnect");
}

#[test]
fn state_changes_queue_semantic_events() {
    let mut engine = test_engine(Backend::Gpclient);

    engine.connection.begin_auth();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![EngineEvent::StateChanged(VpnState::WaitingBrowser)]
    );

    engine.connection.connected();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::StateChanged(VpnState::Connected),
            EngineEvent::Connected,
        ]
    );

    engine.connection.begin_disconnect();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![EngineEvent::StateChanged(VpnState::Disconnecting)]
    );

    engine.connection.disconnected();
    engine.sync_state();
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::StateChanged(VpnState::Disconnected),
            EngineEvent::Disconnected,
        ]
    );
}

fn password_engine() -> (Engine, Arc<FakeBackend>) {
    let (set, _official, gpclient) = fake_backends(Backend::Gpclient);
    let mut config = config_with("gpclient");
    let mut options = config.options();
    options.auth_method = AuthMethod::Password;
    config.set_options(options);
    let mut engine = Engine::with_backends(config, set);
    engine.connection.reset(VpnState::Disconnected);
    engine.snapshot =
        EngineSnapshot::from_config(&engine.config, engine.preference, Backend::Gpclient);
    engine.snapshot.state = VpnState::Disconnected;
    engine.events.clear();
    (engine, gpclient)
}

#[test]
fn password_mode_without_username_errors_without_spawning_gpauth() {
    let (mut engine, gpclient) = password_engine();
    engine.config.set_username(String::new());

    engine.connect();

    let events = engine.take_events();
    let message = "Password sign-in needs a username. Set it in the server's Connection tab.";
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(failure.summary, message);
    assert_eq!(failure.detail, None);
    assert!(events.contains(&EngineEvent::Error(Failure::local(message))));
    assert!(engine.password_pending.is_none());
    assert!(gpclient.calls().is_empty());
}

#[test]
fn password_mode_asks_for_the_password_and_starts_gpclient_with_it() {
    let (mut engine, gpclient) = password_engine();
    gpclient.set_sudo_connect_ready(true);
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.connect();
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::AuthStarted));
    assert!(events.contains(&EngineEvent::PasswordRequired));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.password_pending.is_some());
    assert!(!gpclient
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::GpclientAuth { .. })));

    engine
        .submit_vpn_password(b"secret".to_vec())
        .expect("submit password");
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::StateChanged(VpnState::Connecting)))
    });

    assert!(events.contains(&EngineEvent::Log(
        "gpclient started in the background".to_string()
    )));
    assert!(gpclient.calls().contains(&FakeCall::SudoConnectReady));
    assert!(gpclient.calls().contains(&FakeCall::GpclientStart {
        host: "gw.example.com".to_string(),
    }));
    assert_eq!(gpclient.last_gpclient_stdin(), b"secret");
    assert!(!gpclient
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::GpclientAuth { .. })));
    assert!(engine.password_pending.is_none());
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
}

#[test]
fn password_submission_rejects_empty_and_non_utf8_passwords() {
    let (mut engine, gpclient) = password_engine();
    assert_eq!(
        engine.submit_vpn_password(b"secret".to_vec()),
        Err("no password prompt is active".to_string())
    );

    engine.connect();
    engine.take_events();
    assert_eq!(
        engine.submit_vpn_password(Vec::new()),
        Err("password cannot be empty".to_string())
    );
    assert_eq!(
        engine.submit_vpn_password(vec![0xff, 0xfe]),
        Err("password must be valid UTF-8".to_string())
    );
    assert!(engine.password_pending.is_some());
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(gpclient.calls().is_empty());
}

#[test]
fn send_gpclient_auth_result_zeroes_cookie_on_closed_channel() {
    let (tx, rx) = mpsc::channel();
    drop(rx);
    send_gpclient_auth_result(
        &tx,
        7,
        Ok(AuthResult {
            cookie: "secret-password".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    );

    let (tx, rx) = mpsc::channel();
    send_gpclient_auth_result(
        &tx,
        8,
        Ok(AuthResult {
            cookie: "secret-password".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    );
    match rx.recv().expect("auth result") {
        WorkerMessage::GpclientAuth(epoch, Ok(auth)) => {
            assert_eq!(epoch, 8);
            assert_eq!(auth.cookie, "secret-password");
        }
        _ => panic!("expected a gpclient auth result"),
    }
}

#[test]
fn dropping_engine_clears_pending_sudo_cookie() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    drop(engine);
}

#[test]
fn cancelling_a_pending_password_returns_to_disconnected_and_asks_again() {
    let (mut engine, gpclient) = password_engine();
    engine.connect();
    engine.take_events();
    assert!(engine.password_pending.is_some());

    engine.cancel_auth();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.password_pending.is_none());
    assert!(engine.pending_connect_target.is_none());
    assert!(!engine.snapshot().auth_cancelling);
    assert!(events.contains(&EngineEvent::UserStop));
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(gpclient.calls().is_empty());

    engine.connect();
    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(events.contains(&EngineEvent::PasswordRequired));
    assert!(engine.password_pending.is_some());
    assert!(gpclient.calls().is_empty());
}

#[test]
fn free_auth_result_requests_sudo_without_starting_a_tunnel() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Ok(AuthResult {
            cookie: "cookie".to_string(),
            logs: vec!["gpauth log".to_string()],
            sudo_ready: false,
        }),
    ));

    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("gpauth log".to_string())));
    assert!(events.contains(&EngineEvent::Log("SSO complete".to_string())));
    assert!(events.contains(&EngineEvent::SudoRequired {
        purpose: SudoPurpose::Connect,
    }));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Connect));
    assert!(engine.pending_connect_target.is_some());
}

#[test]
fn sudo_failure_stays_waiting_and_reports_the_error() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    let epoch = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(epoch);
    engine.handle_worker(WorkerMessage::SudoAuth(
        epoch,
        Err("incorrect password".to_string()),
    ));

    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::SudoAuthFailed(
        "incorrect password".to_string()
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(failure.summary, "Incorrect password");
    assert_eq!(failure.detail, None);
    assert!(engine.sudo_inflight.is_none());
}

#[test]
fn stale_sudo_result_does_not_clear_a_newer_attempt() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    let old = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(old);
    let current = engine.connection.begin_sudo_auth();
    engine.sudo_inflight = Some(current);

    engine.handle_worker(WorkerMessage::SudoAuth(old, Err("old".to_string())));

    assert_eq!(engine.sudo_inflight, Some(current));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert!(engine.take_events().is_empty());
}

#[test]
fn submit_sudo_validates_without_spawning_a_worker() {
    let mut engine = test_engine(Backend::Gpclient);
    assert_eq!(
        engine.submit_sudo(b"secret".to_vec()),
        Err("no sudo prompt is active".to_string())
    );

    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    assert_eq!(
        engine.submit_sudo(Vec::new()),
        Err("password cannot be empty".to_string())
    );
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert!(engine.sudo_inflight.is_none());
}

#[test]
fn cancelling_sudo_restores_the_previous_state() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();

    engine.cancel_auth();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.pending_connect_target.is_none());
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine
        .connection
        .begin_waiting_sudo(SudoAction::Disconnect, None);
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(engine
        .take_events()
        .contains(&EngineEvent::StateChanged(VpnState::Connected)));
}

#[test]
fn cancelling_a_snapshot_only_browser_phase_is_immediate() {
    let mut engine = test_engine(Backend::Official);
    engine.connection.reset(VpnState::WaitingBrowser);
    engine.snapshot.state = VpnState::WaitingBrowser;
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
}

#[test]
fn stalled_auth_cancellation_times_out_and_ignores_the_late_worker() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();
    assert!(engine.snapshot().auth_cancelling);
    engine
        .connection
        .backdate_auth_cancel(AUTH_CANCEL_TIMEOUT + Duration::from_millis(50));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.pending_connect_target.is_none());
    assert!(events.contains(&EngineEvent::Log(
        "Cancellation timed out, connection reset".to_string()
    )));
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Err(BackendError::Cancelled),
    ));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
}

#[test]
fn cancelling_auth_sets_the_snapshot_flag_until_the_worker_confirms() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    let (epoch, _control) = engine.connection.begin_auth();
    engine.pending_connect_target = Some(target);
    engine.sync_state();
    engine.take_events();
    assert!(!engine.snapshot().auth_cancelling);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log(
        "Cancelling authentication...".to_string()
    )));
    assert!(events.contains(&EngineEvent::UserStop));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::StateChanged(_))));

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert!(engine.snapshot().auth_cancelling);
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

    engine.replace_config(config_with("gpclient"));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert!(engine.snapshot().auth_cancelling);

    engine.handle_worker(WorkerMessage::GpclientAuth(
        epoch,
        Err(BackendError::Cancelled),
    ));

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.pending_connect_target.is_none());
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
}

#[test]
fn cancelling_connecting_terminates_the_owned_child_without_poll_resurrection() {
    let mut engine = test_engine(Backend::Gpclient);
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    engine.pending_connect_target = Some(target);
    engine.sudo_inflight = Some(7);
    let child = sleeper();
    let pid = child.pid();
    engine.connection.start_gpclient(ChildGuard::new(child));
    engine.sync_state();
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(engine.snapshot().has_child);
    assert!(!engine.snapshot().auth_cancelling);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(!engine.snapshot().has_child);
    assert!(!engine.connection.has_child());
    assert!(stopped_process(pid));
    assert!(engine.pending_connect_target.is_none());
    assert!(engine.sudo_inflight.is_none());
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

#[test]
fn cancelling_poll_derived_connecting_without_backend_clears_state() {
    let mut engine = test_engine(Backend::None);
    engine.connection.reconcile(VpnState::Connecting, false);
    engine.sync_state();
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(!engine.snapshot().has_child);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().auth_cancelling);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.cancel_auth();
    assert!(engine.take_events().is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

#[test]
fn cancel_while_already_disconnecting_is_a_no_op() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    assert!(!engine.snapshot().auth_cancelling);
    assert!(engine.take_events().is_empty());
}

#[test]
fn free_disconnect_success_queues_disconnected() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(events.contains(&EngineEvent::Log("gpclient: disconnected".to_string())));
}

#[test]
fn expired_sudo_on_disconnect_requests_the_password_again() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed("sudo: a password is required")),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
    assert_eq!(engine.sudo_purpose(), Some(SudoPurpose::Disconnect));
    assert!(events.contains(&EngineEvent::SudoRequired {
        purpose: SudoPurpose::Disconnect,
    }));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::WaitingSudo)));
}

#[test]
fn official_connect_and_disconnect_results_queue_semantic_events() {
    let mut engine = test_engine(Backend::Official);
    let epoch = engine.connection.begin_official_connect();
    engine.sync_state();
    engine.take_events();

    engine.handle_worker(WorkerMessage::OfficialConnect(
        epoch,
        Ok(vec!["connected".to_string()]),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(events.contains(&EngineEvent::Log("connected".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Connected)));
    assert!(events.contains(&EngineEvent::Connected));

    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::OfficialDisconnect(
        epoch,
        Ok(vec!["disconnected".to_string()]),
    ));

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events.contains(&EngineEvent::Log("disconnected".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    assert!(events.contains(&EngineEvent::Disconnected));
}

#[test]
fn stale_worker_results_are_ignored() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    engine.handle_worker(WorkerMessage::GpclientDisconnected(42, Ok(())));
    engine.handle_worker(WorkerMessage::GpclientAuth(
        42,
        Ok(AuthResult {
            cookie: "cookie".to_string(),
            logs: Vec::new(),
            sudo_ready: true,
        }),
    ));
    engine.handle_worker(WorkerMessage::SudoAuth(42, Err("old".to_string())));

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(engine.take_events().is_empty());
}

#[test]
fn busy_state_cannot_be_regressed_by_a_stale_snapshot() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_auth();
    engine.sync_state();
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);

    engine
        .connection
        .begin_waiting_sudo(SudoAction::Connect, None);
    engine.sync_state();
    engine.take_events();
    engine.apply_client_snapshot(client_snapshot("Connected", None));
    assert_eq!(engine.snapshot().state, VpnState::WaitingSudo);
}

#[test]
fn a_successful_poll_clears_only_its_own_error() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.set_error("connect failed");
    engine
        .connection
        .set_poll_error(Some(Failure::unknown("pgrep timed out")));
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Unknown", Some("pgrep timed out")));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("Connect failed")
    );

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("Connect failed")
    );
}

#[test]
fn polling_errors_are_reported_and_clear_again() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.reset(VpnState::Disconnected);
    engine.snapshot.state = VpnState::Disconnected;
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot("Unknown", Some("ip timed out")));
    assert_eq!(
        engine
            .snapshot()
            .error
            .as_ref()
            .map(Failure::technical_text),
        Some("ip timed out")
    );
    assert!(engine
        .take_events()
        .contains(&EngineEvent::Error(Failure::unknown("ip timed out"))));

    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert!(engine.snapshot().error.is_none());
}

#[test]
fn connecting_requires_a_configured_target_and_runs_nothing() {
    let (set, _official, _gpclient) = fake_backends(Backend::Gpclient);
    let mut engine = Engine::with_backends(Config::default(), set);
    engine.backend = Backend::Gpclient;
    engine.preference = BackendPreference::Gpclient;
    engine.connection.reset(VpnState::Disconnected);
    engine.snapshot =
        EngineSnapshot::from_config(&engine.config, engine.preference, Backend::Gpclient);
    engine.snapshot.state = VpnState::Disconnected;
    engine.events.clear();

    engine.connect();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert!(!events.contains(&EngineEvent::AuthStarted));
}

#[test]
fn connect_while_busy_is_only_logged() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.begin_auth();
    engine.sync_state();
    engine.take_events();

    engine.connect();

    let events = engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    assert_eq!(
        events,
        vec![EngineEvent::Log("already connected or busy".to_string())]
    );
}

#[test]
fn take_events_drains_and_splits_log_lines() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.push_log("first\nsecond");
    assert_eq!(
        engine.take_events(),
        vec![
            EngineEvent::Log("first".to_string()),
            EngineEvent::Log("second".to_string()),
        ]
    );
    assert!(engine.take_events().is_empty());
}

#[test]
fn replacing_config_while_connected_keeps_the_connection_state() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    engine.replace_config(config_with("official"));

    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert_eq!(engine.snapshot().active_profile, "work");
}

#[test]
fn cancelling_owned_connecting_kills_a_new_session_descendant() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let pid_file = std::env::temp_dir().join(format!(
        "portalis-engine-session-descendant-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&pid_file);
    let script = format!(
        "setsid sh -c 'echo $$ > {}; trap \"\" TERM; sleep 30' & wait",
        pid_file.display()
    );
    let child = spawn_child(
        SpawnSpec::new("sh")
            .args(["-c", &script])
            .process_group(true),
    );
    let leader = child.pid();
    let descendant = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                break pid;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(child)));
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .unwrap();
    engine.pending_connect_target = Some(target);
    engine.start_gpclient("cookie".to_string());
    assert!(gpclient.calls().contains(&FakeCall::GpclientStart {
        host: "gw.example.com".to_string(),
    }));
    engine.take_events();
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    assert!(engine.snapshot().has_child);

    engine.cancel_auth();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);
    assert!(stopped_process(leader));
    assert!(stopped_process(descendant));
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Log("Connection cancelled".to_string())));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Disconnected)));
    let _ = std::fs::remove_file(&pid_file);
}

#[test]
fn official_connect_and_disconnect_run_through_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Official);
    official.set_connect_result(Ok(vec!["fake connected".to_string()]));
    official.set_disconnect_result(Ok(vec!["fake disconnected".to_string()]));

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::AuthStarted));
    assert!(events.contains(&EngineEvent::Log("fake connected".to_string())));
    assert_eq!(engine.snapshot().state, VpnState::Connected);

    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);

    assert_eq!(
        official.calls(),
        vec![
            FakeCall::Connect {
                portal: "vpn.example.com".to_string(),
                username: "alice".to_string(),
            },
            FakeCall::Disconnect,
        ]
    );
    assert!(gpclient.calls().is_empty());
}

#[test]
fn official_connect_warns_about_unsupported_profile_options() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    official.set_connect_result(Ok(Vec::new()));
    let mut config = engine.config.clone();
    config.set_options(crate::config::ConnectionOptions {
        hip: true,
        mtu: Some(1300),
        ..Default::default()
    });
    engine.config = config;

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Log(
        "warning: not supported by the official backend, ignored: HIP report, MTU".to_string()
    )));
}

#[test]
fn gpclient_auth_failure_and_disconnect_use_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    gpclient.set_gpclient_disconnect_result(Ok(()));

    engine.connect();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    assert!(events.contains(&EngineEvent::Log(
        "> fake-gpauth gw.example.com".to_string()
    )));
    assert!(events.contains(&EngineEvent::Error(Failure::unknown("no browser"))));

    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });

    let calls = gpclient.calls();
    assert!(calls.contains(&FakeCall::GpclientAuth {
        host: "gw.example.com".to_string(),
    }));
    assert!(calls.contains(&FakeCall::GpclientDisconnect));
    assert!(official.calls().is_empty());
}

#[test]
fn refresh_and_detection_use_the_injected_backend() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::None);
    assert_eq!(engine.backend(), Backend::None);
    assert_eq!(engine.snapshot().state, VpnState::NoBackend);
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::NoBackend);
    assert!(official.calls().is_empty() && gpclient.calls().is_empty());

    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_snapshot(client_snapshot("Connected", None));
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert_eq!(
        gpclient.calls(),
        vec![FakeCall::Snapshot, FakeCall::KnownGateways]
    );
}

#[test]
fn poll_for_a_stopped_tunnel_escalates_to_explicit_error() {
    let mut engine = test_engine(Backend::Gpclient);
    let identity = ProcessIdentity {
        pid: 4242,
        start_ticks: 99,
    };
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
    engine.take_events();

    engine.connection.suppress_stale_polls();
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    let epoch = engine.connection.operation_epoch();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    engine.take_events();

    for _ in 0..3 {
        engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
        assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    }
    engine.take_events();

    engine
        .connection
        .backdate_stop_suppression(Duration::from_secs(11));
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert!(failure
        .summary
        .starts_with("Gpclient process 4242 is still running after stop."));
    assert_eq!(failure.detail, None);
    let events = engine.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Error(failure) if failure.technical_text().contains("4242")
    )));
    assert!(events.contains(&EngineEvent::StateChanged(VpnState::Error)));

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    assert!(engine.take_events().is_empty());

    let other = ProcessIdentity {
        pid: 4243,
        start_ticks: 100,
    };
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(other)));
    assert_eq!(engine.snapshot().state, VpnState::Connecting);
}

#[test]
fn failed_poll_derived_disconnect_stays_error_without_bouncing() {
    let mut engine = test_engine(Backend::Gpclient);
    let identity = ProcessIdentity {
        pid: 5151,
        start_ticks: 12,
    };
    engine.take_events();
    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    engine.take_events();

    engine.connection.suppress_stale_polls();
    engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    let epoch = engine.connection.operation_epoch();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed(
            "gpclient process 5151 is running without a valid lock file",
        )),
    ));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert!(failure
        .detail
        .as_deref()
        .is_some_and(|detail| detail.contains("without a valid lock file")));
    engine.take_events();

    engine.apply_client_snapshot(client_snapshot_with_tunnel("Connecting", Some(identity)));
    assert_eq!(engine.snapshot().state, VpnState::Error);
    assert!(engine.take_events().is_empty());
}

#[test]
fn disconnect_failures_use_a_disconnect_summary_unless_a_specific_kind_applies() {
    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::failed("socket closed")),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert_eq!(failure.detail.as_deref(), Some("socket closed"));

    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::OfficialDisconnect(
        epoch,
        Err(BackendError::failed("cli failed")),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::Unknown);
    assert_eq!(failure.summary, "Could not disconnect from the VPN.");
    assert_eq!(failure.detail.as_deref(), Some("cli failed"));

    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    let epoch = engine.connection.begin_disconnect();
    engine.sync_state();
    engine.take_events();
    engine.handle_worker(WorkerMessage::GpclientDisconnected(
        epoch,
        Err(BackendError::timeout(
            "gpclient disconnect timed out after 30s",
        )),
    ));
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::ClientNotResponding);
    assert_eq!(
        failure.summary,
        "The VPN client is not responding. Try again or restart the computer."
    );
}

#[test]
fn exited_gpclient_is_classified_from_its_log_tail() {
    fn reap_with_log(log: &str, path: &str) -> (Failure, Vec<EngineEvent>) {
        let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
        gpclient.set_gpclient_log_path(Some(std::path::PathBuf::from(path)));
        gpclient.set_gpclient_log_tail(Ok(vec![log.to_string()]));
        let child = spawn_child(SpawnSpec::new("sh").args(["-c", "exit 1"]));
        engine.connection.reset(VpnState::Connecting);
        engine
            .connection
            .start_gpclient(ChildGuard::new_group(child));
        engine.sync_state();
        engine.events.clear();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            engine.reap_child();
            if let Some(failure) = engine.snapshot().error.clone() {
                return (failure, engine.take_events());
            }
            assert!(Instant::now() < deadline, "child did not exit in time");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    let (failure, events) = reap_with_log(
        "Invalid username or password",
        "/tmp/portalis-gpclient-test.log",
    );
    assert_eq!(failure.kind, FailureKind::WrongCredentials);
    assert_eq!(
        failure.summary,
        "Wrong username or password. Check both and try again."
    );
    let detail = failure.detail.as_deref().unwrap();
    assert!(detail.contains("gpclient exited with"));
    assert!(detail.contains("/tmp/portalis-gpclient-test.log"));
    assert!(
        events.contains(&EngineEvent::Error(failure.clone())),
        "{events:?}"
    );

    let (failure, _) = reap_with_log(
        "Could not resolve host: vpn.example.com",
        "/tmp/portalis-gpclient-test.log",
    );
    assert_eq!(failure.kind, FailureKind::ServerUnavailable);
    assert_eq!(
        failure.summary,
        "Could not reach the VPN server. Check the server address and your network."
    );
}

#[test]
fn replacing_config_never_starts_a_connection() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.take_events();

    engine.replace_config(config_with("gpclient"));

    let events = engine.take_events();
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::AuthStarted | EngineEvent::Connected)));
    engine.apply_client_snapshot(client_snapshot("Disconnected", None));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    let events = engine.take_events();
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::AuthStarted)));
    assert!(!engine.snapshot().auth_cancelling);
}

fn session_expiring(events: &[EngineEvent]) -> Vec<ExpiryWarning> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::SessionExpiring { warning, .. } => Some(*warning),
            _ => None,
        })
        .collect()
}

fn scheduled(events: &[EngineEvent]) -> Vec<(u32, Duration)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ReconnectScheduled { attempt, delay, .. } => Some((*attempt, *delay)),
            _ => None,
        })
        .collect()
}

fn info_expiring_in(remaining: Duration) -> SessionInfo {
    SessionInfo {
        expires_at: SystemTime::now() + remaining,
        lifetime: Some(Duration::from_secs(3600)),
        warning_prior: None,
        gateway_allows_extension: false,
    }
}

fn connected_official_engine() -> (Engine, Arc<FakeBackend>) {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    official.set_connect_result(Ok(vec![]));
    official.set_disconnect_result(Ok(vec![]));
    engine.connect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    official.clear_calls();
    (engine, official)
}

fn drop_tunnel(engine: &mut Engine) -> Vec<EngineEvent> {
    engine.connection.failed();
    engine.sync_state();
    engine.take_events()
}

fn connected_gpclient_engine() -> (Engine, Arc<FakeBackend>) {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_gpclient_auth_result(Ok(AuthResult {
        cookie: "cookie".to_string(),
        logs: Vec::new(),
        sudo_ready: true,
    }));
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));
    gpclient.set_gpclient_disconnect_result(Ok(()));
    gpclient.set_snapshot(client_snapshot("Connected", None));
    engine.config.session.reconnect_on_network_change = true;
    engine.connect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    assert!(engine.snapshot().has_child);
    assert!(engine.lifecycle.established);
    engine.take_events();
    gpclient.clear_calls();
    (engine, gpclient)
}

fn gpclient_call_counts(gpclient: &FakeBackend) -> (usize, usize, usize) {
    let calls = gpclient.calls();
    let disconnects = calls
        .iter()
        .filter(|call| **call == FakeCall::GpclientDisconnect)
        .count();
    let auths = calls
        .iter()
        .filter(|call| matches!(call, FakeCall::GpclientAuth { .. }))
        .count();
    let starts = calls
        .iter()
        .filter(|call| matches!(call, FakeCall::GpclientStart { .. }))
        .count();
    (disconnects, auths, starts)
}

#[test]
fn session_expiry_emits_ten_and_two_minute_warnings_once() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();

    engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(3600)));
    engine.sync_lifecycle_fields();
    assert!(engine.snapshot().session_expires_at.is_some());
    let expires_at = engine.lifecycle.session.as_ref().unwrap().expires_at;

    engine.check_session_expiry(expires_at - Duration::from_secs(11 * 60));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.check_session_expiry(expires_at - Duration::from_secs(9 * 60));
    let events = engine.take_events();
    assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);
    assert!(events.contains(&EngineEvent::SessionExpiring {
        warning: ExpiryWarning::TenMinutes,
        expires_at,
    }));
    engine.check_session_expiry(expires_at - Duration::from_secs(8 * 60));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.check_session_expiry(expires_at - Duration::from_secs(90));
    assert_eq!(
        session_expiring(&engine.take_events()),
        vec![ExpiryWarning::TwoMinutes]
    );
    engine.check_session_expiry(expires_at - Duration::from_secs(30));
    assert!(session_expiring(&engine.take_events()).is_empty());

    engine.connection.disconnected();
    engine.sync_state();
    assert!(engine.lifecycle.session.is_none());
    assert!(engine.snapshot().session_expires_at.is_none());
}

#[test]
fn late_first_observation_emits_only_the_most_urgent_warning() {
    let mut engine = test_engine(Backend::Gpclient);
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();
    engine.lifecycle.session = Some(info_expiring_in(Duration::from_secs(60)));

    engine.check_session_expiry(SystemTime::now());
    assert_eq!(
        session_expiring(&engine.take_events()),
        vec![ExpiryWarning::TwoMinutes]
    );
    engine.check_session_expiry(SystemTime::now());
    assert!(session_expiring(&engine.take_events()).is_empty());
}

#[test]
fn refresh_reads_the_session_lifetime_for_an_owned_tunnel() {
    let (mut engine, official) = connected_official_engine();
    official.set_snapshot(Snapshot {
        backend: Backend::Official,
        ..client_snapshot("Connected", None)
    });
    official.set_session_info(Some(info_expiring_in(Duration::from_secs(5 * 60))));

    engine.refresh();
    let events = engine.take_events();

    assert!(engine.snapshot().session_expires_at.is_some());
    assert!(official.calls().contains(&FakeCall::SessionInfo));
    assert_eq!(session_expiring(&events), vec![ExpiryWarning::TenMinutes]);

    let (mut stale, official) = connected_official_engine();
    official.set_snapshot(Snapshot {
        backend: Backend::Official,
        ..client_snapshot("Connected", None)
    });
    official.set_session_info(Some(SessionInfo {
        expires_at: SystemTime::now() - Duration::from_secs(1),
        ..info_expiring_in(Duration::ZERO)
    }));
    stale.refresh();
    assert!(stale.snapshot().session_expires_at.is_none());
}

#[test]
fn unexpected_drop_does_not_reconnect_unless_opted_in() {
    let (mut engine, official) = connected_official_engine();
    assert!(!engine.config.session.auto_reconnect);

    let events = drop_tunnel(&mut engine);

    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    assert!(official.calls().is_empty());
}

#[test]
fn auto_reconnect_backs_off_and_gives_up() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    official.set_connect_result(Err(BackendError::failed("gateway unreachable")));

    let events = drop_tunnel(&mut engine);
    assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
    let status = engine.snapshot().reconnect.expect("pending reconnect");
    assert_eq!(status.reason, ReconnectReason::AutoReconnect);
    assert_eq!((status.attempt, status.max_attempts), (1, 5));

    engine.check_reconnect(Instant::now());
    assert!(official.calls().is_empty());

    let expected = [10, 20, 40, 60];
    for (index, delay) in expected.iter().enumerate() {
        let attempt = index as u32 + 1;
        engine.check_reconnect(Instant::now() + Duration::from_secs(61));
        let events = wait_for_events(&mut engine, |events| {
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::ReconnectScheduled { .. }))
        });
        assert!(events.contains(&EngineEvent::Reconnecting {
            reason: ReconnectReason::AutoReconnect,
            attempt,
        }));
        assert_eq!(
            scheduled(&events),
            vec![(attempt + 1, Duration::from_secs(*delay))]
        );
    }

    engine.check_reconnect(Instant::now() + Duration::from_secs(61));
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::ReconnectGaveUp { .. }))
    });
    assert!(events.contains(&EngineEvent::ReconnectGaveUp { attempts: 5 }));
    assert!(engine.snapshot().reconnect.is_none());
    let connects = official
        .calls()
        .iter()
        .filter(|call| matches!(call, FakeCall::Connect { .. }))
        .count();
    assert_eq!(connects, 5);
}

#[test]
fn successful_auto_reconnect_resets_the_backoff() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;

    drop_tunnel(&mut engine);
    engine.check_reconnect(Instant::now() + Duration::from_secs(6));
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert_eq!(engine.lifecycle.attempt, 0);

    official.set_connect_result(Err(BackendError::failed("down")));
    let events = drop_tunnel(&mut engine);
    assert_eq!(scheduled(&events), vec![(1, Duration::from_secs(5))]);
}

#[test]
fn user_disconnect_never_auto_reconnects() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;

    engine.disconnect();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });

    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    engine.check_reconnect(Instant::now() + Duration::from_secs(120));
    assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
}

#[test]
fn user_cancel_drops_a_pending_reconnect() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    drop_tunnel(&mut engine);
    assert!(engine.snapshot().reconnect.is_some());

    engine.cancel_auth();
    let events = engine.take_events();

    assert!(events.contains(&EngineEvent::ReconnectCancelled));
    assert!(engine.snapshot().reconnect.is_none());
    engine.check_reconnect(Instant::now() + Duration::from_secs(120));
    assert!(official.calls().is_empty());
}

#[test]
fn cancelling_an_auto_reconnect_sign_in_stops_the_cycle() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    official.set_connect_result(Err(BackendError::Cancelled));
    drop_tunnel(&mut engine);

    engine.check_reconnect(Instant::now() + Duration::from_secs(6));
    assert_eq!(engine.snapshot().state, VpnState::WaitingBrowser);
    engine.cancel_auth();
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Disconnected))
    });

    assert!(events.contains(&EngineEvent::Log("Authentication cancelled".to_string())));
    assert!(scheduled(&events).is_empty());
    assert!(engine.snapshot().reconnect.is_none());
    assert!(!engine.lifecycle.armed);
}

#[test]
fn turning_auto_reconnect_off_drops_a_pending_attempt() {
    let (mut engine, _official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    drop_tunnel(&mut engine);
    assert!(engine.snapshot().reconnect.is_some());

    let config = config_with("official");
    engine.replace_config(config);

    assert!(engine.snapshot().reconnect.is_none());
}

#[test]
fn retry_while_connected_disconnects_then_signs_in_again() {
    let (mut engine, official) = connected_official_engine();

    engine.retry();
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    let pending = engine
        .snapshot()
        .reconnect
        .expect("reconnect after teardown");
    assert_eq!(pending.reason, ReconnectReason::Retry);
    assert_eq!(pending.at, None);

    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Disconnected));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Retry,
        attempt: 0,
    }));
    assert_eq!(
        official.calls(),
        vec![
            FakeCall::Disconnect,
            FakeCall::Connect {
                portal: "vpn.example.com".to_string(),
                username: "alice".to_string(),
            },
        ]
    );
}

fn assert_user_stop_precedes_teardown(events: &[EngineEvent]) {
    let stop = events
        .iter()
        .position(|event| *event == EngineEvent::UserStop)
        .expect("user stop event");
    let teardown = events
        .iter()
        .position(|event| *event == EngineEvent::StateChanged(VpnState::Disconnecting))
        .expect("teardown starts");
    assert!(stop < teardown);
}

#[test]
fn user_teardowns_are_marked_as_user_stops() {
    let (mut engine, _official) = connected_official_engine();
    engine.take_events();
    engine.disconnect();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    engine.take_events();
    engine.retry();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    engine.take_events();
    engine.extend_session();
    assert_user_stop_precedes_teardown(&engine.take_events());

    let (mut engine, official) = connected_official_engine();
    official.set_connect_result(Err(BackendError::failed("no browser")));
    official.set_clear_credentials_result(Ok(CredentialClearReport::default()));
    engine.take_events();
    engine.clear_credentials_and_retry();
    assert_user_stop_precedes_teardown(&engine.take_events());
}

#[test]
fn switch_gateway_teardown_is_marked_as_a_user_stop() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    engine.connection.connected();
    engine.sync_state();
    engine.take_events();

    engine.switch_gateway("gw2.example.com");
    assert_user_stop_precedes_teardown(&engine.take_events());
}

#[test]
fn tunnel_drops_and_automatic_reconnects_are_not_user_stops() {
    let (mut engine, _official) = connected_official_engine();
    engine.config.session.auto_reconnect = true;
    engine.take_events();

    let events = drop_tunnel(&mut engine);
    assert!(!events.contains(&EngineEvent::UserStop));
    assert!(engine.snapshot().reconnect.is_some());
}

#[test]
fn extend_session_reauthenticates_and_a_failed_teardown_abandons_it() {
    let (mut engine, official) = connected_official_engine();
    official.set_disconnect_result(Err(BackendError::failed("busy")));

    engine.extend_session();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });

    assert!(events.contains(&EngineEvent::Log(
        "reconnect abandoned: the tunnel could not be stopped".to_string()
    )));
    assert!(engine.snapshot().reconnect.is_none());
    assert_eq!(official.calls(), vec![FakeCall::Disconnect]);
}

#[test]
fn switch_gateway_signs_in_directly_to_the_chosen_gateway() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    engine.config.set_mode(ConnectMode::Portal);
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));
    gpclient.set_known_gateways(vec![GatewayInfo {
        name: "Backup".to_string(),
        host: "gw2.example.com".to_string(),
    }]);
    engine.refresh();
    let hosts: Vec<String> = engine
        .snapshot()
        .known_gateways
        .iter()
        .map(|gateway| gateway.host.clone())
        .collect();
    assert_eq!(
        hosts,
        vec!["gw2.example.com", "gw.example.com", "vpn.example.com"]
    );
    assert!(engine.snapshot().can_switch_gateway);
    engine.take_events();

    engine.switch_gateway("https://gw2.example.com/");
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::SwitchGateway,
        attempt: 0,
    }));
    assert!(gpclient.calls().contains(&FakeCall::GpclientAuth {
        host: "gw2.example.com".to_string(),
    }));

    engine.retry();
    wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    engine.connect();
    wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });
    let hosts: Vec<String> = gpclient
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            FakeCall::GpclientAuth { host } => Some(host),
            _ => None,
        })
        .collect();
    assert_eq!(
        hosts,
        vec!["gw2.example.com", "gw2.example.com", "vpn.example.com"]
    );
}

#[test]
fn switch_gateway_is_refused_for_the_official_backend() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.switch_gateway("gw2.example.com");
    let failure = engine.snapshot().error.as_ref().unwrap();
    assert_eq!(failure.kind, FailureKind::OwnMessage);
    assert_eq!(
        failure.summary,
        "Switching gateways needs the gpclient backend"
    );
    assert_eq!(failure.detail, None);
    assert!(official.calls().is_empty());
    assert!(!engine.snapshot().can_switch_gateway);
}

#[test]
fn clear_credentials_and_retry_clears_then_reconnects() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_clear_credentials_result(Ok(CredentialClearReport {
        removed: vec![std::path::PathBuf::from(
            "/home/u/.local/share/com.yuezk.gpauth",
        )],
        failed: Vec::new(),
        notes: Vec::new(),
    }));
    gpclient.set_gpclient_auth_result(Err(BackendError::failed("no browser")));

    engine.clear_credentials_and_retry();
    let events = wait_for_events(&mut engine, |events| {
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Error(_)))
    });

    assert!(events.contains(&EngineEvent::CredentialsCleared {
        removed: 1,
        failed: 0,
    }));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::ClearCredentials,
        attempt: 0,
    }));
    let calls = gpclient.calls();
    let cleared = calls
        .iter()
        .position(|call| *call == FakeCall::ClearCredentials)
        .unwrap();
    let auth = calls
        .iter()
        .position(|call| matches!(call, FakeCall::GpclientAuth { .. }))
        .unwrap();
    assert!(cleared < auth);
}

#[test]
fn clear_credentials_discards_a_held_cookie_and_failures_do_not_retry() {
    let (mut engine, official, _gpclient) = test_engine_with_fakes(Backend::Official);
    engine.clear_credentials_and_retry();
    assert!(official.calls().contains(&FakeCall::ClearCredentials));
    assert!(!official
        .calls()
        .iter()
        .any(|call| matches!(call, FakeCall::Connect { .. })));

    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_clear_credentials_result(Ok(CredentialClearReport::default()));
    engine.begin_sudo_connect("cookie".to_string());
    engine.take_events();
    engine.clear_credentials().expect("cleared");
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(engine.connection.sudo_action().is_none());
}

#[test]
fn network_up_reconnects_only_a_dropped_session_when_enabled() {
    let (mut engine, official) = connected_official_engine();

    engine.config.session.reconnect_on_network_change = true;
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());

    drop_tunnel(&mut engine);
    engine.config.session.reconnect_on_network_change = false;
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());

    engine.config.session.reconnect_on_network_change = true;
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    });
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::NetworkChanged,
        attempt: 0,
    }));
}

#[test]
fn network_up_after_a_user_disconnect_does_nothing() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.reconnect_on_network_change = true;
    engine.disconnect();
    wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Disconnected)
    });
    official.clear_calls();

    engine.handle_system_event(SystemEvent::Resumed);
    engine.handle_system_event(SystemEvent::NetworkUp);
    assert!(official.calls().is_empty());
}

#[test]
fn a_drop_right_after_resume_reconnects_immediately() {
    let (mut engine, official) = connected_official_engine();
    engine.config.session.reconnect_on_network_change = true;

    engine.handle_system_event(SystemEvent::Suspending);
    engine.handle_system_event(SystemEvent::Resumed);
    assert!(official.calls().is_empty(), "tunnel still up after resume");

    let mut events = drop_tunnel(&mut engine);
    events.extend(wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::Connected)
    }));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Resumed,
        attempt: 0,
    }));
}

#[test]
fn network_down_then_up_restarts_a_connected_tunnel_once() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    let down = engine.take_events();
    assert!(down.contains(&EngineEvent::Log("network lost".to_string())));

    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::NetworkChanged,
        attempt: 0,
    }));
}

#[test]
fn network_up_without_a_prior_down_while_connected_does_nothing() {
    let (mut engine, gpclient) = connected_gpclient_engine();

    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = engine.take_events();

    assert!(gpclient.calls().is_empty());
    assert!(!events.iter().any(|event| matches!(
        event,
        EngineEvent::Reconnecting { .. } | EngineEvent::UserStop
    )));
    assert!(events.contains(&EngineEvent::Log(
        "network changed: tunnel still up".to_string()
    )));
    assert_eq!(engine.snapshot().state, VpnState::Connected);
}

#[test]
fn network_change_does_nothing_when_the_setting_is_off() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    engine.config.session.reconnect_on_network_change = false;

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = engine.take_events();

    assert!(gpclient.calls().is_empty());
    assert!(events.is_empty());
    assert_eq!(engine.snapshot().state, VpnState::Connected);
}

#[test]
fn network_up_during_a_pending_reconnect_is_ignored() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert_eq!(
        events
            .iter()
            .filter(|event| **event == EngineEvent::UserStop)
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                EngineEvent::Reconnecting {
                    reason: ReconnectReason::NetworkChanged,
                    ..
                }
            ))
            .count(),
        1
    );
}

#[test]
fn resumed_with_a_live_child_restarts_the_tunnel() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::Suspending);
    engine.take_events();
    engine.handle_system_event(SystemEvent::Resumed);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    assert_eq!(gpclient_call_counts(&gpclient), (1, 1, 1));
    assert!(events.contains(&EngineEvent::Reconnecting {
        reason: ReconnectReason::Resumed,
        attempt: 0,
    }));
    assert!(engine.lifecycle.resumed_at.is_some());
}

#[test]
fn expected_restart_teardown_is_not_reported_as_a_loss_or_error() {
    let (mut engine, gpclient) = connected_gpclient_engine();
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(sleeper())));

    engine.handle_system_event(SystemEvent::NetworkDown);
    engine.handle_system_event(SystemEvent::NetworkUp);
    let events = wait_for_events(&mut engine, |events| {
        events.contains(&EngineEvent::StateChanged(VpnState::Connecting))
    });

    let stop = events
        .iter()
        .position(|event| *event == EngineEvent::UserStop)
        .expect("expected teardown is marked");
    let teardown = events
        .iter()
        .position(|event| *event == EngineEvent::StateChanged(VpnState::Disconnecting))
        .expect("teardown starts");
    assert!(stop < teardown);
    assert!(!events
        .iter()
        .any(|event| matches!(event, EngineEvent::Error(_))));
    assert_eq!(engine.snapshot().error, None);
}

#[test]
fn disconnect_without_a_backend_is_not_a_user_stop() {
    let (mut engine, _official, _gpclient) = test_engine_with_fakes(Backend::None);
    engine.take_events();
    engine.disconnect();
    let events = engine.take_events();
    assert!(!events.contains(&EngineEvent::UserStop));
    assert!(!events.contains(&EngineEvent::StateChanged(VpnState::Disconnecting)));
}

#[test]
fn disconnect_without_confirmation_reaches_disconnected_after_deadline() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_snapshot(client_snapshot("Connected", None));
    engine.refresh();
    assert_eq!(engine.snapshot().state, VpnState::Connected);
    engine.take_events();

    gpclient.set_gpclient_disconnect_result(Ok(()));
    engine.disconnect();
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);
    let epoch = engine.connection.operation_epoch();

    engine
        .connection
        .backdate_disconnect(DISCONNECT_TIMEOUT + Duration::from_millis(1));
    engine.check_disconnect_timeout();

    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
    assert!(!engine.snapshot().has_child);
    assert_ne!(engine.connection.operation_epoch(), epoch);
    let events = engine.take_events();
    assert!(events.contains(&EngineEvent::Disconnected));

    engine.handle_worker(WorkerMessage::GpclientDisconnected(epoch, Ok(())));
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);
}

struct BlockingDisconnectBackend {
    snapshot: Mutex<Snapshot>,
    entered: Arc<AtomicBool>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl VpnBackend for BlockingDisconnectBackend {
    fn kind(&self) -> Backend {
        Backend::Gpclient
    }
    fn is_installed(&self) -> bool {
        true
    }
    fn snapshot(&self) -> Snapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
    fn connect(
        &self,
        _portal: &str,
        _username: &str,
        _control: Arc<crate::connection::AuthControl>,
    ) -> Result<Vec<String>, BackendError> {
        Err(BackendError::unsupported("test backend"))
    }
    fn disconnect(&self) -> Result<Vec<String>, BackendError> {
        Err(BackendError::unsupported("test backend"))
    }
    fn gpclient_disconnect(&self) -> Result<(), BackendError> {
        self.entered.store(true, Ordering::SeqCst);
        let (lock, ready) = &*self.release;
        let mut released = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while !*released {
            released = ready
                .wait(released)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        Ok(())
    }
}

#[test]
fn blocking_backend_disconnect_does_not_freeze_the_timeout() {
    let entered = Arc::new(AtomicBool::new(false));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let gpclient = Arc::new(BlockingDisconnectBackend {
        snapshot: Mutex::new(client_snapshot("Connected", None)),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let official = Arc::new(FakeBackend::new(Backend::Official).with_installed(false));
    let mut engine =
        Engine::with_backends(config_with("gpclient"), BackendSet::new(official, gpclient));
    engine.connection.reset(VpnState::Connected);
    engine.snapshot.state = VpnState::Connected;
    engine.take_events();

    let started = Instant::now();
    engine.disconnect();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert_eq!(engine.snapshot().state, VpnState::Disconnecting);

    let deadline = Instant::now() + Duration::from_secs(1);
    while !entered.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(entered.load(Ordering::SeqCst));

    engine
        .connection
        .backdate_disconnect(DISCONNECT_TIMEOUT + Duration::from_millis(1));
    engine.check_disconnect_timeout();
    assert_eq!(engine.snapshot().state, VpnState::Disconnected);

    {
        let (lock, ready) = &*release;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        ready.notify_all();
    }
}

struct CountStopper(Arc<AtomicUsize>);

impl ChildStopper for CountStopper {
    fn request_stop(&self) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst);
        true
    }
}

struct StopControlledChild {
    stop: Arc<CountStopper>,
}

impl ManagedChild for StopControlledChild {
    fn pid(&self) -> u32 {
        4242
    }
    fn take_stdin(&mut self) -> Option<Box<dyn std::io::Write + Send>> {
        None
    }
    fn take_stdout(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        None
    }
    fn take_stderr(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        None
    }
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        Ok(None)
    }
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        Err(std::io::Error::other(
            "stop-controlled test child has no exit status",
        ))
    }
    fn terminate(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        Ok(None)
    }
    fn is_grouped(&self) -> bool {
        true
    }
    fn stop_control(&self) -> Option<Arc<dyn ChildStopper>> {
        Some(Arc::clone(&self.stop) as Arc<dyn ChildStopper>)
    }
}

fn start_stop_controlled_child(
    engine: &mut Engine,
    gpclient: &Arc<FakeBackend>,
) -> Arc<AtomicUsize> {
    let stops = Arc::new(AtomicUsize::new(0));
    let child = StopControlledChild {
        stop: Arc::new(CountStopper(Arc::clone(&stops))),
    };
    let target = engine
        .config
        .connect_target(ConnectMode::Gateway, None)
        .expect("connect target");
    engine.pending_connect_target = Some(target);
    gpclient.set_gpclient_start(Ok(GpclientStart::Running(Box::new(child))));
    engine.start_gpclient("cookie".to_string());
    stops
}

#[test]
fn stop_for_quit_stops_helper_child_without_backend_disconnect() {
    let (mut engine, official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let stops = start_stop_controlled_child(&mut engine, &gpclient);

    engine.stop_for_quit();
    engine.stop_for_quit();

    assert_eq!(stops.load(Ordering::SeqCst), 1);
    assert!(!gpclient.calls().iter().any(|call| matches!(
        call,
        FakeCall::GpclientDisconnect | FakeCall::DisconnectDetached
    )));
    assert!(official.calls().is_empty());
}

#[test]
fn stop_for_quit_cancels_active_authentication() {
    let (mut engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    let (_epoch, control) = engine.connection.begin_auth();
    // u32::MAX is rejected by the signal guard, so this only checks the control state.
    assert!(!control.register_child(u32::MAX));
    engine.sync_state();
    engine.take_events();

    engine.stop_for_quit();
    engine.stop_for_quit();

    assert!(control.is_cancelled());
    assert_eq!(control.pid(), 0);
    assert!(gpclient.calls().contains(&FakeCall::DisconnectDetached));
}

#[test]
fn stop_for_quit_spawns_detached_disconnect_without_the_helper() {
    for backend in [Backend::Gpclient, Backend::Official] {
        let (mut engine, official, gpclient) = test_engine_with_fakes(backend);
        official.set_disconnect_detached_result(Ok(()));
        gpclient.set_disconnect_detached_result(Ok(()));

        engine.stop_for_quit();

        let called = if backend == Backend::Gpclient {
            gpclient.calls().contains(&FakeCall::DisconnectDetached)
                && !official.calls().contains(&FakeCall::DisconnectDetached)
        } else {
            official.calls().contains(&FakeCall::DisconnectDetached)
                && !gpclient.calls().contains(&FakeCall::DisconnectDetached)
        };
        assert!(called, "{backend:?}");
        assert!(!gpclient.calls().contains(&FakeCall::GpclientDisconnect));
        assert!(!gpclient.calls().contains(&FakeCall::Disconnect));
        assert!(!official.calls().contains(&FakeCall::Disconnect));
    }
}

#[test]
fn quit_stop_handle_does_not_wait_for_the_engine() {
    let (engine, _official, gpclient) = test_engine_with_fakes(Backend::Gpclient);
    gpclient.set_disconnect_detached_result(Ok(()));
    let handle = engine.quit_stop_handle();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = release_rx.recv();
        drop(engine);
    });

    let started = Instant::now();
    handle.stop();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(gpclient.calls().contains(&FakeCall::DisconnectDetached));

    release_tx.send(()).expect("release engine thread");
    worker.join().expect("engine thread");
}
