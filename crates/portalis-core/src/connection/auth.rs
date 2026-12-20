use crate::platform::{ProcessControl, Signal};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthCancelReason {
    User,
    Timeout,
}

pub struct AuthControl {
    pid: AtomicU32,
    cancelled: AtomicBool,
    worker: AtomicBool,
    process_control: Option<Arc<dyn ProcessControl>>,
}

impl AuthControl {
    pub(crate) fn new() -> Self {
        Self {
            pid: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            worker: AtomicBool::new(false),
            process_control: None,
        }
    }

    pub(crate) fn with_process_control(process_control: Arc<dyn ProcessControl>) -> Self {
        Self {
            pid: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
            worker: AtomicBool::new(false),
            process_control: Some(process_control),
        }
    }

    pub(super) fn mark_worker(&self) {
        self.worker.store(true, Ordering::SeqCst);
    }

    pub(super) fn has_worker(&self) -> bool {
        self.worker.load(Ordering::SeqCst)
    }

    pub(crate) fn register_child(&self, pid: u32) -> bool {
        self.pid.store(pid, Ordering::SeqCst);
        self.cancelled.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn pid(&self) -> u32 {
        self.pid.load(Ordering::Relaxed)
    }

    pub(crate) fn complete(&self) {
        self.pid.store(0, Ordering::SeqCst);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub(crate) fn cancel(&self) -> Option<u32> {
        self.cancelled.store(true, Ordering::SeqCst);
        let pid = self.pid.swap(0, Ordering::SeqCst);
        (pid > 0).then_some(pid)
    }

    pub(crate) fn cancel_now(&self) -> Option<u32> {
        let pid = self.cancel()?;
        if let Some(control) = self.process_control.as_ref() {
            let _ = control.signal_pid(pid, Signal::Term);
        }
        Some(pid)
    }
}
