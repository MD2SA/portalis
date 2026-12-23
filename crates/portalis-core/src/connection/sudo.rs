use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SudoAction {
    Connect,
    Disconnect,
    Quit,
}

pub struct SudoRequest {
    pub action: SudoAction,
    pub cookie: Option<String>,
}

pub(super) fn zero_cookie(cookie: &mut Option<String>) {
    if let Some(secret) = cookie.as_mut() {
        secret.zeroize();
    }
    *cookie = None;
}

impl Drop for SudoRequest {
    fn drop(&mut self) {
        zero_cookie(&mut self.cookie);
    }
}

impl Connection {
    pub(crate) fn begin_waiting_sudo(&mut self, action: SudoAction, cookie: Option<String>) {
        self.next_epoch();
        self.disconnect_started = None;
        self.phase = Phase::WaitingSudo { action, cookie };
    }

    pub(crate) fn begin_sudo_auth(&mut self) -> u64 {
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        self.sudo_epoch
    }

    pub(crate) fn is_current_sudo_auth(&self, epoch: u64) -> bool {
        self.sudo_epoch == epoch && matches!(self.phase, Phase::WaitingSudo { .. })
    }

    pub(crate) fn sudo_action(&self) -> Option<SudoAction> {
        match self.phase {
            Phase::WaitingSudo { action, .. } => Some(action),
            _ => None,
        }
    }

    pub(crate) fn cancel_sudo(&mut self) -> Option<SudoAction> {
        let mut request = self.take_sudo_request()?;
        self.sudo_epoch = self.sudo_epoch.wrapping_add(1);
        let action = request.action;
        zero_cookie(&mut request.cookie);
        Some(action)
    }

    pub(crate) fn take_sudo_request(&mut self) -> Option<SudoRequest> {
        let Phase::WaitingSudo { action, cookie } = &mut self.phase else {
            return None;
        };
        let action = *action;
        let cookie = cookie.take();
        self.next_epoch();
        self.phase = match action {
            SudoAction::Connect => {
                self.suppress_stale_polls();
                Phase::Disconnected
            }
            SudoAction::Disconnect | SudoAction::Quit => {
                // The tunnel is live again, so stop suppressing its polls.
                self.stop_suppression = None;
                Phase::Connected
            }
        };
        Some(SudoRequest { action, cookie })
    }
}
