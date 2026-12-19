use super::*;

/// Engine history cap. Home Details renders this ring as one text block.
pub(crate) const MAX_LOG_LINES: usize = 1000;
/// Backend file tail cap, kept separate so a noisy `gpclient` cannot evict the engine timeline.
pub(crate) const MAX_BACKEND_LINES: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub(crate) fn label(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }

    /// Guess a level from free-form text.
    pub(crate) fn classify(text: &str) -> Self {
        let head: String = text.chars().take(64).collect();
        for token in head.split(|ch: char| !ch.is_ascii_alphabetic()) {
            match token {
                "ERROR" | "ERR" | "FATAL" | "CRITICAL" => return LogLevel::Error,
                "WARN" | "WARNING" => return LogLevel::Warn,
                "INFO" | "NOTICE" => return LogLevel::Info,
                "DEBUG" | "TRACE" => return LogLevel::Debug,
                _ => {}
            }
        }
        let lower = text.to_ascii_lowercase();
        const ERROR_WORDS: &[&str] = &[
            "error", "failed", "failure", "fatal", "panic", "denied", "refused",
        ];
        const WARN_WORDS: &[&str] = &["warn", "timed out", "timeout", "retry", "cancelled"];
        if ERROR_WORDS.iter().any(|word| lower.contains(word)) {
            LogLevel::Error
        } else if WARN_WORDS.iter().any(|word| lower.contains(word)) {
            LogLevel::Warn
        } else {
            LogLevel::Info
        }
    }

    pub(super) fn color(self) -> Hsla {
        match self {
            LogLevel::Error => theme::error(),
            LogLevel::Warn => theme::warning(),
            LogLevel::Info => theme::text(),
            LogLevel::Debug => theme::muted(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LogSource {
    Engine,
    Backend(Arc<str>),
}

impl LogSource {
    pub(crate) fn label(&self) -> &str {
        match self {
            LogSource::Engine => "app",
            LogSource::Backend(label) => label,
        }
    }
}

// `at` is receipt time, not parsed, because gpclient lines are not reliably timestamped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogEntry {
    /// Global arrival order across both rings.
    pub(crate) seq: u64,
    pub(crate) at: String,
    pub(crate) source: LogSource,
    pub(crate) level: LogLevel,
    pub(crate) text: String,
}

impl LogEntry {
    /// `HH:MM:SS [source] LEVEL text`, the export/copy line format.
    pub(crate) fn export_line(&self) -> String {
        format!(
            "{} [{}] {:<5} {}",
            self.at,
            self.source.label(),
            self.level.label(),
            self.text
        )
    }
}

/// Pure bounded rings plus follow state.
#[derive(Debug)]
pub(crate) struct LogBuffer {
    engine: VecDeque<LogEntry>,
    backend: VecDeque<LogEntry>,
    next_seq: u64,
    following: bool,
    pub(super) revision: u64,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self {
            engine: VecDeque::new(),
            backend: VecDeque::new(),
            next_seq: 0,
            following: true,
            revision: 0,
        }
    }
}

impl LogBuffer {
    pub(crate) fn is_empty(&self) -> bool {
        self.engine.is_empty()
    }

    pub(crate) fn total_len(&self) -> usize {
        self.engine.len() + self.backend.len()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn is_following(&self) -> bool {
        self.following
    }

    pub(crate) fn text(&self) -> String {
        self.engine
            .iter()
            .map(|entry| format!("{} {}", entry.at, entry.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn merged(&self) -> Vec<&LogEntry> {
        let mut out = Vec::with_capacity(self.total_len());
        let mut engine = self.engine.iter().peekable();
        let mut backend = self.backend.iter().peekable();
        loop {
            let take_engine = match (engine.peek(), backend.peek()) {
                (Some(a), Some(b)) => a.seq < b.seq,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            let next = if take_engine {
                engine.next()
            } else {
                backend.next()
            };
            out.extend(next);
        }
        out
    }

    /// Append an engine line with the current local receipt time and a level guessed from its text.
    pub(crate) fn push_now(&mut self, text: impl Into<String>) {
        self.push_at(portalis_vpn::clock::timestamp(), text);
    }

    /// Append an engine line with an explicit level.
    pub(crate) fn push_engine_now(&mut self, level: LogLevel, text: impl Into<String>) {
        let at = portalis_vpn::clock::timestamp();
        self.push_lines(&at, LogSource::Engine, Some(level), text.into().lines());
    }

    /// Append one engine message at an explicit receipt time.
    pub(crate) fn push_at(&mut self, at: impl Into<String>, text: impl Into<String>) {
        let at = at.into();
        let text = text.into();
        self.push_lines(&at, LogSource::Engine, None, text.lines());
    }

    /// Append lines tailed from a backend log file.
    pub(crate) fn push_backend_lines<I, S>(&mut self, at: &str, label: &Arc<str>, lines: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.push_lines(at, LogSource::Backend(label.clone()), None, lines);
    }

    pub(super) fn push_lines<I, S>(
        &mut self,
        at: &str,
        source: LogSource,
        level: Option<LogLevel>,
        lines: I,
    ) where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let (ring, cap) = match source {
            LogSource::Engine => (&mut self.engine, MAX_LOG_LINES),
            LogSource::Backend(_) => (&mut self.backend, MAX_BACKEND_LINES),
        };
        let mut added = false;
        for line in lines {
            let line = line.into();
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            if ring.len() >= cap {
                ring.pop_front();
            }
            ring.push_back(LogEntry {
                seq: self.next_seq,
                at: at.to_string(),
                source: source.clone(),
                level: level.unwrap_or_else(|| LogLevel::classify(line)),
                text: line.to_string(),
            });
            self.next_seq += 1;
            added = true;
        }
        if added {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub(crate) fn clear(&mut self) {
        if self.engine.is_empty() && self.backend.is_empty() {
            return;
        }
        self.engine.clear();
        self.backend.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn set_following(&mut self, following: bool) {
        if self.following == following {
            return;
        }
        self.following = following;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Flip follow and return the new state so the caller can jump to the bottom when auto-follow is re-enabled.
    pub(crate) fn toggle_follow(&mut self) -> bool {
        self.set_following(!self.following);
        self.following
    }
}
