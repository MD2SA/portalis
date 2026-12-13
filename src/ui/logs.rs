use super::shared::*;
use crate::app::{App, Modal, NoticeKind, Page, VpnState};
use crate::client::Backend;
use crate::keymap;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap};
use ratatui::Frame;
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

// Keep these in sync with `src/app/input.rs`. A paused log view stores an
// absolute filtered-line anchor plus a biased visual-row delta so new log lines
// cannot move it.
const LOG_SCROLL_DELTA_BITS: u32 = 16;
const LOG_SCROLL_DELTA_BIAS: isize = 1 << (LOG_SCROLL_DELTA_BITS - 1);
const LOG_SCROLL_DELTA_MASK: usize = (1 << LOG_SCROLL_DELTA_BITS) - 1;

fn decode_log_scroll(value: usize) -> (usize, isize) {
    let anchor = value >> LOG_SCROLL_DELTA_BITS;
    let biased = (value & LOG_SCROLL_DELTA_MASK) as isize;
    (anchor, biased - LOG_SCROLL_DELTA_BIAS)
}

pub(super) struct LogView {
    pub(super) lines: Vec<Line<'static>>,
    pub(super) match_count: usize,
    pub(super) offset: usize,
    pub(super) max_offset: usize,
}

pub(super) fn draw_logs_page(frame: &mut Frame, app: &App, area: Rect) {
    let searching = matches!(&app.modal, Modal::Search);
    let (log_area, prompt_area) = if searching && area.height >= 4 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(1)])
            .split(area);
        (chunks[0], Some(chunks[1]))
    } else {
        (area, None)
    };

    let view = log_view(app, log_area);
    let LogView {
        lines,
        match_count,
        offset,
        max_offset,
        ..
    } = view;

    let title_query = if searching {
        Some(app.input.trim())
    } else {
        app.log_search.as_deref()
    };
    let title = if let Some(query) = title_query.filter(|query| !query.is_empty()) {
        let room = area.width.saturating_sub(18) as usize;
        format!(" Logs — search: {} ", truncate(query, room))
    } else if searching {
        " Logs — search ".to_string()
    } else if app.log_follow {
        " Logs (following) ".to_string()
    } else {
        " Logs (paused) ".to_string()
    };
    let block = panel(&title);
    let mut paragraph = Paragraph::new(Text::from(lines))
        .block(block)
        .scroll((offset.min(u16::MAX as usize) as u16, 0));
    if app.log_wrap {
        paragraph = paragraph.wrap(Wrap { trim: false });
    }
    frame.render_widget(paragraph, log_area);

    let mut scroll_state = ScrollbarState::new(max_offset.saturating_add(1)).position(offset);
    let (begin, end, track, thumb) = if ascii_mode() {
        ("^", "v", "|", "#")
    } else {
        ("↑", "↓", "│", "█")
    };
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(Some(begin))
        .end_symbol(Some(end))
        .track_symbol(Some(track))
        .thumb_symbol(thumb);
    frame.render_stateful_widget(
        scrollbar,
        log_area.inner(Margin {
            vertical: 1,
            horizontal: 0,
        }),
        &mut scroll_state,
    );

    if let Some(prompt_area) = prompt_area {
        draw_search_prompt(frame, prompt_area, &app.input, match_count);
    }
}

/// Build the filtered log lines and the visual-row scroll metrics for `area`.
/// `area` includes the paragraph block borders; wrapping and scrolling use the
/// inner content width/height.
pub(super) fn log_view(app: &App, area: Rect) -> LogView {
    let searching = matches!(&app.modal, Modal::Search);
    // While the search modal is open, filter live from the editable input so
    // the match count and the visible rows agree with what is being typed.
    let query = if searching {
        Some(app.input.trim().to_lowercase())
    } else {
        app.log_search.as_deref().map(str::to_lowercase)
    };
    let mut match_count = 0;
    let lines: Vec<Line> = if app.logs.is_empty() {
        vec![Line::raw("(no logs yet)")]
    } else {
        let filtered: Vec<&String> = match query.as_deref().filter(|query| !query.is_empty()) {
            Some(query) => app
                .logs
                .iter()
                .filter(|line| line.to_lowercase().contains(query))
                .collect(),
            None => app.logs.iter().collect(),
        };
        match_count = filtered.len();
        if filtered.is_empty() {
            let typed = if searching {
                app.input.as_str()
            } else {
                app.log_search.as_deref().unwrap_or("")
            };
            vec![Line::from(Span::styled(
                format!("(no log lines match \"{typed}\")"),
                Style::default().fg(tint(Color::DarkGray)),
            ))]
        } else {
            filtered
                .into_iter()
                .map(|line| Line::raw(line.clone()))
                .collect()
        }
    };

    let content_height = area.height.saturating_sub(2) as usize;
    let content_width = area.width.saturating_sub(2) as usize;
    let row_counts: Vec<usize> = lines
        .iter()
        .map(|line| {
            if app.log_wrap {
                wrapped_row_count(&line.to_string(), content_width)
            } else {
                1
            }
        })
        .collect();
    let total_rows: usize = row_counts.iter().sum();
    let visible_height = content_height.max(1);
    let max_offset = total_rows.saturating_sub(visible_height);
    let offset = if app.log_follow {
        max_offset
    } else {
        let (anchor, delta) = decode_log_scroll(app.log_from_bottom);
        let anchor = anchor.min(row_counts.len());
        let base: usize = row_counts[..anchor].iter().sum();
        let edge = if delta >= 0 {
            base.saturating_add(delta as usize)
        } else {
            base.saturating_sub(delta.unsigned_abs())
        };
        edge.saturating_sub(visible_height).min(max_offset)
    };

    LogView {
        lines,
        match_count,
        offset,
        max_offset,
    }
}

