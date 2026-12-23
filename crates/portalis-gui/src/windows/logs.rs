//! Copy all and Export pass through `redact` so secrets never leave the app.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    accesskit, div, px, uniform_list, AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, Render, Role, ScrollStrategy, Stateful, Subscription, Task,
    UniformListScrollHandle, Window,
};
use portalis_core::engine::EngineSnapshot;
use portalis_core::logtail::{LogTailer, TailNotice};

use crate::components::a11y::{self, A11yExt};
use crate::components::theme;
use crate::components::ui;

mod buffer;
mod filter;
mod search;
mod tail;
mod toolbar;
pub(crate) use buffer::*;
pub(crate) use filter::*;
pub(crate) use tail::*;

const TAIL_PUMP_INTERVAL: Duration = Duration::from_millis(250);
const TIMESTAMP_WIDTH: f32 = 58.0;
const SOURCE_WIDTH: f32 = 64.0;
const ROW_HEIGHT: f32 = 22.0;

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

struct FilteredView {
    revision: u64,
    filter: LogFilter,
    entries: Rc<Vec<LogEntry>>,
}

pub(crate) struct LogsView {
    store: Entity<LogStore>,
    scroll: UniformListScrollHandle,
    root_focus: FocusHandle,
    search_focus: FocusHandle,
    query_cursor: usize,
    filter: LogFilter,
    view: Option<FilteredView>,
    selected: Option<u64>,
    feedback: Option<Feedback>,
    exporting: bool,
    _store_subscription: Subscription,
}

impl LogsView {
    pub(crate) fn new(store: Entity<LogStore>, cx: &mut Context<Self>) -> Self {
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());
        store.update(cx, |store, cx| store.start_tailing(cx));

        Self {
            store,
            scroll: UniformListScrollHandle::new(),
            root_focus: cx.focus_handle(),
            search_focus: cx.focus_handle().tab_stop(true),
            query_cursor: 0,
            filter: LogFilter::default(),
            view: None,
            selected: None,
            feedback: None,
            exporting: false,
            _store_subscription: store_subscription,
        }
    }

    pub(crate) fn root_focus(&self) -> FocusHandle {
        self.root_focus.clone()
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
        if a11y::handle_tab_key(event, None, window, cx) {
            cx.stop_propagation();
            return;
        }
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
            "View cleared. New lines keep arriving and log files stay on disk.",
        ));
        cx.notify();
    }

    fn export_text(&mut self, cx: &mut Context<Self>) -> (String, usize) {
        let entries = self.filtered(cx);
        let context = self.store.read(cx).report_context();
        let text = format_export(
            context.as_deref(),
            &self.filter,
            &portalis_core::clock::datetime(),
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
        let text = portalis_core::redact::redact(&entry.export_line());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success("Copied the selected line (redacted)"));
        cx.notify();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let (text, count) = self.export_text(cx);
        let file_name = format!("portalis-logs-{}.log", portalis_core::clock::file_stamp());
        let fallback_dir = portalis_core::backend_api::download_dir();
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
                Ok(Ok(None)) => (None, false),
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

    fn list(&self, entries: Rc<Vec<LogEntry>>, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.selected;
        let count = entries.len();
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
                        let is_selected = selected == Some(seq);
                        Self::row(entry, is_selected)
                            .id(("log-row", seq))
                            .a11y_option(Role::ListItem, log_row_label(entry), is_selected, true)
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
            .id("logs-list-container")
            .role(Role::List)
            .aria_label("Log lines")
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
            .id("logs-root")
            .role(Role::Application)
            .aria_label("Logs")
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

// Owner-only: exports still contain host and user names after secret redaction.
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

fn tilde(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

fn log_row_label(entry: &LogEntry) -> String {
    format!(
        "{} {}. {}. {}",
        entry.at,
        entry.source.label(),
        entry.level.label(),
        entry.text
    )
}

#[cfg(test)]
mod tests;
