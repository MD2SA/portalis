//! Off-thread owner of the shared connection engine.
//!

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use portalis_vpn::config::Config;
use portalis_vpn::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use portalis_vpn::model::VpnState;
use portalis_vpn::platform::{LinuxSystemEvents, SystemEvent, SystemEventSource, SystemEventWatch};

/// Fast enough to follow a sign-in or tunnel transition.
const ACTIVE_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Slow enough to stay cheap while idle.
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);
// Only pumps queued events; the backend is still polled at the normal cadence.
const BUSY_EVENT_INTERVAL: Duration = Duration::from_millis(250);
// A backend poll can block for seconds; after this the thread is detached instead of freezing the
// UI.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// Full backend poll cadence for the current state.
fn poll_interval(state: VpnState) -> Duration {
    if state.is_active() {
        ACTIVE_POLL_INTERVAL
    } else {
        IDLE_POLL_INTERVAL
    }
}

fn event_interval(state: VpnState) -> Duration {
    if state.is_busy() {
        BUSY_EVENT_INTERVAL
    } else {
        poll_interval(state)
    }
}

// Deliberately not `Debug`: the password variants carry secret bytes.
/// Everything the GUI can ask the engine to do.
#[derive(Clone)]
enum HomeCommand {
    Connect,
    Disconnect,
    CancelAuth,
    SubmitSudo(Vec<u8>),
    SubmitVpnPassword(Vec<u8>),
    Retry,
    SwitchGateway(String),
    ExtendSession,
    ClearCredentials,
    ClearCredentialsAndRetry,
    CancelReconnect,
    System(SystemEvent),
    ReplaceConfig(Box<Config>),
    Refresh,
    Stop,
}

/// One consistent view of the engine after a poll, command or event pump.
#[derive(Debug, Clone)]
pub(crate) struct WorkerUpdate {
    pub(crate) snapshot: EngineSnapshot,
    /// Purpose of the currently open sudo prompt, if any.
    pub(crate) sudo_purpose: Option<SudoPurpose>,
    pub(crate) events: Vec<EngineEvent>,
}

/// Messages sent from the engine thread back to the view.
#[derive(Debug, Clone)]
pub(crate) enum WorkerMessage {
    Update(Box<WorkerUpdate>),
    CommandFailed(String),
    Notice(String),
}

/// Sender half plus the receive side the view drains on its UI timer.
pub(crate) struct WorkerHandle {
    commands: Sender<HomeCommand>,
    messages: Receiver<WorkerMessage>,
    // Lets Drop join a prompt shutdown without blocking on a long backend call.
    stopped: Receiver<()>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Move an already constructed engine onto its own thread.
    pub(crate) fn spawn(engine: Engine) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (message_tx, message_rx) = mpsc::channel();
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let events_tx = command_tx.clone();
        let join = thread::Builder::new()
            .name("portalis-engine".to_string())
            .spawn(move || {
                run_worker(engine, command_rx, events_tx, message_tx);
                // Only reached when the loop ends; a detached thread that is
                // still in a backend call never sends this.
                let _ = stopped_tx.send(());
            })
            .expect("spawn portalis engine worker");

        Self {
            commands: command_tx,
            messages: message_rx,
            stopped: stopped_rx,
            join: Some(join),
        }
    }

    pub(crate) fn connect(&self) {
        self.send(HomeCommand::Connect);
    }

    pub(crate) fn disconnect(&self) {
        self.send(HomeCommand::Disconnect);
    }

    pub(crate) fn cancel_auth(&self) {
        self.send(HomeCommand::CancelAuth);
    }

    /// Hand the password to the engine worker and forget the local copy as soon as it is queued.
    pub(crate) fn submit_sudo(&self, password: Vec<u8>) {
        if let Err(error) = self.commands.send(HomeCommand::SubmitSudo(password)) {
            if let HomeCommand::SubmitSudo(mut bytes) = error.0 {
                bytes.fill(0);
            }
        }
    }

    /// Hand a VPN username/password sign-in password to the engine worker.
    pub(crate) fn submit_vpn_password(&self, password: Vec<u8>) {
        if let Err(error) = self.commands.send(HomeCommand::SubmitVpnPassword(password)) {
            if let HomeCommand::SubmitVpnPassword(mut bytes) = error.0 {
                bytes.fill(0);
            }
        }
    }

    pub(crate) fn refresh(&self) {
        self.send(HomeCommand::Refresh);
    }

    pub(crate) fn retry(&self) {
        self.send(HomeCommand::Retry);
    }

    pub(crate) fn switch_gateway(&self, host: String) {
        self.send(HomeCommand::SwitchGateway(host));
    }

    pub(crate) fn extend_session(&self) {
        self.send(HomeCommand::ExtendSession);
    }

    pub(crate) fn clear_credentials(&self, retry: bool) {
        self.send(if retry {
            HomeCommand::ClearCredentialsAndRetry
        } else {
            HomeCommand::ClearCredentials
        });
    }

    pub(crate) fn cancel_reconnect(&self) {
        self.send(HomeCommand::CancelReconnect);
    }

    /// Replace the engine's config after a save or reload in Settings.
    pub(crate) fn replace_config(&self, config: Config) {
        self.send(HomeCommand::ReplaceConfig(Box::new(config)));
    }

    pub(crate) fn try_recv(&self) -> Option<WorkerMessage> {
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

struct SystemWatcher {
    events: Sender<HomeCommand>,
    watch: Option<SystemEventWatch>,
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
        HomeCommand::SubmitVpnPassword(password) => {
            if let Err(error) = engine.submit_vpn_password(password) {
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
