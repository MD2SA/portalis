use super::*;
use crate::backend::VpnBackend;
use crate::connection::AuthControl;
use crate::platform::ChildStopper;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct QuitStop {
    state: Arc<Mutex<QuitStopState>>,
}

#[derive(Default)]
struct QuitStopState {
    helper: Option<Arc<dyn ChildStopper>>,
    backend: Option<Arc<dyn VpnBackend>>,
    auth: Option<Arc<AuthControl>>,
    stopped: bool,
}

impl QuitStop {
    pub(crate) fn arm(
        &self,
        helper: Option<Arc<dyn ChildStopper>>,
        backend: Option<Arc<dyn VpnBackend>>,
        auth: Option<Arc<AuthControl>>,
    ) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.helper = helper;
        state.backend = backend;
        state.auth = auth;
        state.stopped = false;
    }

    pub(crate) fn set_target(
        &self,
        helper: Option<Arc<dyn ChildStopper>>,
        backend: Option<Arc<dyn VpnBackend>>,
        auth: Option<Arc<AuthControl>>,
    ) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.helper = helper;
        state.backend = backend;
        state.auth = auth;
    }

    pub fn stop(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.stopped {
            return;
        }
        state.stopped = true;
        if let Some(auth) = state.auth.as_ref() {
            let _ = auth.cancel_now();
        }
        if let Some(helper) = state.helper.as_ref() {
            let _ = helper.request_stop();
        } else if let Some(backend) = state.backend.as_ref() {
            let _ = backend.disconnect_detached();
        }
    }
}

impl Engine {
    fn active_backend(&self) -> Option<Arc<dyn VpnBackend>> {
        match self.backend {
            Backend::Official => Some(Arc::clone(self.backends.official())),
            Backend::Gpclient => Some(Arc::clone(self.backends.gpclient())),
            Backend::None => None,
        }
    }

    pub(super) fn sync_quit_target(&self) {
        self.quit_stop.set_target(
            self.connection.stop_control(),
            self.active_backend(),
            self.connection.auth_control(),
        );
    }

    pub(super) fn arm_quit_stop(&self, helper: Option<Arc<dyn ChildStopper>>) {
        self.quit_stop.arm(
            helper,
            self.active_backend(),
            self.connection.auth_control(),
        );
    }

    pub fn quit_stop_handle(&self) -> QuitStop {
        self.quit_stop.clone()
    }

    pub fn stop_for_quit(&mut self) {
        self.sync_quit_target();
        self.quit_stop.stop();
    }
}
