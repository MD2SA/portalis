use super::*;
use zeroize::Zeroize;

pub(super) const PASSWORD_CAPACITY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PromptKind {
    Sudo,
    VpnPassword,
}

// Deliberately not `Debug`: a derived formatter would print the password.
#[derive(PartialEq, Eq)]
pub(super) struct SudoPrompt {
    pub(super) kind: PromptKind,
    pub(super) purpose: SudoPurpose,
    pub(super) password: String,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
}

impl SudoPrompt {
    pub(super) fn new(purpose: SudoPurpose) -> Self {
        Self {
            kind: PromptKind::Sudo,
            purpose,
            password: String::with_capacity(PASSWORD_CAPACITY),
            busy: false,
            error: None,
        }
    }

    fn vpn_password() -> Self {
        Self {
            kind: PromptKind::VpnPassword,
            purpose: SudoPurpose::Connect,
            password: String::with_capacity(PASSWORD_CAPACITY),
            busy: false,
            error: None,
        }
    }

    pub(super) fn add_text(&mut self, text: &str) -> bool {
        let start = self.password.len();
        self.password
            .extend(text.chars().filter(|ch| !ch.is_control()));
        self.password.len() != start
    }

    pub(super) fn take_password(&mut self) -> String {
        let password = std::mem::take(&mut self.password);
        self.password = String::with_capacity(PASSWORD_CAPACITY);
        password
    }
}

impl Drop for SudoPrompt {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PromptChange {
    None,
    Opened,
    Closed,
}

/// Engine events kept out of the immutable snapshot.
#[derive(Default)]
pub(super) struct HomeEvents {
    pub(super) prompt: Option<SudoPrompt>,
}

impl HomeEvents {
    pub(super) fn apply_update(
        &mut self,
        state: VpnState,
        sudo_purpose: Option<SudoPurpose>,
        events: &[EngineEvent],
        logs: &mut LogBuffer,
    ) -> PromptChange {
        let was_open = self.prompt.is_some();
        for event in events {
            self.apply_event(event, logs);
        }
        self.sync_prompt(state, sudo_purpose);

        match (was_open, self.prompt.is_some()) {
            (false, true) => PromptChange::Opened,
            (true, false) => PromptChange::Closed,
            _ => PromptChange::None,
        }
    }

    fn apply_event(&mut self, event: &EngineEvent, logs: &mut LogBuffer) {
        match event {
            EngineEvent::AuthStarted => {
                logs.push_now("Browser sign-in started");
            }
            EngineEvent::SudoRequired { purpose } => {
                let text = format!("sudo password required to {}", purpose.label());
                self.prompt = Some(SudoPrompt::new(*purpose));
                logs.push_now(text);
            }
            EngineEvent::PasswordRequired => {
                self.prompt = Some(SudoPrompt::vpn_password());
                logs.push_now("VPN password required");
            }
            EngineEvent::Connected => {
                self.prompt = None;
                logs.push_now("Tunnel connected");
            }
            EngineEvent::Disconnected => {
                self.prompt = None;
                logs.push_now("Disconnected");
            }
            EngineEvent::UserStop => {}
            EngineEvent::Error(failure) => {
                let message = failure.technical_text();
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.busy = false;
                    prompt.error = Some(message.to_string());
                }
                logs.push_engine_now(LogLevel::Error, format!("Error: {message}"));
            }
            EngineEvent::SudoAuthFailed(message) => {
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.busy = false;
                    prompt.error = Some(message.clone());
                }
                logs.push_engine_now(LogLevel::Error, format!("Error: {message}"));
            }
            EngineEvent::Log(line) => logs.push_now(line.clone()),
            EngineEvent::SessionExpiring { warning, .. } => {
                logs.push_now(format!("Session expires in about {}", warning.label()));
            }
            EngineEvent::ReconnectScheduled { attempt, delay, .. } => {
                logs.push_now(format!(
                    "Auto-reconnect attempt {attempt} in {}s",
                    delay.as_secs()
                ));
            }
            EngineEvent::Reconnecting { reason, .. } => {
                logs.push_now(format!("Reconnecting ({})", reason.label()));
            }
            EngineEvent::ReconnectGaveUp { attempts } => {
                logs.push_now(format!("Auto-reconnect gave up after {attempts} attempts"));
            }
            EngineEvent::ReconnectCancelled => logs.push_now("Pending reconnect cancelled"),
            EngineEvent::CredentialsCleared { removed, failed } => {
                logs.push_now(format!(
                    "Credentials cleared: {removed} removed, {failed} failed"
                ));
            }
            EngineEvent::StateChanged(state) => {
                let keep_vpn_password = *state == VpnState::WaitingBrowser
                    && self
                        .prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);
                if *state != VpnState::WaitingSudo && !keep_vpn_password {
                    self.prompt = None;
                }
                logs.push_engine_now(LogLevel::Info, format!("State → {}", state.label()));
            }
        }
    }

    // e.g. the GUI starts while authentication is already waiting; use `sudo_purpose` to open the prompt.
    fn sync_prompt(&mut self, state: VpnState, sudo_purpose: Option<SudoPurpose>) {
        if state != VpnState::WaitingSudo {
            let keep_vpn_password = state == VpnState::WaitingBrowser
                && self
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);
            if !keep_vpn_password {
                self.prompt = None;
            }
            return;
        }
        if let Some(purpose) = sudo_purpose {
            let replace = match self.prompt.as_mut() {
                Some(prompt) if prompt.kind == PromptKind::Sudo => {
                    prompt.purpose = purpose;
                    false
                }
                _ => true,
            };
            if replace {
                self.prompt = Some(SudoPrompt::new(purpose));
            }
        } else if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword)
        {
            self.prompt = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_buffers_are_preallocated_and_restored_after_submit() {
        let mut prompt = SudoPrompt::new(SudoPurpose::Connect);
        let capacity = prompt.password.capacity();
        assert!(capacity >= PASSWORD_CAPACITY);
        for _ in 0..PASSWORD_CAPACITY {
            assert!(prompt.add_text("a"));
        }
        assert_eq!(prompt.password.capacity(), capacity);
        assert_eq!(prompt.password.len(), PASSWORD_CAPACITY);

        let mut taken = prompt.take_password();
        assert_eq!(taken.len(), PASSWORD_CAPACITY);
        taken.zeroize();
        assert!(prompt.password.is_empty());
        assert!(prompt.password.capacity() >= PASSWORD_CAPACITY);
        assert!(SudoPrompt::vpn_password().password.capacity() >= PASSWORD_CAPACITY);
    }

    #[test]
    fn password_input_drops_control_characters() {
        let mut prompt = SudoPrompt::new(SudoPurpose::Connect);
        assert!(prompt.add_text("ab\ncd\tef"));
        assert_eq!(prompt.password, "abcdef");
        assert!(!prompt.add_text("\n\r\t"));
        assert_eq!(prompt.password, "abcdef");
    }
}
