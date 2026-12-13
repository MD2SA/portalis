use super::shared::*;
use crate::app::{App, Field, Modal, CONFIG_SECTIONS};
use crate::client::Backend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Wrap};
use ratatui::Frame;

pub(super) fn draw_config_page(frame: &mut Frame, app: &App, area: Rect) {
    if area.width >= 90 && area.height >= 22 {
        draw_wide(frame, app, area);
    } else {
        draw_compact(frame, app, area);
    }
}

fn settings_block(title: String) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(if ascii_mode() {
            BorderType::Plain
        } else {
            BorderType::Rounded
        })
        .border_style(Style::default().fg(tint(CARD_BORDER)))
        .style(Style::default().bg(tint(CARD_BG)))
        .title(title)
}

fn title(app: &App) -> String {
    if app.cfg.active.is_empty() {
        " Server settings ".to_string()
    } else if ascii_mode() {
        format!(" Server settings - {} ", app.cfg.active)
    } else {
        format!(" Server settings — {} ", app.cfg.active)
    }
}

fn items(app: &App) -> [(&'static str, String); 7] {
    let portal = display(app.cfg.portal());
    let gateway = display(&app.gateway_display());
    let mode = display(&app.mode_display());
    let client_os = app.client_os().as_arg().to_string();
    let username = if app.cfg.username().is_empty() {
        "(not set)".to_string()
    } else {
        app.cfg.username().to_string()
    };
    let backend = format!(
        "{} (active: {})",
        app.preference.as_str(),
        app.backend.label()
    );
    let ssl_only = match app.backend {
        Backend::Official => match app.ssl_only {
            Some(true) => "on".to_string(),
            Some(false) => "off".to_string(),
            None if app.ssl_only_inflight => "loading...".to_string(),
            None => "unavailable".to_string(),
        },
        _ => "n/a (official only)".to_string(),
    };
    [
        ("Portal", portal),
        ("User (optional)", username),
        ("Mode", mode),
        ("Gateway", gateway),
        ("Client OS", client_os),
        ("Backend", backend),
        ("SSL-only", ssl_only),
    ]
}

fn description(app: &App) -> String {
    match app.config_index {
        0 => "Portal host, e.g. vpn.example.com (https:// is stripped)".to_string(),
        1 => "Optional. SSO usually identifies you; leave empty if unsure.".to_string(),
        2 => format!(
            "m: {} (default) or gateway only (one SAML).",
            crate::config::ConnectMode::Portal.label()
        ),
        3 => "Gateway host for direct mode; empty uses the portal host.".to_string(),
        4 => "o: Windows/Mac can be needed when the server hides SAML for Linux.".to_string(),
        5 => "Press b to cycle; availability is checked when a backend is selected.".to_string(),
        _ => "Force SSL when IPSec/UDP 4501 is blocked (official backend).".to_string(),
    }
}

fn draw_wide(frame: &mut Frame, app: &App, area: Rect) {
    let title = truncate(&title(app), area.width.saturating_sub(4) as usize);
    let outer = settings_block(title);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(22),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);

    draw_sidebar(frame, app, columns[0]);
    draw_separator(frame, columns[1]);
    draw_sections(frame, app, columns[2]);
}

fn draw_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    let selected = section_index_for(app.config_index);
    let mut lines = Vec::new();
    for (index, (label, _)) in CONFIG_SECTIONS.iter().enumerate() {
        let active = index == selected;
        let icon = if ascii_mode() {
            ["*", "o", "#"][index.min(2)]
        } else {
            ["◈", "◉", "⚙"][index.min(2)]
        };
        let style = if active {
            Style::default()
                .fg(tint(CARD_TEXT))
                .bg(tint(CARD_ALT))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(tint(CARD_MUTED))
        };
        lines.push(Line::from(Span::styled(
            format!(" {icon} {label:<17}"),
            style,
        )));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(Span::styled(
        " a About",
        Style::default().fg(tint(CARD_MUTED)),
    )));
    lines.push(Line::from(Span::styled(
        " Esc Back",
        Style::default().fg(tint(CARD_MUTED)),
    )));

    frame.render_widget(
        Paragraph::new(Text::from(lines)).style(Style::default().bg(tint(CARD_BG))),
        area,
    );
}

