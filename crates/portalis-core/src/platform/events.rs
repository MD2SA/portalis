use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEvent {
    Suspending,
    Resumed,
    NetworkUp,
    NetworkDown,
}

pub type SystemEventSink = Arc<dyn Fn(SystemEvent) + Send + Sync>;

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

pub struct SystemEventWatch {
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

// Network polling still works without gdbus, so callers only lose events when no source starts.
pub trait SystemEventSource: Send + Sync {
    fn watch(&self, sink: SystemEventSink) -> Result<SystemEventWatch, SystemEventsUnavailable>;
}
