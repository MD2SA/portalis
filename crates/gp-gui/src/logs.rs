//! Shared bounded log history and the standalone Logs window.
//!
//! One [`LogStore`] entity is created in `main` and shared by Home and Logs.
//! It holds two bounded rings:
//!
//! * **engine** – every engine event, state transition and local notice Home
//!   appends as it arrives. Home Details and Copy error read only this ring, so
//!   their content is unchanged by a chatty backend.
//! * **backend** – lines live-tailed from the backend's own log files
//!   (`gpclient.log`, the official agent's `PanGPA.log`). A background thread
//!   follows them incrementally with [`gp_tui::logtail::LogTailer`]; file paths
//!   come from the backend/platform layers via [`gp_tui::client::log_files`].
//!
//! Every entry carries a global sequence number, so the Logs window can show
//! both rings interleaved in arrival order and filter them by source, level and
//! a search string. Copy all and Export always pass through
//! [`gp_tui::redact::redact`] so cookies, passwords and tokens never leave the
//! app.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gp_tui::engine::EngineSnapshot;
use gp_tui::logtail::{LogTailer, TailNotice};
use gpui::prelude::*;
use gpui::{
    div, px, uniform_list, AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, Render, ScrollStrategy, Stateful, Subscription, Task, UniformListScrollHandle,
    Window,
};

use crate::theme;
use crate::ui;

/// Engine history cap. Home Details renders this ring as one text block.
pub const MAX_LOG_LINES: usize = 1000;
/// Backend file tail cap, kept separate so a noisy `gpclient` cannot evict
/// the engine timeline.
pub const MAX_BACKEND_LINES: usize = 4000;
/// How often the tail thread stats the followed files.
const TAIL_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// How often the UI drains lines the tail thread produced.
const TAIL_PUMP_INTERVAL: Duration = Duration::from_millis(250);
/// Timestamp column width in the Logs list.
const TIMESTAMP_WIDTH: f32 = 58.0;
/// Source badge column width.
const SOURCE_WIDTH: f32 = 64.0;
/// Row height of the virtualised list. Rows are single-line; the selected row
/// is shown in full in the detail strip.
const ROW_HEIGHT: f32 = 22.0;

/// Severity of one line. Ordered from least to most severe so filters can use
/// "this level or worse".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }

    /// Guess a level from free-form text. Explicit `ERROR`/`WARN`/`INFO`/
    /// `DEBUG`/`TRACE` tokens (env_logger, syslog style) win; otherwise common
    /// failure and warning words decide.
    pub fn classify(text: &str) -> Self {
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

    fn color(self) -> Hsla {
        match self {
            LogLevel::Error => theme::error(),
            LogLevel::Warn => theme::warning(),
            LogLevel::Info => theme::text(),
            LogLevel::Debug => theme::muted(),
        }
    }
}

/// Where a line came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogSource {
    /// Engine events, state transitions and local notices.
    Engine,
    /// A followed backend log file, by short label (`gpclient`, `PanGPA`).
    Backend(Arc<str>),
}

impl LogSource {
    pub fn label(&self) -> &str {
        match self {
            LogSource::Engine => "app",
            LogSource::Backend(label) => label,
        }
    }
}

/// One stamped log line. `at` is the receipt time (`HH:MM:SS`), not a time
/// parsed from the backend output, because gpclient lines are not reliably
/// timestamped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// Global arrival order across both rings.
    pub seq: u64,
    pub at: String,
    pub source: LogSource,
    pub level: LogLevel,
    pub text: String,
}

impl LogEntry {
    /// `HH:MM:SS [source] LEVEL text`, the export/copy line format.
    pub fn export_line(&self) -> String {
        format!(
            "{} [{}] {:<5} {}",
            self.at,
            self.source.label(),
            self.level.label(),
            self.text
        )
    }
}