fn draw_separator(frame: &mut Frame, area: Rect) {
    let line = if ascii_mode() { "|" } else { "│" };
    let lines: Vec<Line> = (0..area.height)
        .map(|_| Line::from(Span::styled(line, Style::default().fg(tint(CARD_BORDER)))))
        .collect();
    frame.render_widget(
        Paragraph::new(Text::from(lines)).style(Style::default().bg(tint(CARD_BG))),
        area,
    );
}

fn draw_sections(frame: &mut Frame, app: &App, area: Rect) {
    let rows = items(app);
    let mut constraints = Vec::new();
    for (index, (_, section_rows)) in CONFIG_SECTIONS.iter().enumerate() {
        constraints.push(Constraint::Length(section_rows.len() as u16 + 2));
        if index + 1 < CONFIG_SECTIONS.len() {
            constraints.push(Constraint::Length(1));
        }
    }
    constraints.push(Constraint::Min(0));
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    for (index, (label, section_rows)) in CONFIG_SECTIONS.iter().enumerate() {
        let chunk = chunks[index * 2];
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(if ascii_mode() {
                BorderType::Plain
            } else {
                BorderType::Rounded
            })
            .border_style(Style::default().fg(tint(CARD_BORDER)))
            .style(Style::default().bg(tint(CARD_SURFACE)))
            .title(format!(" {label} "));
        let inner = block.inner(chunk);
        let mut lines = Vec::new();
        for &row in section_rows.iter() {
            let (row_label, value) = &rows[row];
            lines.push(row_line(
                row_label,
                value,
                row == app.config_index,
                inner.width as usize,
            ));
        }
        frame.render_widget(block, chunk);
        frame.render_widget(
            Paragraph::new(Text::from(lines)).style(Style::default().bg(tint(CARD_SURFACE))),
            inner,
        );
    }

    let footer = chunks.last().copied().unwrap_or(area);
    let mut lines = vec![Line::from(Span::styled(
        truncate(&description(app), footer.width as usize),
        Style::default().fg(tint(CARD_MUTED)),
    ))];
    lines.push(Line::from(Span::styled(
        "Enter edit/cycle · b backend · a About · Esc Back",
        Style::default()
            .fg(tint(CARD_MUTED))
            .add_modifier(Modifier::DIM),
    )));
    lines.push(Line::from(Span::styled(
        "Saved in ~/.config/gp-tui/config.toml",
        Style::default().fg(tint(CARD_MUTED)),
    )));
    if let Some(error) = &app.error {
        lines.push(Line::from(Span::styled(
            truncate(error, footer.width as usize),
            Style::default().fg(tint(Color::Red)),
        )));
    }
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .style(Style::default().bg(tint(CARD_BG)))
            .wrap(Wrap { trim: false }),
        footer,
    );
}

fn row_line(label: &str, value: &str, selected: bool, width: usize) -> Line<'static> {
    let prefix = if selected {
        if ascii_mode() {
            "> "
        } else {
            "› "
        }
    } else {
        "  "
    };
    let label_text = format!("{label}: ");
    let available = width.saturating_sub(display_width(prefix) + display_width(&label_text));
    let value = truncate(value, available);
    let selected_style = Style::default().fg(tint(CARD_TEXT)).bg(tint(CARD_ALT));
    let base = if selected {
        selected_style
    } else {
        Style::default().fg(tint(CARD_TEXT))
    };
    let mut spans = vec![
        Span::styled(
            prefix,
            if selected {
                selected_style.fg(tint(CARD_BLUE))
            } else {
                Style::default()
            },
        ),
        Span::styled(label_text, base.add_modifier(Modifier::BOLD)),
        Span::styled(value.clone(), base),
    ];
    if selected {
        let used =
            display_width(prefix) + display_width(&format!("{label}: ")) + display_width(&value);
        if used < width {
            spans.push(Span::styled(" ".repeat(width - used), selected_style));
        }
    }
    Line::from(spans)
}

