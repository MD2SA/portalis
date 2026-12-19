use super::*;

/// Which sources the Logs window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SourceFilter {
    #[default]
    All,
    Engine,
    Backend,
}

impl SourceFilter {
    pub(super) fn next(self) -> Self {
        match self {
            SourceFilter::All => SourceFilter::Engine,
            SourceFilter::Engine => SourceFilter::Backend,
            SourceFilter::Backend => SourceFilter::All,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            SourceFilter::All => "All sources",
            SourceFilter::Engine => "App events",
            SourceFilter::Backend => "Backend logs",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LogFilter {
    pub(crate) query: String,
    pub(crate) source: SourceFilter,
    /// Show this level or worse; `None` shows everything.
    pub(crate) min_level: Option<LogLevel>,
}

impl LogFilter {
    pub(crate) fn is_active(&self) -> bool {
        !self.query.trim().is_empty()
            || self.source != SourceFilter::All
            || self.min_level.is_some()
    }

    /// Case-insensitive search over the text and the source label.
    pub(crate) fn matches(&self, entry: &LogEntry) -> bool {
        let source_ok = match self.source {
            SourceFilter::All => true,
            SourceFilter::Engine => entry.source == LogSource::Engine,
            SourceFilter::Backend => matches!(entry.source, LogSource::Backend(_)),
        };
        if !source_ok {
            return false;
        }
        if self.min_level.is_some_and(|min| entry.level < min) {
            return false;
        }
        let query = self.query.trim();
        if query.is_empty() {
            return true;
        }
        let query = query.to_lowercase();
        entry.text.to_lowercase().contains(&query)
            || entry.source.label().to_lowercase().contains(&query)
    }

    /// Human summary for export headers and the subtitle.
    pub(crate) fn describe(&self) -> String {
        let mut parts = vec![self.source.label().to_string()];
        parts.push(level_filter_label(self.min_level).to_string());
        if !self.query.trim().is_empty() {
            parts.push(format!("search \"{}\"", self.query.trim()));
        }
        parts.join(" · ")
    }
}

pub(super) fn next_level_filter(level: Option<LogLevel>) -> Option<LogLevel> {
    match level {
        None => Some(LogLevel::Info),
        Some(LogLevel::Debug) | Some(LogLevel::Info) => Some(LogLevel::Warn),
        Some(LogLevel::Warn) => Some(LogLevel::Error),
        Some(LogLevel::Error) => None,
    }
}

pub(super) fn level_filter_label(level: Option<LogLevel>) -> &'static str {
    match level {
        None => "All levels",
        Some(LogLevel::Debug) => "Debug+",
        Some(LogLevel::Info) => "Info+",
        Some(LogLevel::Warn) => "Warnings+",
        Some(LogLevel::Error) => "Errors only",
    }
}

/// Build the redacted export/copy document.
pub(crate) fn format_export<'a>(
    context: Option<&str>,
    filter: &LogFilter,
    exported_at: &str,
    entries: impl IntoIterator<Item = &'a LogEntry>,
) -> String {
    let lines: Vec<String> = entries.into_iter().map(LogEntry::export_line).collect();
    let mut out = String::new();
    out.push_str(&format!(
        "portalis v{} log export\n",
        portalis_core::VERSION
    ));
    out.push_str(&format!(
        "Platform: {}/{}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!("Exported: {exported_at}\n"));
    out.push_str(&format!("Filter: {}\n", filter.describe()));
    out.push_str("Secrets: cookies, passwords and tokens are redacted\n\n");
    match context {
        Some(context) => out.push_str(context),
        None => out.push_str("Connection context: not available yet\n"),
    }
    out.push_str(&format!("\n--- Log ({} line(s)) ---\n", lines.len()));
    for line in &lines {
        out.push_str(line);
        out.push('\n');
    }
    portalis_core::redact::redact(&out)
}