/// Pure bounded rings plus follow state. Kept free of GPUI so the append, cap,
/// merge and follow rules are unit-testable without a window.
#[derive(Debug)]
pub struct LogBuffer {
    engine: VecDeque<LogEntry>,
    backend: VecDeque<LogEntry>,
    next_seq: u64,
    following: bool,
    /// Bumped on every mutation so [`LogStore::mutate`] can notify observers
    /// only when something actually changed, and so the Logs window can cache
    /// its filtered view.
    revision: u64,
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
    /// Number of engine entries (what Home Details shows).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.engine.len()
    }

    /// Whether the engine ring is empty.
    pub fn is_empty(&self) -> bool {
        self.engine.is_empty()
    }

    /// Engine entries, oldest first.
    #[cfg(test)]
    pub fn entries(&self) -> &VecDeque<LogEntry> {
        &self.engine
    }

    /// Lines across both rings.
    pub fn total_len(&self) -> usize {
        self.engine.len() + self.backend.len()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_following(&self) -> bool {
        self.following
    }

    /// Engine entries as `HH:MM:SS text` lines, newest last. Used by Home's
    /// Connection Details and Copy error.
    pub fn text(&self) -> String {
        self.engine
            .iter()
            .map(|entry| format!("{} {}", entry.at, entry.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Both rings merged in arrival order.
    pub fn merged(&self) -> Vec<&LogEntry> {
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

    /// Append an engine line with the current local receipt time and a level
    /// guessed from its text.
    pub fn push_now(&mut self, text: impl Into<String>) {
        self.push_at(gp_tui::clock::timestamp(), text);
    }

    /// Append an engine line with an explicit level.
    pub fn push_engine_now(&mut self, level: LogLevel, text: impl Into<String>) {
        let at = gp_tui::clock::timestamp();
        self.push_lines(&at, LogSource::Engine, Some(level), text.into().lines());
    }

    /// Append one engine message at an explicit receipt time. Embedded newlines
    /// are split into separate entries so every list row is one line.
    pub fn push_at(&mut self, at: impl Into<String>, text: impl Into<String>) {
        let at = at.into();
        let text = text.into();
        self.push_lines(&at, LogSource::Engine, None, text.lines());
    }

    /// Append lines tailed from a backend log file.
    pub fn push_backend_lines<I, S>(&mut self, at: &str, label: &Arc<str>, lines: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.push_lines(at, LogSource::Backend(label.clone()), None, lines);
    }

    fn push_lines<I, S>(&mut self, at: &str, source: LogSource, level: Option<LogLevel>, lines: I)
    where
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

    pub fn clear(&mut self) {
        if self.engine.is_empty() && self.backend.is_empty() {
            return;
        }
        self.engine.clear();
        self.backend.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn set_following(&mut self, following: bool) {
        if self.following == following {
            return;
        }
        self.following = following;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Flip follow and return the new state so the caller can jump to the
    /// bottom when auto-follow is re-enabled.
    pub fn toggle_follow(&mut self) -> bool {
        self.set_following(!self.following);
        self.following
    }
}

/// Which sources the Logs window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SourceFilter {
    #[default]
    All,
    Engine,
    Backend,
}

impl SourceFilter {
    fn next(self) -> Self {
        match self {
            SourceFilter::All => SourceFilter::Engine,
            SourceFilter::Engine => SourceFilter::Backend,
            SourceFilter::Backend => SourceFilter::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            SourceFilter::All => "All sources",
            SourceFilter::Engine => "App events",
            SourceFilter::Backend => "Backend logs",
        }
    }
}

/// Search text plus source and minimum-level filters for the Logs window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogFilter {
    pub query: String,
    pub source: SourceFilter,
    /// Show this level or worse; `None` shows everything.
    pub min_level: Option<LogLevel>,
}

impl LogFilter {
    pub fn is_active(&self) -> bool {
        !self.query.trim().is_empty()
            || self.source != SourceFilter::All
            || self.min_level.is_some()
    }

    /// Case-insensitive search over the text and the source label.
    pub fn matches(&self, entry: &LogEntry) -> bool {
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
    pub fn describe(&self) -> String {
        let mut parts = vec![self.source.label().to_string()];
        parts.push(level_filter_label(self.min_level).to_string());
        if !self.query.trim().is_empty() {
            parts.push(format!("search \"{}\"", self.query.trim()));
        }
        parts.join(" · ")
    }
}

fn next_level_filter(level: Option<LogLevel>) -> Option<LogLevel> {
    match level {
        None => Some(LogLevel::Info),
        Some(LogLevel::Debug) | Some(LogLevel::Info) => Some(LogLevel::Warn),
        Some(LogLevel::Warn) => Some(LogLevel::Error),
        Some(LogLevel::Error) => None,
    }
}

fn level_filter_label(level: Option<LogLevel>) -> &'static str {
    match level {
        None => "All levels",
        Some(LogLevel::Debug) => "Debug+",
        Some(LogLevel::Info) => "Info+",
        Some(LogLevel::Warn) => "Warnings+",
        Some(LogLevel::Error) => "Errors only",
    }
}

/// Build the redacted export/copy document: a header with app version,
/// platform, export time, filter and the shared connection context (the same
/// builder Copy error uses), then one line per entry.
pub fn format_export<'a>(
    context: Option<&str>,
    filter: &LogFilter,
    exported_at: &str,
    entries: impl IntoIterator<Item = &'a LogEntry>,
) -> String {
    let lines: Vec<String> = entries.into_iter().map(LogEntry::export_line).collect();
    let mut out = String::new();
    out.push_str(&format!("gp-tui v{} log export\n", gp_tui::VERSION));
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
    gp_tui::redact::redact(&out)
}

/// Status of one followed backend file, shown in the footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailSource {
    pub label: Arc<str>,
    pub path: PathBuf,
    pub status: TailStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailStatus {
    Waiting,
    Following,
    Missing,
    Error(String),
}

/// Messages from the tail thread.
enum TailMessage {
    Lines { index: usize, lines: Vec<String> },
    Notice { index: usize, notice: TailNotice },
    Error { index: usize, error: String },
}

/// Start the background follower for `files`. The thread stops on its own
/// once the receiver is dropped.
fn spawn_tail_thread(files: Vec<PathBuf>) -> Receiver<TailMessage> {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("gp-gui-log-tail".to_string())
        .spawn(move || run_tail_thread(files, tx));
    if let Err(error) = spawned {
        eprintln!("gp-gui: could not start the log tail thread: {error}");
    }
    rx
}

fn run_tail_thread(files: Vec<PathBuf>, tx: Sender<TailMessage>) {
    let mut tailers: Vec<LogTailer> = files.into_iter().map(LogTailer::new).collect();
    let mut last_error: Vec<Option<String>> = vec![None; tailers.len()];
    loop {
        for (index, tailer) in tailers.iter_mut().enumerate() {
            let message = match tailer.poll() {
                Ok(update) => {
                    last_error[index] = None;
                    for notice in update.notices {
                        if tx.send(TailMessage::Notice { index, notice }).is_err() {
                            return;
                        }
                    }
                    if update.lines.is_empty() {
                        continue;
                    }
                    TailMessage::Lines {
                        index,
                        lines: update.lines,
                    }
                }
                Err(error) => {
                    let error = error.to_string();
                    if last_error[index].as_deref() == Some(error.as_str()) {
                        continue;
                    }
                    last_error[index] = Some(error.clone());
                    TailMessage::Error { index, error }
                }
            };
            if tx.send(message).is_err() {
                return;
            }
        }
        thread::sleep(TAIL_POLL_INTERVAL);
    }
}

/// GPUI entity wrapper around [`LogBuffer`]. Home and Logs share one clone;
/// mutating through [`Self::mutate`] notifies every observer, so another window
/// sees a Clear or a Pause immediately.
#[derive(Default)]
pub struct LogStore {
    buffer: LogBuffer,
    /// Latest engine snapshot, published by Home, for export headers.
    snapshot: Option<EngineSnapshot>,
    sources: Vec<TailSource>,
    tail_task: Option<Task<()>>,
}

impl LogStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start following every backend log file. Safe to call more than once;
    /// only the first call starts the thread.
    pub fn start_tailing(&mut self, cx: &mut Context<Self>) {
        if self.tail_task.is_some() {
            return;
        }
        let files = gp_tui::client::log_files();
        self.sources = files
            .iter()
            .map(|file| TailSource {
                label: Arc::from(file.label.as_str()),
                path: file.path.clone(),
                status: TailStatus::Waiting,
            })
            .collect();
        let receiver = spawn_tail_thread(files.into_iter().map(|file| file.path).collect());
        self.tail_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TAIL_PUMP_INTERVAL).await;
            let mut messages = Vec::new();
            let disconnected = loop {
                match receiver.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            if !messages.is_empty()
                && this
                    .update(cx, |store, cx| store.apply_tail(messages, cx))
                    .is_err()
            {
                break;
            }
            if disconnected {
                break;
            }
        }));
    }

    fn apply_tail(&mut self, messages: Vec<TailMessage>, cx: &mut Context<Self>) {
        let at = gp_tui::clock::timestamp();
        for message in messages {
            match message {
                TailMessage::Lines { index, lines } => {
                    let Some(source) = self.sources.get(index) else {
                        continue;
                    };
                    let label = source.label.clone();
                    self.buffer.push_backend_lines(&at, &label, lines);
                }
                TailMessage::Notice { index, notice } => {
                    let Some(source) = self.sources.get_mut(index) else {
                        continue;
                    };
                    let file = source
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let marker = match notice {
                        TailNotice::Opened => None,
                        TailNotice::Truncated => Some(format!(
                            "— {file} was truncated; following from the start —"
                        )),
                        TailNotice::Rotated => {
                            Some(format!("— {file} was rotated; following the new file —"))
                        }
                        TailNotice::Missing => None,
                    };
                    let had_file = source.status == TailStatus::Following;
                    source.status = if notice == TailNotice::Missing {
                        TailStatus::Missing
                    } else {
                        TailStatus::Following
                    };
                    let marker = marker.or_else(|| {
                        (notice == TailNotice::Missing && had_file)
                            .then(|| format!("— {file} was removed; waiting for it to return —"))
                    });
                    let label = source.label.clone();
                    if let Some(marker) = marker {
                        self.buffer.push_lines(
                            &at,
                            LogSource::Backend(label),
                            Some(LogLevel::Info),
                            [marker],
                        );
                    }
                }
                TailMessage::Error { index, error } => {
                    if let Some(source) = self.sources.get_mut(index) {
                        source.status = TailStatus::Error(error);
                    }
                }
            }
        }
        // Status-only changes do not bump the buffer revision but still need
        // a repaint of the footer.
        cx.notify();
    }

    /// Run a mutation and notify observers only when the buffer actually
    /// changed.
    pub fn mutate<R>(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut LogBuffer) -> R,
    ) -> R {
        let revision = self.buffer.revision;
        let result = update(&mut self.buffer);
        if revision != self.buffer.revision {
            cx.notify();
        }
        result
    }

    /// Publish the latest engine snapshot for export headers. Does not notify:
    /// nothing renders it directly.
    pub fn set_snapshot(&mut self, snapshot: EngineSnapshot) {
        self.snapshot = Some(snapshot);
    }

    pub fn buffer(&self) -> &LogBuffer {
        &self.buffer
    }

    pub fn sources(&self) -> &[TailSource] {
        &self.sources
    }

    /// Connection context block for export headers.
    pub fn report_context(&self) -> Option<String> {
        self.snapshot
            .as_ref()
            .map(crate::home::format_report_context)
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn is_following(&self) -> bool {
        self.buffer.is_following()
    }

    pub fn text(&self) -> String {
        self.buffer.text()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackTone {
    Info,
    Success,
    Warning,
}

impl FeedbackTone {
    fn color(self) -> Hsla {
        match self {
            FeedbackTone::Info => theme::accent(),
            FeedbackTone::Success => theme::success(),
            FeedbackTone::Warning => theme::warning(),
        }
    }
}

/// One-line feedback for copy/clear/export actions. Deliberately ephemeral;
/// the log lines themselves are the durable state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Feedback {
    text: String,
    tone: FeedbackTone,
}

impl Feedback {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: FeedbackTone::Info,
        }
    }

    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: FeedbackTone::Success,
        }
    }

    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: FeedbackTone::Warning,
        }
    }
}

