use portalis_core::backend::Backend;
use portalis_core::config::{AuthMethod, Config, ConnectionOptions};
use portalis_core::engine::{Engine, EngineEvent};
use portalis_core::failure::{Failure, FailureKind};
use portalis_core::vpn_state::VpnState;
use serde_json::Value;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub(super) const USERNAME: &str = "portalis-e2e";
pub(super) const PASSWORD: &str = "portalis-e2e-pass";
pub(super) const WRONG_PASSWORD: &str = "portalis-e2e-wrong";
pub(super) const EXPECTED_IP: &str = "10.99.0.2";
pub(super) const FAKE_DNS: &str = "10.99.0.53";
pub(super) const FAKE_ROUTE: &str = "10.99.0.0/24";
pub(super) const RESOLV_CONF: &str = "/etc/resolv.conf";
pub(super) const HELPER_PATH: &str = "/usr/libexec/portalis/portalis-helper";

pub(super) fn require_container_harness() {
    assert_eq!(
        env::var("PORTALIS_E2E_CONTAINER").as_deref(),
        Ok("1"),
        "run this test through packaging/tests/e2e/run.sh inside a container"
    );
}

pub(super) fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate lives under the repository root")
        .to_path_buf()
}

pub(super) fn fake_server_path() -> PathBuf {
    env::var_os("PORTALIS_E2E_FAKE_SERVER")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("packaging/tests/e2e/fake_gp_server.py"))
}

pub(super) fn tls_dir() -> PathBuf {
    env::var_os("PORTALIS_E2E_TLS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/opt/portalis-e2e/tls"))
}

pub(super) fn artifact_dir() -> PathBuf {
    let dir = env::var_os("PORTALIS_E2E_LOG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/portalis-e2e-logs"));
    fs::create_dir_all(&dir).expect("create e2e log directory");
    dir
}

pub(super) fn current_uid() -> u32 {
    let status = fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .expect("parse current uid")
}

pub(super) struct FakeServer {
    child: Child,
    pub(super) port: u16,
    log_path: PathBuf,
}

impl FakeServer {
    pub(super) fn start(name: &str) -> Self {
        Self::start_with_tls(name, "server.crt", "server.key")
    }

    pub(super) fn start_untrusted(name: &str) -> Self {
        Self::start_with_tls(name, "untrusted.crt", "untrusted.key")
    }

    pub(super) fn start_browser_sign_in(name: &str, idp: &str) -> Self {
        Self::start_with(
            name,
            "server.crt",
            "server.key",
            &["--sign-in", "browser", "--idp", idp],
        )
    }

    fn start_with_tls(name: &str, cert: &str, key: &str) -> Self {
        Self::start_with(name, cert, key, &[])
    }

