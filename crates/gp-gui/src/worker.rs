//! Off-thread owner of the shared connection engine.
//!
//! GPUI renders on the main thread while [`Engine`] polls external commands and
//! drives its own `gpauth`/`gpclient`/sudo workers. The engine therefore lives
//! on a dedicated thread: the view sends [`HomeCommand`]s and receives
//! [`WorkerMessage`]s over two standard channels.
//!
//! The worker refreshes on the same 2s active / 5s idle cadence as the TUI. It
//! also pumps queued engine events more often while a connection operation is
//! busy, so a sudo failure or an early `gpclient` exit reaches the prompt
//! without waiting for the next full backend poll.
//!
//! When `session.reconnect_on_network_change` is enabled the worker also runs
//! the platform [`SystemEventSource`] (logind sleep/resume, NetworkManager
//! connectivity) and forwards its events to the engine through the same
//! command channel. Without a reachable bus the watcher is simply absent.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gp_tui::config::Config;
use gp_tui::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use gp_tui::model::VpnState;
use gp_tui::platform::{LinuxSystemEvents, SystemEvent, SystemEventSource, SystemEventWatch};

/// Fast enough to follow a sign-in or tunnel transition.
pub const ACTIVE_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Slow enough to stay cheap while idle.
pub const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// While a gpauth/sudo worker is running, check its result channel often.
/// This only pumps queued events; the backend is still polled at the cadence
/// above.
const BUSY_EVENT_INTERVAL: Duration = Duration::from_millis(250);
/// How long [`WorkerHandle::drop`] waits for the engine thread to acknowledge
/// `Stop`. A backend poll can block on an external command for seconds; after
/// this grace period the thread is detached instead of freezing the UI.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// Full backend poll cadence for the current state.
pub fn poll_interval(state: VpnState) -> Duration {
    if state.is_active() {
        ACTIVE_POLL_INTERVAL
    } else {
        IDLE_POLL_INTERVAL
    }
}

/// Event-pump cadence between full polls.
fn event_interval(state: VpnState) -> Duration {
    if state.is_busy() {
        BUSY_EVENT_INTERVAL
    } else {
        poll_interval(state)
    }
}

/// Everything the GUI can ask the engine to do.
///
/// Deliberately not `Debug`: the sudo variant carries the password bytes.
#[derive(Clone)]
pub enum HomeCommand {
    Connect,
    Disconnect,
    CancelAuth,
    SubmitSudo(Vec<u8>),
    /// Recovery: reconnect now (tears a tracked tunnel down first).
    Retry,
    /// Recovery: reconnect directly to this gateway host.
    #[allow(dead_code)] // For the gateway picker UI.
    SwitchGateway(String),
    /// Re-authenticate before the session expires (always a reconnect).
    ExtendSession,
    /// Remove cached sign-in data (the view confirms first).
    ClearCredentials,
    ClearCredentialsAndRetry,
    /// Stop a pending reconnect / auto-reconnect cycle.
    CancelReconnect,
    /// Forwarded platform suspend/resume/network event.
    System(SystemEvent),
    /// Swap in the config saved or reloaded by Settings. The engine keeps any
    /// live tunnel and rebuilds the config-derived snapshot around it.
    ReplaceConfig(Box<Config>),
    Refresh,
    Stop,
}

/// One consistent view of the engine after a poll, command or event pump.
#[derive(Debug, Clone)]
pub struct WorkerUpdate {
    pub snapshot: EngineSnapshot,
    /// Purpose of the currently open sudo prompt, if any.
    pub sudo_purpose: Option<SudoPurpose>,
    pub events: Vec<EngineEvent>,
}

/// Messages sent from the engine thread back to the view.
#[derive(Debug, Clone)]
pub enum WorkerMessage {
    Update(Box<WorkerUpdate>),
    /// The command was rejected before the engine could start it, e.g. an
    /// empty sudo password. The prompt stays open and shows this text.
    CommandFailed(String),
    /// Informational result of a worker-side action (credential clearing,
    /// event watcher status) for the Details sheet and the log.
    Notice(String),
}

/// Sender half plus the receive side the view drains on its UI timer.
pub struct WorkerHandle {
    commands: Sender<HomeCommand>,
    messages: Receiver<WorkerMessage>,
    /// Signalled by the engine thread just before it exits, so Drop can join a
    /// prompt shutdown without blocking on a long backend call.
    stopped: Receiver<()>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Move an already constructed engine onto its own thread.
    pub fn spawn(engine: Engine) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (message_tx, message_rx) = mpsc::channel();
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let events_tx = command_tx.clone();
        let join = thread::Builder::new()
            .name("gp-gui-engine".to_string())
            .spawn(move || {
                run_worker(engine, command_rx, events_tx, message_tx);
                // Only reached when the loop ends; a detached thread that is
                // still in a backend call never sends this.
                let _ = stopped_tx.send(());
            })
            .expect("spawn gp-gui engine worker");