/// Count the rendered rows of one logical line for `Paragraph` word wrapping.
/// This mirrors Ratatui's `Wrap { trim: false }` behaviour closely enough for
/// scroll metrics without enabling its unstable `line_count` feature.
fn wrapped_row_count(text: &str, max_width: usize) -> usize {
    if max_width == 0 {
        return 0;
    }

    let mut pending_word: Vec<char> = Vec::new();
    let mut pending_whitespace: VecDeque<char> = VecDeque::new();
    let mut pending_line: Vec<char> = Vec::new();
    let mut line_width = 0;
    let mut word_width = 0;
    let mut whitespace_width = 0;
    let mut non_whitespace_previous = false;
    let mut wrapped = 0;

    for grapheme in text.chars() {
        let is_whitespace = grapheme.is_whitespace();
        let symbol_width = grapheme.width().unwrap_or(0);
        if symbol_width > max_width {
            continue;
        }

        let word_found = non_whitespace_previous && is_whitespace;
        let untrimmed_overflow =
            pending_line.is_empty() && word_width + whitespace_width + symbol_width > max_width;
        if word_found || untrimmed_overflow {
            pending_line.extend(pending_whitespace.drain(..));
            line_width += whitespace_width;
            pending_line.append(&mut pending_word);
            line_width += word_width;
            pending_whitespace.clear();
            whitespace_width = 0;
            word_width = 0;
        }

        let line_full = line_width >= max_width;
        let pending_word_overflow =
            symbol_width > 0 && line_width + whitespace_width + word_width >= max_width;
        if line_full || pending_word_overflow {
            let mut remaining_width = max_width.saturating_sub(line_width);
            wrapped += 1;
            pending_line.clear();
            line_width = 0;
            while let Some(&grapheme) = pending_whitespace.front() {
                let width = grapheme.width().unwrap_or(0);
                if width > remaining_width {
                    break;
                }
                whitespace_width = whitespace_width.saturating_sub(width);
                remaining_width -= width;
                pending_whitespace.pop_front();
            }
            if is_whitespace && pending_whitespace.is_empty() {
                continue;
            }
        }

        if is_whitespace {
            whitespace_width += symbol_width;
            pending_whitespace.push_back(grapheme);
        } else {
            word_width += symbol_width;
            pending_word.push(grapheme);
        }
        non_whitespace_previous = !is_whitespace;
    }

    pending_line.extend(pending_whitespace.drain(..));
    pending_line.append(&mut pending_word);
    if !pending_line.is_empty() {
        wrapped += 1;
    }
    wrapped.max(1)
}

fn draw_search_prompt(frame: &mut Frame, area: Rect, input: &str, match_count: usize) {
    let prefix = "Search: ";
    let mut suffix = format!(
        "  {match_count} match{}",
        if match_count == 1 { "" } else { "es" }
    );
    let minimum_input = 8;
    if (area.width as usize) < display_width(prefix) + display_width(&suffix) + minimum_input {
        suffix.clear();
    }
    let available = (area.width as usize)
        .saturating_sub(display_width(prefix) + display_width(&suffix))
        .max(1);
    let line = Line::from(vec![
        Span::styled(
            prefix,
            Style::default()
                .fg(tint(Color::Cyan))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            editor_viewport(input, available),
            Style::default().fg(tint(Color::Cyan)),
        ),
        Span::styled(suffix, Style::default().fg(tint(Color::Gray))),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

pub(super) fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let width = area.width as usize;
    if matches!(&app.modal, Modal::None) {
        if let Some(notice) = app.notice() {
            let (prefix, color) = match app.notice_kind().unwrap_or(NoticeKind::Info) {
                NoticeKind::Success => {
                    if ascii_mode() {
                        ("* ", Color::Green)
                    } else {
                        ("✓ ", Color::Green)
                    }
                }
                NoticeKind::Info => ("i ", Color::Cyan),
                NoticeKind::Warning => ("! ", Color::Yellow),
                NoticeKind::Error => ("x ", Color::Red),
            };
            let text = truncate(&format!("{prefix}{notice}"), width);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(tint(color))),
                area,
            );
            return;
        }
    }

    let text = fit_hints(&footer_hints(app), width);
    frame.render_widget(
        Paragraph::new(text).style(Style::default().fg(tint(Color::Gray))),
        area,
    );
}