    fn start_with(name: &str, cert: &str, key: &str, extra_args: &[&str]) -> Self {
        let log_path = artifact_dir().join(format!("{name}-fake-server.json"));
        let _ = fs::remove_file(&log_path);
        let tls = tls_dir();
        let python = env::var_os("PYTHON").unwrap_or_else(|| "python3".into());
        let mut child = Command::new(python)
            .arg("-u")
            .arg(fake_server_path())
            .arg("--cert")
            .arg(tls.join(cert))
            .arg("--key")
            .arg(tls.join(key))
            .arg("--log")
            .arg(&log_path)
            .args(extra_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start fake GlobalProtect server");
        let stdout = child.stdout.take().expect("fake server stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = tx.send(result);
        });
        let line = match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(line)) if !line.trim().is_empty() => line,
            Ok(Ok(_)) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("fake GlobalProtect server exited before printing its port");
            }
            Ok(Err(error)) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("fake GlobalProtect server port read failed: {error}");
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("fake GlobalProtect server startup timed out: {error}");
            }
        };
        let port: u16 = line
            .trim()
            .parse()
            .expect("fake GlobalProtect server printed a port");
        Self {
            child,
            port,
            log_path,
        }
    }

    pub(super) fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub(super) fn log_text(&self) -> String {
        fs::read_to_string(&self.log_path).unwrap_or_default()
    }

    pub(super) fn log(&self) -> Value {
        serde_json::from_str(&self.log_text()).unwrap_or(Value::Null)
    }

    pub(super) fn tunnel_metric(&self, key: &str) -> u64 {
        self.log()
            .get("tunnels")
            .and_then(|tunnels| tunnels.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    pub(super) fn request_count(&self, endpoint: &str, outcome: Option<&str>) -> usize {
        self.log()
            .get("requests")
            .and_then(Value::as_array)
            .map(|requests| {
                requests
                    .iter()
                    .filter(|request| {
                        request.get("endpoint").and_then(Value::as_str) == Some(endpoint)
                            && outcome.is_none_or(|expected| {
                                request.get("outcome").and_then(Value::as_str) == Some(expected)
                            })
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    pub(super) fn assert_log_has_no_secrets(&self) {
        let text = self.log_text();
        assert!(!text.contains(PASSWORD), "request log leaked the password");
        assert!(
            !text.contains(WRONG_PASSWORD),
            "request log leaked the wrong password"
        );
        assert!(
            !text.contains("authcookie="),
            "request log leaked an authentication cookie"
        );
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) fn e2e_options() -> ConnectionOptions {
    ConnectionOptions {
        auth_method: AuthMethod::Password,
        no_dtls: true,
        dpd_interval: Some(2),
        ..ConnectionOptions::default()
    }
}

pub(super) fn test_config_for_host(host: &str) -> Config {
    let mut config = Config::default();
    config
        .add_profile("e2e".to_string(), host.to_string())
        .expect("add e2e profile");
    config.set_username(USERNAME.to_string());
    config.set_backend("gpclient".to_string());
    config.set_options(e2e_options());
    config
}

pub(super) fn test_config(port: u16) -> Config {
    test_config_for_host(&format!("127.0.0.1:{port}"))
}

pub(super) fn gpclient_log_path() -> PathBuf {
    let cache = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    cache.join("portalis").join("gpclient.log")
}

pub(super) fn print_gpclient_output(label: &str) {
    let text = fs::read_to_string(gpclient_log_path()).unwrap_or_default();
    println!("--- gpclient output: {label} ---");
    for line in text.lines() {
        if line.contains(PASSWORD)
            || line.contains(WRONG_PASSWORD)
            || (line.contains("authcookie=") && !line.contains("redacted"))
        {
            println!("[redacted line]");
        } else {
            println!("{line}");
        }
    }
    println!("--- end gpclient output: {label} ---");
}

pub(super) fn wait_until(what: &str, timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            println!("TIMEOUT waiting for {what}");
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn read_resolv() -> Vec<u8> {
    fs::read(RESOLV_CONF).unwrap_or_default()
}

pub(super) fn resolv_contains(needle: &str) -> bool {
    String::from_utf8_lossy(&read_resolv()).contains(needle)
}

pub(super) fn tun_interfaces() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir("/sys/class/net")
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| {
                    name.strip_prefix("tun").is_some_and(|digits| {
                        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

pub(super) fn gpclient_pids() -> Vec<u32> {
    pids_named("gpclient")
}

pub(super) fn pids_named(process: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = fs::read_dir("/proc")
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter_map(|name| name.parse::<u32>().ok())
                .filter(|pid| {
                    fs::read_to_string(format!("/proc/{pid}/comm"))
                        .map(|comm| comm.trim() == process)
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    pids.sort();
    pids
}

pub(super) fn resolv_backups() -> Vec<PathBuf> {
    fs::read_dir("/var/run/vpnc")
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("resolv.conf-backup."))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn ip_output(args: &[&str]) -> String {
    let output = Command::new("ip")
        .args(args)
        .output()
        .expect("run ip command");
    String::from_utf8_lossy(&output.stdout).to_string()
}

pub(super) fn interface_ipv4(name: &str) -> String {
    ip_output(&["-4", "-o", "addr", "show", "dev", name])
}

pub(super) fn route_present() -> bool {
    ip_output(&["route", "show"]).contains(FAKE_ROUTE)
}

pub(super) fn wait_for_clean_tunnel(
    before_tun: &[String],
    original_resolv: &[u8],
    timeout: Duration,
) -> bool {
    wait_until("clean tunnel state", timeout, || {
        gpclient_pids().is_empty()
            && tun_interfaces() == before_tun
            && read_resolv() == original_resolv
            && resolv_backups().is_empty()
            && !route_present()
    })
}

pub(super) fn describe_cleanup(before_tun: &[String], original_resolv: &[u8]) -> String {
    format!(
        "gpclient={:?} tun={:?} expected_tun={:?} resolv={:?} expected_resolv={:?} backups={:?} fake_route={}",
        gpclient_pids(),
        tun_interfaces(),
        before_tun,
        String::from_utf8_lossy(&read_resolv()),
        String::from_utf8_lossy(original_resolv),
        resolv_backups(),
        route_present(),
    )
}

pub(super) struct Scenario {
    pub(super) engine: Engine,
    pub(super) seen: Vec<EngineEvent>,
}

impl Scenario {
    pub(super) fn new(port: u16) -> Self {
        Self::from_config(test_config(port))
    }

    pub(super) fn from_config(config: Config) -> Self {
        let mut engine = Engine::new(config);
        engine.refresh();
        assert_eq!(
            engine.backend(),
            Backend::Gpclient,
            "gpclient backend not detected: backend={:?} snapshot={:?}",
            engine.backend(),
            engine.snapshot()
        );
        assert!(
            engine.snapshot().installed,
            "gpclient backend is not installed"
        );
        Self {
            engine,
            seen: Vec::new(),
        }
    }

    pub(super) fn pump_once(&mut self) -> Vec<EngineEvent> {
        self.engine.refresh();
        let events = self.engine.take_events();
        for event in &events {
            println!("EVENT {event:?}");
            self.seen.push(event.clone());
        }
        events
    }

    pub(super) fn pump_until(
        &mut self,
        what: &str,
        timeout: Duration,
        mut done: impl FnMut(&Engine, &[EngineEvent]) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.pump_once();
            if done(&self.engine, &self.seen) {
                return true;
            }
            if Instant::now() >= deadline {
                println!("TIMEOUT waiting for {what}");
                println!("snapshot={:?}", self.engine.snapshot());
                return false;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    pub(super) fn request_password(&mut self) {
        self.engine.connect();
        let prompted =
            self.pump_until("password prompt", Duration::from_secs(5), |engine, seen| {
                engine.snapshot().state == VpnState::WaitingBrowser
                    && seen
                        .iter()
                        .any(|event| matches!(event, EngineEvent::PasswordRequired))
            });
        assert!(prompted, "engine did not request a VPN password");
    }

    pub(super) fn submit_password(&mut self, password: &str) {
        self.engine
            .submit_vpn_password(password.as_bytes().to_vec())
            .expect("submit VPN password");
    }

    pub(super) fn connect(&mut self, password: &str) {
        self.request_password();
        self.submit_password(password);
        let finished = self.pump_until("connect result", Duration::from_secs(30), |engine, _| {
            matches!(
                engine.snapshot().state,
                VpnState::Connected | VpnState::Error | VpnState::Disconnected
            )
        });
        assert!(finished, "connect timed out");
        let snapshot = self.engine.snapshot();
        assert_eq!(
            snapshot.state,
            VpnState::Connected,
            "connect failed: error={:?} snapshot={:?}",
            snapshot.error,
            snapshot
        );
    }

    pub(super) fn disconnect_to_disconnected(&mut self, timeout: Duration) -> Duration {
        let started = Instant::now();
        self.engine.disconnect();
        let disconnected = self.pump_until("Disconnected", timeout, |engine, _| {
            engine.snapshot().state == VpnState::Disconnected
        });
        assert!(
            disconnected,
            "disconnect did not reach Disconnected: snapshot={:?}",
            self.engine.snapshot()
        );
        started.elapsed()
    }

    pub(super) fn wait_error(&mut self, label: &str, timeout: Duration) -> Failure {
        let failed = self.pump_until(label, timeout, |engine, _| {
            engine.snapshot().state == VpnState::Error
        });
        print_gpclient_output(label);
        assert!(
            failed,
            "{label} did not reach an error: snapshot={:?}",
            self.engine.snapshot()
        );
        self.engine
            .snapshot()
            .error
            .clone()
            .unwrap_or_else(|| panic!("{label} reached Error without a failure"))
    }

    pub(super) fn assert_failure_kind(
        &self,
        failure: &Failure,
        allowed: &[FailureKind],
        label: &str,
    ) {
        println!(
            "{label} failure kind={:?} summary={} detail={}",
            failure.kind,
            failure.summary,
            failure.technical_text()
        );
        assert!(
            allowed.contains(&failure.kind),
            "{label} failure kind {:?} not in {allowed:?}: {}",
            failure.kind,
            failure.technical_text()
        );
    }
}