/// Filtered view cached per buffer revision and filter.
struct FilteredView {
    revision: u64,
    filter: LogFilter,
    entries: Rc<Vec<LogEntry>>,
}

pub struct LogsView {
    store: Entity<LogStore>,
    scroll: UniformListScrollHandle,
    root_focus: FocusHandle,
    search_focus: FocusHandle,
    /// Cursor position in the search text, in chars.
    query_cursor: usize,
    filter: LogFilter,
    view: Option<FilteredView>,
    /// Sequence number of the row shown in full in the detail strip.
    selected: Option<u64>,
    feedback: Option<Feedback>,
    exporting: bool,
    /// Dropping the subscription stops repaints when the shared buffer changes.
    _store_subscription: Subscription,
}

fn byte_index(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map_or(text.len(), |(index, _)| index)
}

/// Insert at a char cursor; returns the new cursor.
fn insert_at(text: &mut String, cursor: usize, insert: &str) -> usize {
    let cursor = cursor.min(text.chars().count());
    text.insert_str(byte_index(text, cursor), insert);
    cursor + insert.chars().count()
}

/// Delete the char before the cursor; returns the new cursor.
fn backspace_at(text: &mut String, cursor: usize) -> usize {
    let cursor = cursor.min(text.chars().count());
    if cursor == 0 {
        return 0;
    }
    text.remove(byte_index(text, cursor - 1));
    cursor - 1
}

