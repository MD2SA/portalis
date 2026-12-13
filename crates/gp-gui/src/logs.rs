//! Shared bounded log history and the standalone Logs window.
//!
//! One [`LogStore`] entity is created in `main` and shared by Home and Logs.
//! Home appends every engine log line and local notice as it arrives, stamped
//! with the local receipt time. Connection Details renders the same buffer, so
//! there is never a second copy that could drift from the Logs window.
//!
//! The window reads the free backend's `gpclient.log` tail on demand. That file
//! has no reliable timestamps of its own, so loaded lines use the load time,
//! matching the TUI's behaviour.

use std::collections::VecDeque;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, Hsla, KeyDownEvent,
    Render, ScrollHandle, Stateful, Subscription, Window,
};

use crate::theme;
use crate::ui;

/// Hard cap for the in-memory history shared by Home Details and the Logs
/// window. The TUI keeps its own smaller ring for the terminal log page.
pub const MAX_LOG_LINES: usize = 300;
/// The TUI loads the last 40 lines from `gpclient.log`; keep the same slice.
const GPCLIENT_TAIL_LINES: usize = 40;
/// Timestamp column width in the Logs list.
const TIMESTAMP_WIDTH: f32 = 58.0;

/// One stamped log line. `at` is the receipt time (`HH:MM:SS`), not a time
/// parsed from the backend output, because gpclient lines are not reliably
/// timestamped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub at: String,
    pub text: String,
}

/// Pure bounded ring plus follow state. Kept free of GPUI so the append, cap
/// and follow rules are unit-testable without a window.
#[derive(Debug)]
pub struct LogBuffer {
    entries: VecDeque<LogEntry>,
    following: bool,
    /// Bumped on every mutation so [`LogStore::mutate`] can notify observers
    /// only when something actually changed.
    revision: u64,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            following: true,
            revision: 0,
        }
    }
}

impl LogBuffer {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &VecDeque<LogEntry> {
        &self.entries
    }

    pub fn is_following(&self) -> bool {
        self.following
    }