pub(super) fn footer_hints(app: &App) -> Vec<&'static str> {
    match &app.modal {
        Modal::Quit => vec!["d disconnect and quit", "q quit anyway", "Esc stay"],
        Modal::DeleteProfile(_) => vec!["y delete server", "n/Esc cancel"],
        Modal::Sudo(prompt) if prompt.inflight => vec!["Esc cancel"],
        Modal::Sudo(_) => vec!["Enter authenticate", "Esc cancel"],
        Modal::Edit(_) | Modal::RenameProfile => vec!["Enter save", "Esc cancel"],
        Modal::Search => vec!["Enter apply", "Esc cancel"],
        Modal::Help => vec!["Esc or ? close"],
        Modal::About => vec!["a, Esc or ? close"],
        Modal::None => page_footer_hints(app),
    }
}

fn page_footer_hints(app: &App) -> Vec<&'static str> {
    match app.page {
        Page::Status => status_footer_hints(app),
        _ => keymap::footer_for(app.page),
    }
}

fn status_footer_hints(app: &App) -> Vec<&'static str> {
    match app.state() {
        VpnState::NoBackend => {
            return vec![
                "2 servers",
                "? all keys",
                "1/2/3 pages",
                "q quit",
                "a about",
            ]
        }
        VpnState::WaitingBrowser => {
            return vec![
                "Esc cancel auth",
                "3 logs",
                "y diagnostics",
                "? all keys",
                "a about",
            ]
        }
        VpnState::WaitingSudo | VpnState::Connecting | VpnState::Disconnecting => {
            return vec!["3 logs", "? all keys", "q quit", "a about"]
        }
        _ => {}
    }

    let mut hints = keymap::footer_for(Page::Status);
    if app.backend != Backend::Official {
        hints.retain(|hint| *hint != "g gpa");
    }
    match app.state() {
        VpnState::Connected => {
            hints.retain(|hint| *hint != "c connect");
            promote(&mut hints, "d disconnect");
        }
        VpnState::Unknown => {
            hints.retain(|hint| *hint != "d disconnect");
            promote(&mut hints, "r refresh");
        }
        VpnState::Disconnected => {
            hints.retain(|hint| *hint != "d disconnect");
            promote(&mut hints, "c connect");
        }
        VpnState::Error => {
            hints.retain(|hint| !matches!(*hint, "c connect" | "d disconnect"));
            promote(&mut hints, "c retry");
        }
        VpnState::NoBackend
        | VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting => {}
    }
    hints
}

fn promote(hints: &mut Vec<&'static str>, primary: &'static str) {
    if let Some(position) = hints.iter().position(|hint| *hint == primary) {
        let hint = hints.remove(position);
        hints.insert(0, hint);
    } else {
        hints.insert(0, primary);
    }
}

fn fit_hints(hints: &[&str], width: usize) -> String {
    let more = if ascii_mode() {
        "... ? more"
    } else {
        "… ? more"
    };
    let mut chosen = 0;
    let mut used = 0;
    for hint in hints {
        let joiner = if chosen == 0 {
            0
        } else {
            display_width(separator())
        };
        let next = used + joiner + display_width(hint);
        if next > width {
            break;
        }
        used = next;
        chosen += 1;
    }

    if chosen == hints.len() {
        return join_hints(&hints[..chosen]);
    }
    if chosen == 0 {
        return truncate(hints.first().copied().unwrap_or(""), width);
    }

    // Some hints did not fit. Reserve room for a marker that still points at
    // `?`, so a narrow footer never silently drops every shortcut.
    let reserve = display_width(separator()) + display_width(more);
    let mut marked = 0;
    let mut marked_width = 0;
    for hint in hints.iter().take(chosen) {
        let joiner = if marked == 0 {
            0
        } else {
            display_width(separator())
        };
        let next = marked_width + joiner + display_width(hint);
        if next + reserve > width {
            break;
        }
        marked_width = next;
        marked += 1;
    }
    if marked == 0 {
        // No room for the marker: show the hints that fit without it.
        return join_hints(&hints[..chosen]);
    }
    format!("{}{}{more}", join_hints(&hints[..marked]), separator())
}

fn join_hints(hints: &[&str]) -> String {
    let mut text = String::new();
    for hint in hints {
        if !text.is_empty() {
            text.push_str(separator());
        }
        text.push_str(hint);
    }
    text
}
