// Uses `gdbus monitor` (GLib) so no D-Bus crate is needed; missing services simply never report.
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;
use std::thread;

use crate::platform::linux::uplink;
use crate::platform::{
    command_exists, CommandRunner, LinuxCommandRunner, ManagedChild, SpawnSpec, SpawnStdio,
    SystemEvent, SystemEventSink, SystemEventSource, SystemEventWatch, SystemEventsUnavailable,
};

const GDBUS: &str = "gdbus";
const LOGIND_DEST: &str = "org.freedesktop.login1";
const LOGIND_OBJECT_PATH: &str = "/org/freedesktop/login1";
const PREPARE_FOR_SLEEP: &str = "org.freedesktop.login1.Manager.PrepareForSleep";
const SOURCE_NETWORK: &str = "network interfaces";
const SOURCE_SLEEP: &str = "logind sleep/resume";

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
        let uplink = uplink::spawn(Arc::clone(&sink));
        let mut sources = Vec::new();
        if uplink.is_some() {
            sources.push(SOURCE_NETWORK);
        }

        let mut children: Vec<Box<dyn ManagedChild>> = Vec::new();
        if command_exists(Path::new(GDBUS)) {
            let spec = SpawnSpec::new(GDBUS)
                .args([
                    "monitor",
                    "--system",
                    "--dest",
                    LOGIND_DEST,
                    "--object-path",
                    LOGIND_OBJECT_PATH,
                ])
                .stdin(SpawnStdio::Null)
                .stdout(SpawnStdio::Piped)
                .stderr(SpawnStdio::Null);
            if let Ok(mut child) = self.commands.spawn(&spec) {
                if let Some(stdout) = child.take_stdout() {
                    let sink = Arc::clone(&sink);
                    let spawned = thread::Builder::new()
                        .name("portalis-system-events".to_string())
                        .spawn(move || {
                            for line in BufReader::new(stdout).lines() {
                                let Ok(line) = line else {
                                    break;
                                };
                                if let Some(event) = parse_signal(&line) {
                                    sink(event);
                                }
                            }
                        });
                    if spawned.is_ok() {
                        children.push(child);
                        sources.push(SOURCE_SLEEP);
                    }
                }
            }
        }

        if sources.is_empty() {
            return Err(SystemEventsUnavailable {
                message: "could not start the network monitor or the gdbus sleep monitor"
                    .to_string(),
            });
        }
        Ok(SystemEventWatch::new(sources, move || {
            if let Some(monitor) = uplink {
                monitor.stop();
            }
            for mut child in children {
                let _ = child.terminate();
            }
        }))
    }
}

fn parse_signal(line: &str) -> Option<SystemEvent> {
    let arguments = signal_arguments(line, PREPARE_FOR_SLEEP)?;
    match arguments.trim_start_matches('(').split(',').next()?.trim() {
        "true" => Some(SystemEvent::Suspending),
        "false" => Some(SystemEvent::Resumed),
        _ => None,
    }
}

fn signal_arguments<'a>(line: &'a str, member: &str) -> Option<&'a str> {
    let index = line.find(member)?;
    let rest = line[index + member.len()..].trim();
    rest.starts_with('(').then_some(rest)
}

#[cfg(test)]
mod tests;
