use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use portalis_core::platform::InstallMethod;

use super::update_install::{error_detail, find_tool};

pub(super) mod app;

const ROOT_INSTALL_SCRIPT: &str = include_str!("backend_install/root_install.sh");
const AUTH_FAILED: &str = "Install authorization failed. Check polkit and try again.";
const MISSING_PKEXEC: &str = "pkexec is missing. Use the install guide instead.";

pub(crate) const QUIT_BLOCKED_NOTICE: &str = "Wait for the install to finish.";
pub(crate) const CANCELLED_NOTE: &str = "Install was cancelled.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
    Idle { note: Option<String> },
    Confirm { method: InstallMethod },
    Installing { method: InstallMethod },
    Failed { message: String },
    Done,
}

impl Default for State {
    fn default() -> Self {
        Self::Idle { note: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Poll {
    Unchanged,
    Done,
    Cancelled,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstallError {
    Cancelled,
    NotAuthorized,
    Failed(String),
}

pub(crate) struct Installer {
    state: State,
    receiver: Option<Receiver<Result<(), InstallError>>>,
}

impl Installer {
    pub(crate) fn new() -> Self {
        Self {
            state: State::Idle { note: None },
            receiver: None,
        }
    }

    pub(crate) fn snapshot(&self) -> State {
        self.state.clone()
    }

    pub(crate) fn request(&mut self, method: InstallMethod) {
        if self.receiver.is_some() || matches!(self.state, State::Installing { .. } | State::Done) {
            return;
        }
        self.state = State::Confirm { method };
    }

    pub(crate) fn cancel(&mut self) {
        if matches!(self.state, State::Confirm { .. }) {
            self.state = State::Idle { note: None };
        }
    }

    pub(crate) fn start(&mut self, method: InstallMethod) -> Result<(), String> {
        self.start_with(method, install)
    }

    fn start_with<F>(&mut self, method: InstallMethod, run: F) -> Result<(), String>
    where
        F: FnOnce(InstallMethod) -> Result<(), InstallError> + Send + 'static,
    {
        if self.receiver.is_some() || matches!(self.state, State::Installing { .. }) {
            return Ok(());
        }
        if !matches!(self.state, State::Confirm { method: confirmed } if confirmed == method) {
            return Err("Confirm the install first.".to_string());
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("portalis-backend-install".to_string())
            .spawn(move || {
                let _ = tx.send(run(method));
            })
            .map_err(|error| format!("Could not start the install: {error}"))?;
        self.receiver = Some(rx);
        self.state = State::Installing { method };
        Ok(())
    }

    pub(crate) fn fail(&mut self, message: String) {
        if self.receiver.is_none() && !matches!(self.state, State::Installing { .. }) {
            self.state = State::Failed { message };
        }
    }

    pub(crate) fn poll(&mut self) -> Poll {
        let Some(receiver) = self.receiver.take() else {
            return Poll::Unchanged;
        };
        match receiver.try_recv() {
            Ok(Ok(())) => {
                if !matches!(self.state, State::Installing { .. }) {
                    return Poll::Unchanged;
                }
                self.state = State::Done;
                Poll::Done
            }
            Ok(Err(InstallError::Cancelled)) => {
                if !matches!(self.state, State::Installing { .. }) {
                    return Poll::Unchanged;
                }
                self.state = State::Idle {
                    note: Some(CANCELLED_NOTE.to_string()),
                };
                Poll::Cancelled
            }
            Ok(Err(InstallError::NotAuthorized)) => self.fail_install(AUTH_FAILED.to_string()),
            Ok(Err(InstallError::Failed(message))) => self.fail_install(message),
            Err(TryRecvError::Empty) => {
                self.receiver = Some(receiver);
                Poll::Unchanged
            }
            Err(TryRecvError::Disconnected) => {
                self.fail_install("The install stopped unexpectedly.".to_string())
            }
        }
    }

    fn fail_install(&mut self, message: String) -> Poll {
        if !matches!(self.state, State::Installing { .. }) {
            return Poll::Unchanged;
        }
        self.state = State::Failed {
            message: message.clone(),
        };
        Poll::Failed { message }
    }
}

impl Default for Installer {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn pkexec_available() -> bool {
    find_tool("pkexec").is_some()
}

pub(crate) fn quit_blocked_by_install(state: &State) -> bool {
    matches!(state, State::Installing { .. })
}

pub(crate) fn confirmation(method: InstallMethod) -> &'static str {
    match method {
        InstallMethod::Arch => {
            "This installs globalprotect-openconnect. Your system will ask for your password."
        }
        InstallMethod::Ubuntu => {
            "This adds the yuezk PPA and installs globalprotect-openconnect. Your system will ask for your password."
        }
        InstallMethod::Fedora => {
            "This adds the yuezk/globalprotect-openconnect COPR and installs globalprotect-openconnect. Your system will ask for your password."
        }
    }
}

fn root_install_args(method: InstallMethod) -> Vec<OsString> {
    vec![
        OsString::from("/bin/sh"),
        OsString::from("-c"),
        OsString::from(ROOT_INSTALL_SCRIPT),
        OsString::from("portalis-install"),
        OsString::from(method.token()),
    ]
}

fn failure_message(method: InstallMethod, detail: &str) -> String {
    let detail = ["portalis-install: ", "error: ", "E: ", "Error: "]
        .iter()
        .find_map(|prefix| detail.strip_prefix(prefix))
        .unwrap_or(detail)
        .trim()
        .trim_end_matches('.');
    let mut message = if detail.is_empty() {
        "Install failed.".to_string()
    } else {
        format!("Install failed: {detail}.")
    };
    if method == InstallMethod::Arch {
        message.push_str(" Update your system with sudo pacman -Syu, then try again.");
    }
    message
}

fn classify_failure(method: InstallMethod, code: Option<i32>, detail: &str) -> InstallError {
    match code {
        Some(126) => InstallError::Cancelled,
        Some(127) => InstallError::NotAuthorized,
        _ => InstallError::Failed(failure_message(method, detail)),
    }
}

fn install(method: InstallMethod) -> Result<(), InstallError> {
    let pkexec =
        find_tool("pkexec").ok_or_else(|| InstallError::Failed(MISSING_PKEXEC.to_string()))?;
    // No time limit: Portalis cannot stop a root process, so it would report a failure mid-install.
    let output = Command::new(pkexec)
        .args(root_install_args(method))
        .stdin(Stdio::null())
        .output()
        .map_err(|error| InstallError::Failed(format!("Could not run pkexec: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = error_detail(&output);
    Err(classify_failure(method, output.status.code(), &detail))
}

#[cfg(test)]
mod tests;
