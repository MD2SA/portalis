use super::shared::*;
use crate::app::{App, Field, Modal, CONFIG_SECTIONS};
use crate::client::Backend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub(super) fn draw_config_page(frame: &mut Frame, app: &App, area: Rect) {
    let editing =
        |field: Field| -> bool { matches!(&app.modal, Modal::Edit(current) if *current == field) };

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
    // Row indices stay the canonical `config_index` values. The section list
    // only controls presentation order.
    let items = [
        ("Portal", portal),
        ("User (optional)", username),
        ("Mode", mode),
        ("Gateway", gateway),
        ("Client OS", client_os),
        ("Backend", backend),
        ("SSL-only", ssl_only),
    ];

    let inner_width = area.width.saturating_sub(2) as usize;
    let inner_height = area.height.saturating_sub(2) as usize;
    // Rows, headings, description and the config path all fit at 80x24. On
    // shorter terminals the headings are dropped so the selected description
    // and path stay visible at 60x16.
    let show_headings = inner_height >= items.len() + CONFIG_SECTIONS.len() + 2;
    let show_section_gaps =
        inner_height > items.len() + CONFIG_SECTIONS.len() + CONFIG_SECTIONS.len();
    let mut lines: Vec<Line> = Vec::new();
    for (section_index, (section, rows)) in CONFIG_SECTIONS.iter().enumerate() {
        if show_headings {
            if show_section_gaps && section_index > 0 {
                lines.push(Line::raw(""));
            }
            lines.push(section_heading(section));
        }
        for &index in rows.iter() {
            let (label, value) = &items[index];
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
                    .fg(tint(Color::Cyan))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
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
            lines.push(Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(label_text, Style::default().add_modifier(Modifier::BOLD)),
                Span::styled(value, style),
            ]));
        }
    }

    if lines.len() + 3 <= inner_height {
        lines.push(Line::raw(""));
    }
    let description = match app.config_index {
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
    };
    lines.push(Line::from(Span::styled(
        truncate(&description, inner_width),
        Style::default().fg(tint(Color::Gray)),
    )));
    lines.push(Line::from(Span::styled(
        "Saved in ~/.config/gp-tui/config.toml",
        Style::default().fg(tint(Color::DarkGray)),
    )));

    if let Some(error) = &app.error {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            truncate(error, inner_width.saturating_sub(2)),
            Style::default().fg(tint(Color::Red)),
        )));
    }

    let title = if app.cfg.active.is_empty() {
        " Server settings ".to_string()
    } else if ascii_mode() {
        format!(" Server settings - {} ", app.cfg.active)
    } else {
        format!(" Server settings — {} ", app.cfg.active)
    };
    let block = panel(&title);
    frame.render_widget(Paragraph::new(Text::from(lines)).block(block), area);
}

fn section_heading(label: &str) -> Line<'static> {
    Line::from(Span::styled(
        label.to_string(),
        Style::default()
            .fg(tint(Color::Gray))
            .add_modifier(Modifier::BOLD),
    ))
}