        Self {
            commands: command_tx,
            messages: message_rx,
            stopped: stopped_rx,
            join: Some(join),
        }
    }

    pub fn connect(&self) {
        self.send(HomeCommand::Connect);
    }

    pub fn disconnect(&self) {
        self.send(HomeCommand::Disconnect);
    }

    pub fn cancel_auth(&self) {
        self.send(HomeCommand::CancelAuth);
    }

    /// Hand the password to the engine worker and forget the local copy as
    /// soon as it is queued. The engine zeroes the bytes after `sudo -S -v`.
    pub fn submit_sudo(&self, password: Vec<u8>) {
        if let Err(error) = self.commands.send(HomeCommand::SubmitSudo(password)) {
            if let HomeCommand::SubmitSudo(mut bytes) = error.0 {
                bytes.fill(0);
            }
        }
    }

    pub fn refresh(&self) {
        self.send(HomeCommand::Refresh);
    }

    pub fn retry(&self) {
        self.send(HomeCommand::Retry);
    }

    #[allow(dead_code)] // For the gateway picker UI.
    pub fn switch_gateway(&self, host: String) {
        self.send(HomeCommand::SwitchGateway(host));
    }

    pub fn extend_session(&self) {
        self.send(HomeCommand::ExtendSession);
    }

    pub fn clear_credentials(&self, retry: bool) {
        self.send(if retry {
            HomeCommand::ClearCredentialsAndRetry
        } else {
            HomeCommand::ClearCredentials
        });
    }

    pub fn cancel_reconnect(&self) {
        self.send(HomeCommand::CancelReconnect);
    }

    /// Replace the engine's config after a save or reload in Settings.
    pub fn replace_config(&self, config: Config) {
        self.send(HomeCommand::ReplaceConfig(Box::new(config)));
    }

    pub fn try_recv(&self) -> Option<WorkerMessage> {
        self.messages.try_recv().ok()
    }

    fn send(&self, command: HomeCommand) {
        let _ = self.commands.send(command);
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Ask the engine to stop, then only join if it can acknowledge within
        // the grace period. A `client::snapshot` call can block on an external
        // command; in that case detach instead of freezing window teardown.
        // The detached thread observes `Stop` after the call, drops `Engine`
        // (which terminates a tracked child), and exits on its own.
        let _ = self.commands.send(HomeCommand::Stop);
        if self.stopped.recv_timeout(SHUTDOWN_GRACE).is_ok() {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

/// Starts/stops the platform event watcher to follow the engine config.
struct SystemWatcher {
    events: Sender<HomeCommand>,
    watch: Option<SystemEventWatch>,
    /// Report "unavailable" once instead of on every config change.
    reported_unavailable: bool,
}

impl SystemWatcher {
    fn new(events: Sender<HomeCommand>) -> Self {
        Self {
            events,
            watch: None,
            reported_unavailable: false,
        }
    }

    /// Returns a log line when the watcher state changed.
    fn sync(&mut self, wanted: bool) -> Option<String> {
        match (wanted, self.watch.is_some()) {
            (true, false) => {
                // `Sender` is not `Sync`; the sink may run on several reader
                // threads, so guard it.
                let sender = Mutex::new(self.events.clone());
                let sink = Arc::new(move |event: SystemEvent| {
                    if let Ok(sender) = sender.lock() {
                        let _ = sender.send(HomeCommand::System(event));
                    }
                });
                match LinuxSystemEvents::new().watch(sink) {
                    Ok(watch) => {
                        let line = format!("Watching {}", watch.sources.join(" and "));
                        self.watch = Some(watch);
                        Some(line)
                    }
                    Err(error) if !self.reported_unavailable => {
                        self.reported_unavailable = true;
                        Some(error.message)
                    }
                    Err(_) => None,
                }
            }
            (false, true) => {
                self.watch = None;
                None
            }
            _ => None,
        }
    }
}

fn run_worker(
    mut engine: Engine,
    commands: Receiver<HomeCommand>,
    events: Sender<HomeCommand>,
    messages: Sender<WorkerMessage>,
) {
    let mut next_poll = Instant::now();
    let mut next_events = Instant::now();
    let mut watcher = SystemWatcher::new(events);
    let mut watcher_note = watcher.sync(engine.config().session.reconnect_on_network_change);

    loop {
        if let Some(note) = watcher_note.take() {
            let _ = messages.send(WorkerMessage::Notice(note));
        }
        let now = Instant::now();
        if now >= next_poll {
            engine.refresh();
            if !send_update(&messages, update_from(&mut engine)) {
                break;
            }
            next_poll = Instant::now() + poll_interval(engine.snapshot().state);
            next_events = Instant::now() + event_interval(engine.snapshot().state);
            continue;
        }

        if now >= next_events {
            let events = engine.take_events();
            if !events.is_empty() && !send_update(&messages, update_with(&mut engine, events)) {
                break;
            }
            next_events = Instant::now() + event_interval(engine.snapshot().state);
        }

        let wait = next_poll
            .min(next_events)
            .saturating_duration_since(Instant::now());
        match commands.recv_timeout(wait) {
            Ok(HomeCommand::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(command) => {
                let replaced = matches!(command, HomeCommand::ReplaceConfig(_));
                handle_command(&mut engine, command, &messages);
                if replaced {
                    watcher_note =
                        watcher.sync(engine.config().session.reconnect_on_network_change);
                }
                if !send_update(&messages, update_from(&mut engine)) {
                    break;
                }
                next_poll = Instant::now() + poll_interval(engine.snapshot().state);
                next_events = Instant::now() + event_interval(engine.snapshot().state);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn handle_command(engine: &mut Engine, command: HomeCommand, messages: &Sender<WorkerMessage>) {
    match command {
        HomeCommand::Connect => engine.connect(),
        HomeCommand::Disconnect => engine.disconnect(),
        HomeCommand::CancelAuth => engine.cancel_auth(),
        HomeCommand::SubmitSudo(password) => {
            if let Err(error) = engine.submit_sudo(password) {
                let _ = messages.send(WorkerMessage::CommandFailed(error));
            }
        }
        HomeCommand::Refresh => engine.refresh(),
        HomeCommand::Retry => engine.retry(),
        HomeCommand::SwitchGateway(host) => engine.switch_gateway(&host),
        HomeCommand::ExtendSession => engine.extend_session(),
        HomeCommand::ClearCredentials => {
            if let Err(error) = engine.clear_credentials() {
                let _ = messages.send(WorkerMessage::Notice(format!(
                    "Could not clear credentials: {error}"
                )));
            }
        }
        HomeCommand::ClearCredentialsAndRetry => engine.clear_credentials_and_retry(),
        HomeCommand::CancelReconnect => engine.cancel_reconnect(),
        HomeCommand::System(event) => engine.handle_system_event(event),
        HomeCommand::ReplaceConfig(config) => {
            engine.replace_config(*config);
            engine.refresh();
        }
        HomeCommand::Stop => {}
    }
}

fn update_from(engine: &mut Engine) -> WorkerUpdate {
    let events = engine.take_events();
    update_with(engine, events)
}

fn update_with(engine: &mut Engine, events: Vec<EngineEvent>) -> WorkerUpdate {
    WorkerUpdate {
        snapshot: engine.snapshot().clone(),
        sudo_purpose: engine.sudo_purpose(),
        events,
    }
}

fn send_update(messages: &Sender<WorkerMessage>, update: WorkerUpdate) -> bool {
    messages
        .send(WorkerMessage::Update(Box::new(update)))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polls_fast_while_active_and_slow_while_idle() {
        for state in [
            VpnState::Connected,
            VpnState::WaitingBrowser,
            VpnState::WaitingSudo,
            VpnState::Connecting,
            VpnState::Disconnecting,
        ] {
            assert_eq!(poll_interval(state), ACTIVE_POLL_INTERVAL, "{state:?}");
        }

        for state in [
            VpnState::Disconnected,
            VpnState::Error,
            VpnState::NoBackend,
            VpnState::Unknown,
        ] {
            assert_eq!(poll_interval(state), IDLE_POLL_INTERVAL, "{state:?}");
        }
    }

    #[test]
    fn pumps_events_faster_only_while_busy() {
        assert_eq!(event_interval(VpnState::WaitingSudo), BUSY_EVENT_INTERVAL);
        assert_eq!(
            event_interval(VpnState::WaitingBrowser),
            BUSY_EVENT_INTERVAL
        );
        assert_eq!(event_interval(VpnState::Connected), ACTIVE_POLL_INTERVAL);
        assert_eq!(event_interval(VpnState::Disconnected), IDLE_POLL_INTERVAL);
    }
}
