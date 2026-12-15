//! Suspend/resume and network-availability events over the system D-Bus.
//!
//! Uses `gdbus monitor` (shipped with GLib on practically every desktop) so
//! no D-Bus crate is needed:
//!
//! - logind `org.freedesktop.login1.Manager.PrepareForSleep(bool)` gives
//!   [`SystemEvent::Suspending`] / [`SystemEvent::Resumed`];
//! - NetworkManager `StateChanged(uint32)` entering `CONNECTED_GLOBAL` (70)
//!   gives [`SystemEvent::NetworkUp`].
//!
//! Either service may be missing (no NetworkManager, no logind); a monitor
//! for an absent name simply never reports. Without `gdbus` the watcher is
//! unavailable and callers keep running without these reconnects.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;
use std::thread;

use crate::platform::{
    command_exists, CommandRunner, LinuxCommandRunner, ManagedChild, SpawnSpec, SpawnStdio,
    SystemEvent, SystemEventSink, SystemEventSource, SystemEventWatch, SystemEventsUnavailable,
};

const GDBUS: &str = "gdbus";
/// NetworkManager `NM_STATE_CONNECTED_GLOBAL`.
const NM_STATE_CONNECTED_GLOBAL: u32 = 70;

struct Monitor {
    label: &'static str,
    dest: &'static str,
    object_path: &'static str,
}

const MONITORS: [Monitor; 2] = [
    Monitor {
        label: "logind sleep/resume",
        dest: "org.freedesktop.login1",
        object_path: "/org/freedesktop/login1",
    },
    Monitor {
        label: "NetworkManager connectivity",
        dest: "org.freedesktop.NetworkManager",
        object_path: "/org/freedesktop/NetworkManager",
    },
];

/// [`SystemEventSource`] backed by `gdbus monitor --system`.
pub struct LinuxSystemEvents {
    commands: Arc<dyn CommandRunner>,
}

impl LinuxSystemEvents {
    pub fn new() -> Self {
        Self::with_runner(Arc::new(LinuxCommandRunner::new()))
    }

    pub fn with_runner(commands: Arc<dyn CommandRunner>) -> Self {
        Self { commands }
    }
}

impl Default for LinuxSystemEvents {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemEventSource for LinuxSystemEvents {
    fn watch(&self, sink: SystemEventSink) -> Result<SystemEventWatch, SystemEventsUnavailable> {
        if !command_exists(Path::new(GDBUS)) {
            return Err(SystemEventsUnavailable {
                message: "gdbus not found; suspend/network reconnect is unavailable".to_string(),
            });
        }
        let mut children: Vec<Box<dyn ManagedChild>> = Vec::new();
        let mut sources = Vec::new();
        for monitor in &MONITORS {
            let spec = SpawnSpec::new(GDBUS)
                .args([
                    "monitor",
                    "--system",
                    "--dest",
                    monitor.dest,
                    "--object-path",
                    monitor.object_path,
                ])
                .stdin(SpawnStdio::Null)
                .stdout(SpawnStdio::Piped)
                .stderr(SpawnStdio::Null);
            let Ok(mut child) = self.commands.spawn(&spec) else {
                continue;
            };
            let Some(stdout) = child.take_stdout() else {
                continue;
            };
            let sink = Arc::clone(&sink);
            let spawned = thread::Builder::new()
                .name("gp-system-events".to_string())
                .spawn(move || {
                    let mut parser = SignalParser::default();
                    for line in BufReader::new(stdout).lines() {
                        let Ok(line) = line else {
                            break;
                        };
                        if let Some(event) = parser.parse(&line) {
                            sink(event);
                        }
                    }
                });
            if spawned.is_ok() {
                children.push(child);
                sources.push(monitor.label);
            }
        }
        if children.is_empty() {
            return Err(SystemEventsUnavailable {
                message: "could not start gdbus monitors on the system bus".to_string(),
            });
        }
        Ok(SystemEventWatch::new(sources, move || {
            for mut child in children {
                let _ = child.terminate();
            }
        }))
    }
}

/// Line parser for `gdbus monitor` signal output, e.g.
///
/// ```text
/// /org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (true,)
/// /org/freedesktop/NetworkManager: org.freedesktop.NetworkManager.StateChanged (uint32 70,)
/// ```
#[derive(Debug, Default)]
pub struct SignalParser {
    network_state: Option<u32>,
}

impl SignalParser {
    pub fn parse(&mut self, line: &str) -> Option<SystemEvent> {
        if let Some(arguments) =
            signal_arguments(line, "org.freedesktop.login1.Manager.PrepareForSleep")
        {
            return match arguments.trim_start_matches('(').split(',').next()?.trim() {
                "true" => Some(SystemEvent::Suspending),
                "false" => Some(SystemEvent::Resumed),
                _ => None,
            };
        }
        if let Some(arguments) =
            signal_arguments(line, "org.freedesktop.NetworkManager.StateChanged")
        {
            let state = arguments
                .trim_start_matches('(')
                .split(',')
                .next()?
                .trim()
                .trim_start_matches("uint32")
                .trim()
                .parse::<u32>()
                .ok()?;
            let previous = self.network_state.replace(state);
            if state == NM_STATE_CONNECTED_GLOBAL && previous != Some(NM_STATE_CONNECTED_GLOBAL) {
                return Some(SystemEvent::NetworkUp);
            }
        }
        None
    }
}

fn signal_arguments<'a>(line: &'a str, member: &str) -> Option<&'a str> {
    let index = line.find(member)?;
    let rest = line[index + member.len()..].trim();
    rest.starts_with('(').then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_logind_sleep_and_resume() {
        let mut parser = SignalParser::default();
        assert_eq!(
            parser.parse(
                "/org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (true,)"
            ),
            Some(SystemEvent::Suspending)
        );
        assert_eq!(
            parser.parse(
                "/org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (false,)"
            ),
            Some(SystemEvent::Resumed)
        );
        assert_eq!(
            parser.parse("Monitoring signals on object /org/freedesktop/login1"),
            None
        );
    }

    #[test]
    fn network_up_fires_once_per_transition_to_global() {
        let mut parser = SignalParser::default();
        let line = |state: u32| {
            format!(
                "/org/freedesktop/NetworkManager: org.freedesktop.NetworkManager.StateChanged (uint32 {state},)"
            )
        };
        assert_eq!(parser.parse(&line(20)), None);
        assert_eq!(parser.parse(&line(70)), Some(SystemEvent::NetworkUp));
        assert_eq!(parser.parse(&line(70)), None);
        assert_eq!(parser.parse(&line(50)), None);
        assert_eq!(parser.parse(&line(70)), Some(SystemEvent::NetworkUp));
        assert_eq!(parser.parse("garbage StateChanged (uint32 x,)"), None);
    }

    #[test]
    fn watch_without_gdbus_degrades_gracefully_or_stops_cleanly() {
        let events = LinuxSystemEvents::new();
        let sink: SystemEventSink = Arc::new(|_| {});
        match events.watch(sink) {
            Ok(watch) => {
                assert!(!watch.sources.is_empty());
                drop(watch);
            }
            Err(error) => assert!(!error.message.is_empty()),
        }
    }
}