    /// Newest entries last, one `HH:MM:SS text` line per entry. Used by Copy
    /// all and by the Connection Details sheet.
    pub fn text(&self) -> String {
        self.entries
            .iter()
            .map(|entry| format!("{} {}", entry.at, entry.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Append with the current local receipt time.
    pub fn push_now(&mut self, text: impl Into<String>) {
        self.push_at(gp_tui::clock::timestamp(), text);
    }

    /// Append one message at an explicit receipt time. Embedded newlines are
    /// split into separate entries so every list row is one line.
    pub fn push_at(&mut self, at: impl Into<String>, text: impl Into<String>) {
        let at = at.into();
        let text = text.into();
        self.push_lines_at(&at, text.lines().map(str::to_string));
    }

    /// Append an already split tail, such as the `gpclient.log` load, using one
    /// receipt timestamp for the whole batch.
    pub fn push_lines_at<I, S>(&mut self, at: &str, lines: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut added = false;
        for line in lines {
            let line = line.into();
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            if self.entries.len() >= MAX_LOG_LINES {
                self.entries.pop_front();
            }
            self.entries.push_back(LogEntry {
                at: at.to_string(),
                text: line.to_string(),
            });
            added = true;
        }
        if added {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn clear(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        self.entries.clear();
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

/// GPUI entity wrapper around [`LogBuffer`]. Home and Logs share one clone;
/// mutating through [`Self::mutate`] notifies every observer, so another window
/// sees a Clear or a Pause immediately.
#[derive(Default)]
pub struct LogStore {
    buffer: LogBuffer,
}

impl LogStore {
    pub fn new() -> Self {
        Self::default()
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

    pub fn entries(&self) -> Vec<LogEntry> {
        self.buffer.entries().iter().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.buffer.len()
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

/// One-line feedback for copy/clear/load actions. Deliberately ephemeral; the
/// log lines themselves are the durable state.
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

pub struct LogsView {
    store: Entity<LogStore>,
    scroll: ScrollHandle,
    root_focus: FocusHandle,
    feedback: Option<Feedback>,
    /// Dropping the subscription stops repaints when the shared buffer changes.
    _store_subscription: Subscription,
}

impl LogsView {
    pub fn new(store: Entity<LogStore>, cx: &mut Context<Self>) -> Self {
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());

        Self {
            store,
            scroll: ScrollHandle::new(),
            root_focus: cx.focus_handle(),
            feedback: None,
            _store_subscription: store_subscription,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, _: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            window.remove_window();
        }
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
        self.feedback = Some(Feedback::info("Buffered logs cleared"));
        cx.notify();
    }

    fn copy_all(&mut self, cx: &mut Context<Self>) {
        let (text, count) = {
            let store = self.store.read(cx);
            (store.text(), store.len())
        };
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success(format!(
            "Copied {count} line(s) to the clipboard"
        )));
        cx.notify();
    }

    fn load_tail(&mut self, cx: &mut Context<Self>) {
        match read_gpclient_tail(GPCLIENT_TAIL_LINES) {
            Ok((lines, path)) => {
                let count = lines.len();
                let path_label = path.display().to_string();
                self.store.update(cx, |store, cx| {
                    store.mutate(cx, |buffer| {
                        let at = gp_tui::clock::timestamp();
                        buffer.push_at(
                            at.clone(),
                            format!("gpclient log tail: {count} line(s) from {path_label}"),
                        );
                        buffer.push_lines_at(&at, lines);
                    });
                });
                self.feedback = Some(if count == 0 {
                    Feedback::info(format!("{path_label} exists but has no lines yet"))
                } else {
                    Feedback::success(format!("Loaded {count} line(s) from {path_label}"))
                });
            }
            Err(error) => {
                self.feedback = Some(Feedback::warning(format!(
                    "Could not load gpclient.log: {error}"
                )));
            }
        }
        cx.notify();
    }

    fn toolbar_button(
        id: &'static str,
        glyph: &'static str,
        label: String,
        enabled: bool,
    ) -> Stateful<Div> {
        let tone = if enabled {
            theme::text()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id(id)
            .h(px(28.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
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

    fn header(count: usize, following: bool) -> Div {
        let state = if following {
            "following new lines"
        } else {
            "paused · scroll position held"
        };
        let subtitle = match count {
            0 => format!("No lines buffered · {state}"),
            1 => format!("1 line buffered · {state} · cap {MAX_LOG_LINES}"),
            count => format!("{count} lines buffered · {state} · cap {MAX_LOG_LINES}"),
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

    fn toolbar(&self, has_entries: bool, following: bool, cx: &mut Context<Self>) -> Div {
        div()
            .mt(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                Self::toolbar_button(
                    "logs-follow",
                    "icons/clock.svg",
                    if following { "Pause" } else { "Follow" }.to_string(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_follow(cx))),
            )
            .child(
                Self::toolbar_button(
                    "logs-clear",
                    "icons/x.svg",
                    "Clear".to_string(),
                    has_entries,
                )
                .when(has_entries, |this| {
                    this.on_click(cx.listener(|this, _, _, cx| this.clear(cx)))
                }),
            )
            .child(
                Self::toolbar_button(
                    "logs-copy",
                    "icons/copy.svg",
                    "Copy all".to_string(),
                    has_entries,
                )
                .when(has_entries, |this| {
                    this.on_click(cx.listener(|this, _, _, cx| this.copy_all(cx)))
                }),
            )
            .child(
                Self::toolbar_button(
                    "logs-load-tail",
                    "icons/file-text.svg",
                    "Load gpclient tail".to_string(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.load_tail(cx))),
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

    fn list(&self, entries: Vec<LogEntry>) -> Stateful<Div> {
        let rows: Vec<Div> = entries
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(5.0))
                    .when(index > 0, |this| {
                        this.border_t_1().border_color(theme::divider().alpha(0.55))
                    })
                    .child(
                        div()
                            .w(px(TIMESTAMP_WIDTH))
                            .flex_none()
                            .text_size(px(9.5))
                            .line_height(px(15.0))
                            .text_color(theme::muted())
                            .child(entry.at),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(theme::text())
                            .child(entry.text),
                    )
            })
            .collect();

        div()
            .id("logs-scroll")
            .mt(px(10.0))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_y_scroll()
            .scrollbar_width(px(6.0))
            .track_scroll(&self.scroll)
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .py(px(4.0))
                    .child(div().flex().flex_col().children(rows)),
            )
    }

    fn empty_state() -> Div {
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
                    .child("No log lines yet."),
            )
            .child(
                div()
                    .max_w(px(430.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(theme::muted())
                    .child(
                        "Engine events and local notices appear here as the connection changes. \
                         Use Load gpclient tail for the free backend's raw client log.",
                    ),
            )
    }

    fn footer(following: bool, path: &str) -> Div {
        let tone = if following {
            theme::success()
        } else {
            theme::warning()
        };
        let state = if following {
            "Auto-follow on"
        } else {
            "Paused"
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
                    .child(path.to_string()),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (entries, following, count) = {
            let store = self.store.read(cx);
            (store.entries(), store.is_following(), store.len())
        };
        let has_entries = count > 0;
        if following {
            // Auto-follow: keep the newest line visible whenever the buffer or
            // the window changes. Pause stops this until Follow is pressed.
            self.scroll.scroll_to_bottom();
        }
        let feedback = self.feedback.clone();
        let path = gpclient_path_label();
        let body: AnyElement = if has_entries {
            self.list(entries).into_any_element()
        } else {
            Self::empty_state().into_any_element()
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
            .child(Self::header(count, following))
            .child(self.toolbar(has_entries, following, cx))
            .when_some(feedback, |this, feedback| {
                this.child(Self::feedback_banner(&feedback))
            })
            .child(body)
            .child(Self::footer(following, &path))
    }
}

fn gpclient_path_label() -> String {
    gp_tui::client::gpclient_log_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "~/.cache/gp-tui/gpclient.log".to_string())
}

fn read_gpclient_tail(max: usize) -> Result<(Vec<String>, PathBuf), String> {
    let path = gp_tui::client::gpclient_log_path()
        .ok_or_else(|| "cannot determine the cache directory".to_string())?;
    let text =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((tail_lines(&text, max), path))
}

/// Keep the last `max` non-empty lines and strip CRLF carriage returns. Kept
/// pure so the on-demand `gpclient.log` load can be tested without touching the
/// user's cache directory.
fn tail_lines(text: &str, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect();
    let start = lines.len().saturating_sub(max);
    lines.split_off(start)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(buffer.entries().back().unwrap().text, "line 304");
        assert!(buffer.entries().iter().all(|entry| entry.at == "10:00:01"));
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
    fn clear_empties_the_buffer_and_keeps_follow_state() {
        let mut buffer = LogBuffer::default();
        buffer.push_at("10:00:00", "one");
        buffer.set_following(false);
        buffer.clear();

        assert!(buffer.is_empty());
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
    fn tail_lines_keeps_the_last_n_and_strips_crlf() {
        let text = "a\r\nb\r\n\r\nc\r\nd\r\n";
        assert_eq!(tail_lines(text, 2), vec!["c", "d"]);
        assert_eq!(tail_lines(text, 10), vec!["a", "b", "c", "d"]);
        assert!(tail_lines("", 5).is_empty());
        assert!(tail_lines("a\nb", 0).is_empty());
    }

    #[test]
    fn loaded_tail_uses_one_receipt_timestamp_and_the_same_cap() {
        let mut buffer = LogBuffer::default();
        buffer.push_lines_at("11:22:33", ["tail one", "tail two"]);

        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.entries()[0].at, "11:22:33");
        assert_eq!(buffer.entries()[1].text, "tail two");
    }
}