/// Delete the char at the cursor.
fn delete_at(text: &mut String, cursor: usize) {
    if cursor < text.chars().count() {
        text.remove(byte_index(text, cursor));
    }
}

impl LogsView {
    pub fn new(store: Entity<LogStore>, cx: &mut Context<Self>) -> Self {
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());
        store.update(cx, |store, cx| store.start_tailing(cx));

        Self {
            store,
            scroll: UniformListScrollHandle::new(),
            root_focus: cx.focus_handle(),
            search_focus: cx.focus_handle(),
            query_cursor: 0,
            filter: LogFilter::default(),
            view: None,
            selected: None,
            feedback: None,
            exporting: false,
            _store_subscription: store_subscription,
        }
    }

    fn filtered(&mut self, cx: &mut Context<Self>) -> Rc<Vec<LogEntry>> {
        let buffer = self.store.read(cx).buffer();
        let revision = buffer.revision();
        if let Some(view) = &self.view {
            if view.revision == revision && view.filter == self.filter {
                return view.entries.clone();
            }
        }
        let entries: Vec<LogEntry> = buffer
            .merged()
            .into_iter()
            .filter(|entry| self.filter.matches(entry))
            .cloned()
            .collect();
        let entries = Rc::new(entries);
        self.view = Some(FilteredView {
            revision,
            filter: self.filter.clone(),
            entries: entries.clone(),
        });
        entries
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;
        if command && keystroke.key.eq_ignore_ascii_case("f") {
            window.focus(&self.search_focus, cx);
            cx.notify();
            return;
        }
        if keystroke.key == "escape" {
            window.remove_window();
        }
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;
        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    self.insert_query(&text);
                    cx.notify();
                }
                cx.stop_propagation();
            } else if keystroke.key == "backspace" {
                self.filter.query.clear();
                self.query_cursor = 0;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if keystroke.modifiers.alt {
            return;
        }
        match keystroke.key.as_str() {
            "escape" => {
                if self.filter.query.is_empty() {
                    window.focus(&self.root_focus, cx);
                } else {
                    self.filter.query.clear();
                    self.query_cursor = 0;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                self.query_cursor = backspace_at(&mut self.filter.query, self.query_cursor);
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                delete_at(&mut self.filter.query, self.query_cursor);
                cx.stop_propagation();
                cx.notify();
            }
            "left" => {
                let cursor = self.query_cursor.min(self.filter.query.chars().count());
                self.query_cursor = cursor.saturating_sub(1);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                let len = self.filter.query.chars().count();
                self.query_cursor = (self.query_cursor + 1).min(len);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.query_cursor = 0;
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.query_cursor = self.filter.query.chars().count();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" | "tab" => {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                if text.is_empty() {
                    return;
                }
                self.insert_query(&text);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn insert_query(&mut self, text: &str) {
        self.query_cursor = insert_at(&mut self.filter.query, self.query_cursor, text);
    }

    fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        let following = self
            .store
            .update(cx, |store, cx| store.mutate(cx, LogBuffer::toggle_follow));
        if following {
            // Follow was just re-enabled: jump to the newest line now instead
            // of waiting for the next append.
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.mutate(cx, LogBuffer::clear);
        });
        self.selected = None;
        self.feedback = Some(Feedback::info(
            "View cleared · new lines keep arriving; log files on disk are untouched",
        ));
        cx.notify();
    }

    fn export_text(&mut self, cx: &mut Context<Self>) -> (String, usize) {
        let entries = self.filtered(cx);
        let context = self.store.read(cx).report_context();
        let text = format_export(
            context.as_deref(),
            &self.filter,
            &gp_tui::clock::datetime(),
            entries.iter(),
        );
        (text, entries.len())
    }

    fn copy_all(&mut self, cx: &mut Context<Self>) {
        let (text, count) = self.export_text(cx);
        if count == 0 {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success(format!(
            "Copied {count} line(s) with context to the clipboard (secrets redacted)"
        )));
        cx.notify();
    }

    fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let Some(seq) = self.selected else {
            return;
        };
        let entries = self.filtered(cx);
        let Some(entry) = entries.iter().find(|entry| entry.seq == seq) else {
            return;
        };
        let text = gp_tui::redact::redact(&entry.export_line());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success("Copied the selected line (redacted)"));
        cx.notify();
    }

    /// Ask for a destination with the platform save dialog. When no dialog is
    /// available (no portal, headless) fall back to the XDG download
    /// directory and say where the file went.
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let (text, count) = self.export_text(cx);
        let file_name = format!("gp-tui-logs-{}.log", gp_tui::clock::file_stamp());
        let fallback_dir = gp_tui::client::download_dir();
        let start_dir = fallback_dir
            .clone()
            .filter(|dir| dir.is_dir())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let prompt = cx.prompt_for_new_path(&start_dir, Some(&file_name));
        self.exporting = true;
        self.feedback = Some(Feedback::info("Choose where to save the log…"));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (target, via_fallback) = match prompt.await {
                Ok(Ok(Some(path))) => (Some(path), false),
                // The user cancelled the dialog.
                Ok(Ok(None)) => (None, false),
                // No dialog available: save next to the user's downloads.
                Ok(Err(_)) | Err(_) => (fallback_dir.map(|dir| dir.join(&file_name)), true),
            };
            let result = match &target {
                Some(path) => {
                    let path = path.clone();
                    let text = text.clone();
                    Some(
                        cx.background_executor()
                            .spawn(async move { write_export(&path, &text) })
                            .await,
                    )
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.feedback = Some(match (target, result) {
                    (Some(path), Some(Ok(()))) if via_fallback => Feedback::success(format!(
                        "No save dialog available · saved {count} line(s) to {}",
                        path.display()
                    )),
                    (Some(path), Some(Ok(()))) => {
                        Feedback::success(format!("Saved {count} line(s) to {}", path.display()))
                    }
                    (Some(path), Some(Err(error))) => {
                        Feedback::warning(format!("Could not save {}: {error}", path.display()))
                    }
                    (None, _) if via_fallback => {
                        Feedback::warning("No save dialog and no download directory available")
                    }
                    _ => Feedback::info("Export cancelled"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn toolbar_button(
        id: &'static str,
        glyph: &'static str,
        label: String,
        enabled: bool,
        active: bool,
    ) -> Stateful<Div> {
        let tone = if !enabled {
            theme::muted().alpha(0.5)
        } else if active {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .h(px(28.0))
            .px(px(9.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if active {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(if active {
                theme::accent_soft()
            } else {
                theme::surface()
            })
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(tone)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .child(ui::icon(
                glyph,
                12.0,
                if enabled {
                    theme::muted()
                } else {
                    theme::muted().alpha(0.45)
                },
            ))
            .child(label)
    }

    fn header(shown: usize, total: usize, following: bool, filtered: bool) -> Div {
        let state = if following {
            "following new lines"
        } else {
            "paused · scroll position held"
        };
        let subtitle = if total == 0 {
            format!("No lines buffered · {state}")
        } else if filtered {
            format!("{shown} of {total} lines match · {state}")
        } else {
            format!("{total} lines buffered · {state}")
        };

        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(38.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .child(ui::icon("icons/file-text.svg", 19.0, theme::accent())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .line_height(px(22.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Logs"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(ui::icon_button(
                "logs-close",
                "icons/x.svg",
                false,
                |_, window, _| window.remove_window(),
            ))
    }

    fn search_box(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let focused = self.search_focus.is_focused(window);
        let query = self.filter.query.clone();
        let empty = query.is_empty();
        let split = byte_index(&query, self.query_cursor);
        let (before, after) = (query[..split].to_string(), query[split..].to_string());

        div()
            .id("logs-search")
            .h(px(28.0))
            .flex_1()
            .min_w(px(140.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if focused {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(theme::surface())
            .cursor_text()
            .track_focus(&self.search_focus)
            .on_key_down(cx.listener(Self::on_search_key))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.search_focus, cx);
                cx.notify();
            }))
            .child(ui::icon("icons/search.svg", 12.0, theme::muted()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(10.5))
                    .text_color(if empty { theme::muted() } else { theme::text() })
                    .child(if empty && !focused {
                        "Search logs (Ctrl+F)".to_string()
                    } else {
                        before
                    })
                    .when(focused, |this| {
                        this.child(div().w(px(1.5)).h(px(13.0)).bg(theme::accent()))
                    })
                    .when(!after.is_empty(), |this| this.child(after)),
            )
            .when(!empty, |this| {
                this.child(
                    div()
                        .id("logs-search-clear")
                        .flex_none()
                        .cursor_pointer()
                        .child(ui::icon("icons/x.svg", 11.0, theme::muted()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.query.clear();
                            this.query_cursor = 0;
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
            })
    }

    fn toolbar(
        &self,
        has_rows: bool,
        following: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let source = self.filter.source;
        let level = self.filter.min_level;
        div()
            .mt(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.search_box(window, cx))
                    .child(
                        Self::toolbar_button(
                            "logs-source",
                            "icons/server.svg",
                            source.label().to_string(),
                            true,
                            source != SourceFilter::All,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.source = this.filter.source.next();
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-level",
                            "icons/sliders-horizontal.svg",
                            level_filter_label(level).to_string(),
                            true,
                            level.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.min_level = next_level_filter(this.filter.min_level);
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Self::toolbar_button(
                            "logs-follow",
                            "icons/clock.svg",
                            if following { "Pause" } else { "Resume" }.to_string(),
                            true,
                            !following,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_follow(cx))),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-clear",
                            "icons/x.svg",
                            "Clear view".to_string(),
                            true,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Self::toolbar_button(
                            "logs-copy",
                            "icons/copy.svg",
                            "Copy all".to_string(),
                            has_rows,
                            false,
                        )
                        .when(has_rows, |this| {
                            this.on_click(cx.listener(|this, _, _, cx| this.copy_all(cx)))
                        }),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-export",
                            "icons/arrow-up-right.svg",
                            if self.exporting {
                                "Exporting…"
                            } else {
                                "Export…"
                            }
                            .to_string(),
                            !self.exporting,
                            false,
                        )
                        .when(!self.exporting, |this| {
                            this.on_click(cx.listener(|this, _, _, cx| this.export(cx)))
                        }),
                    ),
            )
    }

    fn feedback_banner(feedback: &Feedback) -> Div {
        let tone = feedback.tone.color();
        div()
            .mt(px(9.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(tone.alpha(0.30))
            .bg(tone.alpha(0.08))
            .text_size(px(10.5))
            .line_height(px(15.0))
            .text_color(tone)
            .child(ui::icon("icons/info.svg", 11.0, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(2)
                    .child(feedback.text.clone()),
            )
    }

    fn row(entry: &LogEntry, selected: bool) -> Div {
        let source_tone = match entry.source {
            LogSource::Engine => theme::accent(),
            LogSource::Backend(_) => theme::muted(),
        };
        div()
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .when(selected, |this| this.bg(theme::accent_soft()))
            .when(!selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .cursor_pointer()
            .child(
                div()
                    .w(px(TIMESTAMP_WIDTH))
                    .flex_none()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(entry.at.clone()),
            )
            .child(
                div()
                    .w(px(SOURCE_WIDTH))
                    .flex_none()
                    .truncate()
                    .text_size(px(9.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(source_tone)
                    .child(entry.source.label().to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(entry.level.color())
                    .child(entry.text.clone()),
            )
    }

    fn list(&self, entries: Rc<Vec<LogEntry>>, cx: &mut Context<Self>) -> Div {
        let selected = self.selected;
        let count = entries.len();
        // Long lines scroll horizontally; size the list from the widest row.
        let widest = entries
            .iter()
            .enumerate()
            .max_by_key(|(_, entry)| entry.text.chars().count())
            .map(|(index, _)| index);
        let list = uniform_list(
            "logs-list",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .filter_map(|index| entries.get(index))
                    .map(|entry| {
                        let seq = entry.seq;
                        Self::row(entry, selected == Some(seq))
                            .id(("log-row", seq))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = if this.selected == Some(seq) {
                                    None
                                } else {
                                    Some(seq)
                                };
                                cx.notify();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(widest)
        .size_full()
        .py(px(4.0));

        div()
            .mt(px(10.0))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(list)
    }

    fn detail(entry: &LogEntry, cx: &mut Context<Self>) -> Div {
        div()
            .mt(px(8.0))
            .px(px(12.0))
            .py(px(9.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child(format!(
                                "{} · {} · {}",
                                entry.at,
                                entry.source.label(),
                                entry.level.label()
                            )),
                    )
                    .child(
                        div()
                            .max_h(px(96.0))
                            .overflow_hidden()
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(entry.level.color())
                            .child(entry.text.clone()),
                    ),
            )
            .child(
                Self::toolbar_button(
                    "logs-copy-line",
                    "icons/copy.svg",
                    "Copy line".to_string(),
                    true,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_selected(cx))),
            )
    }

    fn empty_state(total: usize) -> Div {
        let (title, body) = if total == 0 {
            (
                "No log lines yet.",
                "Engine events appear here as the connection changes, and the backend's own \
                 log files are followed live as soon as they exist.",
            )
        } else {
            (
                "No lines match.",
                "Change the search text or the source and level filters to see more lines.",
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .items_center()
            .justify_center()
            .gap(px(9.0))
            .px(px(80.0))
            .text_center()
            .child(
                div()
                    .size(px(52.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .child(ui::icon("icons/file-text.svg", 24.0, theme::muted())),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(430.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(theme::muted())
                    .child(body),
            )
    }

    fn footer(following: bool, sources: &[TailSource]) -> Div {
        let tone = if following {
            theme::success()
        } else {
            theme::warning()
        };
        let state = if following {
            "Auto-scroll on"
        } else {
            "Paused"
        };
        let files = if sources.is_empty() {
            "No backend log files known".to_string()
        } else {
            sources
                .iter()
                .map(|source| {
                    let status = match &source.status {
                        TailStatus::Waiting => "starting".to_string(),
                        TailStatus::Following => "live".to_string(),
                        TailStatus::Missing => "not created yet".to_string(),
                        TailStatus::Error(error) => format!("error: {error}"),
                    };
                    format!("{} ({status})", tilde(&source.path))
                })
                .collect::<Vec<_>>()
                .join(" · ")
        };

        div()
            .mt(px(12.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme::divider())
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(ui::dot(5.0, tone))
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.5))
                    .text_color(tone)
                    .child(state),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(files),
            )
            .child(
                div()
                    .id("logs-back")
                    .h(px(30.0))
                    .px(px(12.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
                    .on_click(|_, window, _| window.remove_window())
                    .child("Back to Home"),
            )
    }
}

impl Render for LogsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self.filtered(cx);
        let (following, total, sources) = {
            let store = self.store.read(cx);
            (
                store.is_following(),
                store.buffer().total_len(),
                store.sources().to_vec(),
            )
        };
        let shown = entries.len();
        if following && shown > 0 {
            // Auto-scroll: keep the newest line visible whenever the buffer or
            // the window changes. Pause stops this until Resume is pressed.
            self.scroll
                .scroll_to_item(shown - 1, ScrollStrategy::Bottom);
        }
        let selected_entry = self
            .selected
            .and_then(|seq| entries.iter().find(|entry| entry.seq == seq).cloned());
        if selected_entry.is_none() {
            self.selected = None;
        }
        let feedback = self.feedback.clone();
        let body: AnyElement = if shown > 0 {
            self.list(entries, cx).into_any_element()
        } else {
            Self::empty_state(total).into_any_element()
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .px(px(20.0))
            .pt(px(16.0))
            .pb(px(14.0))
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(Self::header(
                shown,
                total,
                following,
                self.filter.is_active(),
            ))
            .child(self.toolbar(shown > 0, following, window, cx))
            .when_some(feedback, |this, feedback| {
                this.child(Self::feedback_banner(&feedback))
            })
            .child(body)
            .when_some(selected_entry, |this, entry| {
                this.child(Self::detail(&entry, cx))
            })
            .child(Self::footer(following, &sources))
    }
}

/// Write an export with owner-only permissions; it still contains host names
/// and user names even after secret redaction.
fn write_export(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    file.flush()
}

/// Shorten `$HOME/...` to `~/...` for the footer.
fn tilde(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend_label() -> Arc<str> {
        Arc::from("gpclient")
    }

    #[test]
    fn appends_are_stamped_and_capped_at_the_limit() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "first");
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.entries().front().unwrap().at, "10:00:00");

        for index in 0..MAX_LOG_LINES + 5 {
            buffer.push_at("10:00:01", format!("line {index}"));
        }

        assert_eq!(buffer.len(), MAX_LOG_LINES);
        assert_eq!(buffer.entries().front().unwrap().text, "line 5");
        assert_eq!(
            buffer.entries().back().unwrap().text,
            format!("line {}", MAX_LOG_LINES + 4)
        );
        assert!(buffer.entries().iter().all(|entry| entry.at == "10:00:01"));
    }

    #[test]
    fn backend_lines_have_their_own_cap_and_do_not_evict_engine_events() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "engine event");
        let label = backend_label();
        buffer.push_backend_lines(
            "10:00:01",
            &label,
            (0..MAX_BACKEND_LINES + 10).map(|index| format!("backend {index}")),
        );

        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.total_len(), 1 + MAX_BACKEND_LINES);
        assert_eq!(buffer.text(), "10:00:00 engine event");
        let merged = buffer.merged();
        assert_eq!(merged[0].text, "engine event");
        assert_eq!(merged[1].text, "backend 10");
    }

    #[test]
    fn merged_view_interleaves_sources_in_arrival_order() {
        let mut buffer = LogBuffer::default();
        let label = backend_label();
        buffer.push_at("10:00:00", "a");
        buffer.push_backend_lines("10:00:01", &label, ["b", "c"]);
        buffer.push_at("10:00:02", "d");
        buffer.push_backend_lines("10:00:03", &label, ["e"]);

        let texts: Vec<&str> = buffer
            .merged()
            .into_iter()
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(texts, vec!["a", "b", "c", "d", "e"]);
        assert_eq!(buffer.merged()[1].source.label(), "gpclient");
        assert_eq!(buffer.merged()[0].source, LogSource::Engine);
    }

    #[test]
    fn follow_defaults_on_and_toggles_without_dropping_lines() {
        let mut buffer = LogBuffer::default();
        assert!(buffer.is_following());

        buffer.push_at("10:00:00", "one");
        buffer.set_following(false);
        assert!(!buffer.is_following());
        buffer.push_at("10:00:01", "two");

        assert_eq!(buffer.len(), 2);
        assert!(!buffer.is_following());

        buffer.toggle_follow();
        assert!(buffer.is_following());
    }

    #[test]
    fn clear_empties_both_rings_and_keeps_follow_state() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "one");
        buffer.push_backend_lines("10:00:00", &backend_label(), ["two"]);
        buffer.set_following(false);
        buffer.clear();

        assert!(buffer.is_empty());
        assert_eq!(buffer.total_len(), 0);
        assert_eq!(buffer.text(), "");
        assert!(!buffer.is_following());
    }

    #[test]
    fn multiline_and_blank_lines_become_separate_entries() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "one\r\n\r\ntwo\n");

        let texts: Vec<&str> = buffer
            .entries()
            .iter()
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(texts, vec!["one", "two"]);
    }

    #[test]
    fn copy_text_includes_one_timestamp_per_line() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "one");
        buffer.push_at("10:00:01", "two");

        assert_eq!(buffer.text(), "10:00:00 one\n10:00:01 two");
    }

    #[test]
    fn levels_are_classified_from_tokens_and_words() {
        assert_eq!(
            LogLevel::classify("[2024-01-01T00:00:00Z ERROR gpclient] boom"),
            LogLevel::Error
        );
        assert_eq!(
            LogLevel::classify("[2024-01-01T00:00:00Z WARN gpclient] slow"),
            LogLevel::Warn
        );
        // An explicit INFO token beats words in the message.
        assert_eq!(
            LogLevel::classify("[.. INFO gpclient] retry after error"),
            LogLevel::Info
        );
        assert_eq!(LogLevel::classify("DEBUG tun setup"), LogLevel::Debug);
        assert_eq!(
            LogLevel::classify("gpclient exited: connection refused"),
            LogLevel::Error
        );
        assert_eq!(LogLevel::classify("sign-in timed out"), LogLevel::Warn);
        assert_eq!(LogLevel::classify("Tunnel connected"), LogLevel::Info);
    }

    #[test]
    fn explicit_engine_levels_are_kept() {
        let mut buffer = LogBuffer::default();
        buffer.push_engine_now(LogLevel::Error, "Error: x");
        buffer.push_engine_now(LogLevel::Info, "State → Connecting");
        let levels: Vec<LogLevel> = buffer.entries().iter().map(|entry| entry.level).collect();
        assert_eq!(levels, vec![LogLevel::Error, LogLevel::Info]);
    }

    #[test]
    fn search_cursor_editing() {
        let mut text = "abd".to_string();
        let cursor = insert_at(&mut text, 2, "c");
        assert_eq!((text.as_str(), cursor), ("abcd", 3));
        assert_eq!(backspace_at(&mut text, 1), 0);
        assert_eq!(text, "bcd");
        delete_at(&mut text, 1);
        assert_eq!(text, "bd");
        assert_eq!(backspace_at(&mut text, 0), 0);
        let mut text = "é".to_string();
        assert_eq!(insert_at(&mut text, 9, "x"), 2);
        assert_eq!(text, "éx");
    }

    #[test]
    fn filter_matches_search_source_and_level() {
        let mut buffer = LogBuffer::default();
        let label = backend_label();
        buffer.push_at("10:00:00", "Tunnel connected");
        buffer.push_backend_lines("10:00:01", &label, ["ERROR tls handshake", "INFO hello"]);
        let merged = buffer.merged();

        let all = LogFilter::default();
        assert!(!all.is_active());
        assert_eq!(merged.iter().filter(|e| all.matches(e)).count(), 3);

        let search = LogFilter {
            query: "  TLS ".to_string(),
            ..LogFilter::default()
        };
        assert!(search.is_active());
        assert_eq!(merged.iter().filter(|e| search.matches(e)).count(), 1);

        let by_source_label = LogFilter {
            query: "gpclient".to_string(),
            ..LogFilter::default()
        };
        assert_eq!(
            merged.iter().filter(|e| by_source_label.matches(e)).count(),
            2
        );

        let engine = LogFilter {
            source: SourceFilter::Engine,
            ..LogFilter::default()
        };
        assert_eq!(merged.iter().filter(|e| engine.matches(e)).count(), 1);

        let errors = LogFilter {
            min_level: Some(LogLevel::Error),
            ..LogFilter::default()
        };
        let matched: Vec<&str> = merged
            .iter()
            .filter(|e| errors.matches(e))
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(matched, vec!["ERROR tls handshake"]);
    }

    #[test]
    fn level_filter_cycles_back_to_all() {
        let mut level = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            level = next_level_filter(level);
            seen.push(level);
        }
        assert_eq!(
            seen,
            vec![
                Some(LogLevel::Info),
                Some(LogLevel::Warn),
                Some(LogLevel::Error),
                None
            ]
        );
        assert_eq!(SourceFilter::All.next().next().next(), SourceFilter::All);
    }

    #[test]
    fn export_has_header_context_and_redacted_lines() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "Tunnel connected");
        buffer.push_backend_lines(
            "10:00:01",
            &backend_label(),
            [
                "POST login.esp prelogin-cookie=SECRETVALUE&user=alice",
                "Authorization: Bearer abc.def.ghi",
            ],
        );
        let filter = LogFilter::default();
        let text = format_export(
            Some("State: Connected\nProfile: Work\n"),
            &filter,
            "2026-12-15 10:00:02",
            buffer.merged(),
        );

        assert!(text.starts_with(&format!("gp-tui v{} log export\n", gp_tui::VERSION)));
        assert!(text.contains("Exported: 2026-12-15 10:00:02"));
        assert!(text.contains("Filter: All sources · All levels"));
        assert!(text.contains("State: Connected\nProfile: Work\n"));
        assert!(text.contains("--- Log (3 line(s)) ---"));
        assert!(text.contains("10:00:00 [app] INFO  Tunnel connected"));
        assert!(text.contains("prelogin-cookie=[REDACTED]&user=alice"));
        assert!(text.contains("Authorization: [REDACTED]"));
        assert!(!text.contains("SECRETVALUE"));
        assert!(!text.contains("abc.def.ghi"));
    }

    #[test]
    fn export_without_context_says_so() {
        let text = format_export(None, &LogFilter::default(), "now", std::iter::empty());
        assert!(text.contains("Connection context: not available yet"));
        assert!(text.contains("--- Log (0 line(s)) ---"));
    }

    #[test]
    fn export_file_is_private_and_parent_is_created() {
        let dir = std::env::temp_dir().join(format!("gp-gui-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested/out.log");
        write_export(&path, "hello\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
