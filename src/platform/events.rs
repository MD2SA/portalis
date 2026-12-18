use super::*;

/// Host event relevant to keeping a VPN session alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEvent {
    Suspending,
    Resumed,
    NetworkUp,
}

/// Callback receiving [`SystemEvent`]s on a watcher thread.
pub type SystemEventSink = Arc<dyn Fn(SystemEvent) + Send + Sync>;

/// Why a [`SystemEventSource`] cannot watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemEventsUnavailable {
    pub message: String,
}

impl fmt::Display for SystemEventsUnavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SystemEventsUnavailable {}

/// Live subscription; dropping it stops every watcher it started.
pub struct SystemEventWatch {
    /// Human-readable list of what is being watched (e.g. `logind sleep`).
    pub sources: Vec<&'static str>,
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl SystemEventWatch {
    pub fn new(sources: Vec<&'static str>, stop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            sources,
            stop: Some(Box::new(stop)),
        }
    }
}

impl fmt::Debug for SystemEventWatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SystemEventWatch")
            .field("sources", &self.sources)
            .finish_non_exhaustive()
    }
}

impl Drop for SystemEventWatch {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

// With no reachable event bus callers simply run without network/resume reconnects.
/// Suspend/resume and network-availability notifications.
pub trait SystemEventSource: Send + Sync {
    fn watch(&self, sink: SystemEventSink) -> Result<SystemEventWatch, SystemEventsUnavailable>;
}
