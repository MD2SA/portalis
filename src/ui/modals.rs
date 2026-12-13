use super::shared::*;
use crate::app::{App, SudoAction, SudoPrompt, VpnState};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

pub(super) fn draw_quit_modal(frame: &mut Frame, app: &App) {
    let first = if app.state() == VpnState::Connected {
        "GlobalProtect is still connected."
    } else {
        "An operation is still running."
    };
    let lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            first,
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from("[d] Disconnect and quit"),
        Line::from("[q] Quit anyway"),
        Line::from("[Esc] Stay"),
    ];

    let area = centered_content(frame.area(), &lines);
    frame.render_widget(Clear, area);
    let block = Block::default().borders(Borders::ALL).title(" Quit? ");
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(block)
            .wrap(Wrap { trim: false }),
        area,
    );
}

pub(super) fn draw_profile_delete_modal(frame: &mut Frame, name: &str) {
    let name = truncate(name, 34);
    let lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            format!("Delete server \"{name}\"?"),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from("This only removes the saved configuration."),
        Line::raw(""),
        Line::from("[y] Delete server"),
        Line::from("[n] / [Esc] Cancel"),
    ];

    let area = centered_content(frame.area(), &lines);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel(" Delete server? "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

pub(super) fn draw_about_modal(frame: &mut Frame, app: &App) {
    let lines = vec![
        Line::raw(""),
        Line::from(Span::styled(
            format!("gp-tui v{}", env!("CARGO_PKG_VERSION")),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from("Unofficial TUI for GlobalProtect on Arch Linux."),
        Line::raw(""),
        Line::from(vec![
            Span::styled("Backend: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(app.backend.label()),
        ]),
        Line::from(vec![
            Span::styled(
                "Preference: ",
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw(app.preference.as_str()),
        ]),
        Line::raw(""),
        Line::from("MIT License."),
        Line::from(Span::styled(
            "https://github.com/MD2SA/gp-arch",
            Style::default().fg(tint(Color::Cyan)),
        )),
        Line::from("Not affiliated with Palo Alto Networks."),
        Line::raw(""),
        Line::from("[a] / [Esc] / [?] Close"),
    ];

    let area = centered_content(frame.area(), &lines);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel(" About "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

pub(super) fn draw_sudo_modal(
    frame: &mut Frame,
    prompt: &SudoPrompt,
    tick: u64,
    action: SudoAction,
) {
    let outer = frame.area();
    let max_inner = 56.min(outer.width.saturating_sub(2) as usize);
    let user = truncate(
        &std::env::var("USER").unwrap_or_else(|_| "you".to_string()),
        12,
    );

    let purpose = match action {
        SudoAction::Connect => "Root is needed to create the VPN tunnel.",
        SudoAction::Disconnect => "Root is needed to tear down the VPN tunnel.",
        SudoAction::Quit => "Root is needed to disconnect before quitting.",
    };

    let password = if prompt.inflight {
        Line::from(vec![
            Span::raw(format!("Password for {user}: ")),
            Span::styled(
                format!("{} checking...", spinner(tick)),
                Style::default().fg(tint(Color::Yellow)),
            ),
        ])
    } else {
        let label = format!("Password for {user}: ");
        let stars_available = max_inner.saturating_sub(display_width(&label) + 1);
        let stars = String::from_utf8_lossy(&prompt.password)
            .chars()
            .count()
            .min(stars_available)
            .min(44);
        Line::from(vec![
            Span::raw(label),
            Span::styled(
                "*".repeat(stars),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(cursor(), Style::default().fg(tint(Color::Cyan))),
        ])
    };

    let mut lines = vec![
        Line::from(Span::styled(
            purpose,
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        password,
    ];

    if let Some(error) = &prompt.error {
        lines.push(Line::from(Span::styled(
            truncate(error, max_inner),
            Style::default().fg(tint(Color::Red)),
        )));
    } else {
        lines.push(Line::raw(""));
    }

    lines.push(Line::raw(""));
    if prompt.inflight {
        lines.push(Line::from("Waiting for sudo..."));
    } else {
        lines.push(Line::from("[Enter] Authenticate   [Esc] Cancel"));
    }
    lines.push(Line::from(Span::styled(
        "Kept in memory only; never saved.",
        Style::default().fg(tint(Color::Gray)),
    )));

    let area = centered_content(frame.area(), &lines);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel(" sudo authentication "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

/// Size a modal to its copy so action lines are never clipped at the minimum
/// supported terminal size.
fn centered_content(area: Rect, lines: &[Line<'_>]) -> Rect {
    let content_width = lines.iter().map(Line::width).max().unwrap_or(0);
    let width = (content_width as u16).saturating_add(2).min(area.width);
    let height = (lines.len() as u16).saturating_add(2).min(area.height);
    centered_size(area, width, height)
}

fn centered_size(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
}
