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

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gp_tui::config::Config;
use gp_tui::engine::{Engine, EngineEvent, EngineSnapshot, SudoPurpose};
use gp_tui::model::VpnState;

/// Fast enough to follow a sign-in or tunnel transition.
pub const ACTIVE_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Slow enough to stay cheap while idle.
pub const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// While a gpauth/sudo worker is running, check its result channel often.
/// This only pumps queued events; the backend is still polled at the cadence
/// above.
const BUSY_EVENT_INTERVAL: Duration = Duration::from_millis(250);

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
    /// Swap in the config saved or reloaded by Settings. The engine keeps any
    /// live tunnel and rebuilds the config-derived snapshot around it.
    ReplaceConfig(Config),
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
}

/// Sender half plus the receive side the view drains on its UI timer.
pub struct WorkerHandle {
    commands: Sender<HomeCommand>,
    messages: Receiver<WorkerMessage>,
    join: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// Move an already constructed engine onto its own thread.
    pub fn spawn(engine: Engine) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (message_tx, message_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("gp-gui-engine".to_string())
            .spawn(move || run_worker(engine, command_rx, message_tx))
            .expect("spawn gp-gui engine worker");

        Self {
            commands: command_tx,
            messages: message_rx,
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

    /// Replace the engine's config after a save or reload in Settings.
    pub fn replace_config(&self, config: Config) {
        self.send(HomeCommand::ReplaceConfig(config));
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
        // Stop after the current backend call finishes, then join so a dropped
        // window never leaves an engine or its tunnel child behind.
        let _ = self.commands.send(HomeCommand::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run_worker(
    mut engine: Engine,
    commands: Receiver<HomeCommand>,
    messages: Sender<WorkerMessage>,
) {
    let mut next_poll = Instant::now();
    let mut next_events = Instant::now();

    loop {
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
                handle_command(&mut engine, command, &messages);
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
        HomeCommand::ReplaceConfig(config) => {
            engine.replace_config(config);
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
