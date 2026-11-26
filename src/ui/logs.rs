use super::shared::*;
use crate::app::{App, Modal, Page, VpnState};
use crate::client::Backend;
use crate::keymap;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap};
use ratatui::Frame;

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

    let height = log_area.height.saturating_sub(2) as usize;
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

    let max_offset = lines.len().saturating_sub(height.max(1));
    let offset = if app.log_follow {
        max_offset
    } else {
        max_offset.saturating_sub(app.log_from_bottom)
    };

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
            let prefix = if ascii_mode() { "* " } else { "✓ " };
            let text = truncate(&format!("{prefix}{notice}"), width);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().fg(tint(Color::Green))),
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
        Modal::DeleteProfile(_) => vec!["y delete profile", "n/Esc cancel"],
        Modal::Sudo(prompt) if prompt.inflight => vec!["Esc cancel"],
        Modal::Sudo(_) => vec!["Enter authenticate", "Esc cancel"],
        Modal::Edit(_) | Modal::RenameProfile => vec!["Enter save", "Esc cancel"],
        Modal::Search => vec!["Enter apply", "Esc cancel"],
        Modal::Help => vec!["Esc or ? close"],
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
        VpnState::NoBackend => return vec!["2 Profiles", "? all keys", "1/2/3 pages", "q quit"],
        VpnState::WaitingBrowser => {
            return vec!["Esc cancel auth", "3 Logs", "y diagnostics", "? all keys"]
        }
        VpnState::WaitingSudo | VpnState::Connecting | VpnState::Disconnecting => {
            return vec!["3 Logs", "? all keys", "q quit"]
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
    let mut text = String::new();
    for hint in hints {
        let joiner = if text.is_empty() { "" } else { separator() };
        let next_len = display_width(&text) + display_width(joiner) + display_width(hint);
        if next_len > width {
            break;
        }
        text.push_str(joiner);
        text.push_str(hint);
    }
    if text.is_empty() {
        truncate(hints.first().copied().unwrap_or(""), width)
    } else {
        text
    }
}