fn section_index_for(config_index: usize) -> usize {
    CONFIG_SECTIONS
        .iter()
        .position(|(_, rows)| rows.contains(&config_index))
        .unwrap_or(0)
}

fn draw_compact(frame: &mut Frame, app: &App, area: Rect) {
    let editing =
        |field: Field| -> bool { matches!(&app.modal, Modal::Edit(current) if *current == field) };
    let rows = items(app);
    let inner_width = area.width.saturating_sub(2) as usize;
    let inner_height = area.height.saturating_sub(2) as usize;
    let show_headings = inner_height >= rows.len() + CONFIG_SECTIONS.len() + 2;
    let show_section_gaps =
        inner_height > rows.len() + CONFIG_SECTIONS.len() + CONFIG_SECTIONS.len();
    let mut lines: Vec<Line> = Vec::new();
    for (section_index, (section, section_rows)) in CONFIG_SECTIONS.iter().enumerate() {
        if show_headings {
            if show_section_gaps && section_index > 0 {
                lines.push(Line::raw(""));
            }
            lines.push(section_heading(section));
        }
        for &index in section_rows.iter() {
            let (label, value) = &rows[index];
            let selected = index == app.config_index;
            let prefix = if selected {
                if ascii_mode() {
                    "> "
                } else {
                    "› "
                }
            } else {
                "  "
            };
            let style = if selected {
                Style::default()
                    .fg(tint(CARD_TEXT))
                    .bg(tint(CARD_ALT))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(tint(CARD_TEXT))
            };
            let editing_current = match index {
                0 => editing(Field::Portal),
                1 => editing(Field::Username),
                3 => editing(Field::Gateway),
                _ => false,
            };
            let label_text = format!("{label}: ");
            let available =
                inner_width.saturating_sub(display_width(prefix) + display_width(&label_text));
            let value = if editing_current {
                editor_viewport(&app.input, available)
            } else {
                truncate(value, available)
            };
            let label_style = if selected {
                Style::default()
                    .fg(tint(CARD_TEXT))
                    .bg(tint(CARD_ALT))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(tint(CARD_TEXT))
                    .add_modifier(Modifier::BOLD)
            };
            let mut spans = vec![
                Span::styled(prefix, style),
                Span::styled(label_text, label_style),
                Span::styled(value.clone(), style),
            ];
            if selected {
                let used = display_width(prefix)
                    + display_width(&format!("{label}: "))
                    + display_width(&value);
                if used < inner_width {
                    spans.push(Span::styled(" ".repeat(inner_width - used), style));
                }
            }
            lines.push(Line::from(spans));
        }
    }

    if lines.len() + 3 <= inner_height {
        lines.push(Line::raw(""));
    }
    lines.push(Line::from(Span::styled(
        truncate(&description(app), inner_width),
        Style::default().fg(tint(CARD_MUTED)),
    )));
    lines.push(Line::from(Span::styled(
        "Saved in ~/.config/gp-tui/config.toml",
        Style::default().fg(tint(CARD_MUTED)),
    )));
    if let Some(error) = &app.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            truncate(error, inner_width.saturating_sub(2)),
            Style::default().fg(tint(Color::Red)),
        )));
    }

    let block = settings_block(truncate(&title(app), area.width.saturating_sub(4) as usize));
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(block)
            .style(Style::default().bg(tint(CARD_BG)))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn section_heading(label: &str) -> Line<'static> {
    Line::from(Span::styled(
        label.to_string(),
        Style::default()
            .fg(tint(CARD_MUTED))
            .add_modifier(Modifier::BOLD),
    ))
}
