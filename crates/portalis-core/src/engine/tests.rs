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

mod auth;
mod cancellation;
mod connection;
mod reconnect;
mod session;
mod snapshot;
