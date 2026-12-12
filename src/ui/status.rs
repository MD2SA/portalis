use super::shared::*;
use crate::app::{App, VpnState};
use crate::client::Backend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::time::Duration;

pub(super) fn draw_status_page(frame: &mut Frame, app: &App, area: Rect) {
    if !app.installed {
        draw_setup_page(frame, app, area);
    } else if area.width >= 100 {
        draw_status_wide(frame, app, area);
    } else {
        draw_status_narrow(frame, app, area);
    }
}

fn draw_setup_page(frame: &mut Frame, app: &App, area: Rect) {
    let roomy = area.height >= 18;
    let warning = Style::default()
        .fg(tint(Color::Yellow))
        .add_modifier(Modifier::BOLD);
    let command = Style::default().fg(tint(Color::Cyan));

    let mut lines = vec![Line::from(vec![
        Span::styled(format!(" {} ", state_dot(app.state())), warning),
        Span::styled("No GlobalProtect backend installed.", warning),
    ])];
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.push(Line::from(Span::styled(
        "Official client:",
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        "  sudo ./installers/arch/gp_install_arch.sh PanGPLinux-*.tgz",
        command,
    )));
    lines.push(Line::from(Span::styled(
        "Free backend:",
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        "  sudo pacman -S globalprotect-openconnect",
        command,
    )));
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.push(field_line("Portal", &display(app.cfg.portal())));
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.push(action_line(app));
    if let Some(error) = &app.error {
        lines.push(error_line(&format!("Problem: {error}")));
    }

    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel(" Setup "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_status_wide(frame: &mut Frame, app: &App, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
        .split(area);

    let roomy = area.height >= 20;
    let mut left = Vec::new();
    if roomy {
        left.push(Line::raw(""));
    }
    left.push(state_line(app));
    left.push(action_line(app));
    if let Some(hint) = state_hint(app) {
        left.push(hint);
    }
    if roomy {
        left.push(Line::raw(""));
    }
    left.push(field_line("Portal", &display(app.cfg.portal())));
    if !app.cfg.active.is_empty() {
        left.push(field_line("Profile", &app.cfg.active));
    }
    left.push(backend_line(app));

    frame.render_widget(
        Paragraph::new(Text::from(left))
            .block(panel(" Status "))
            .wrap(Wrap { trim: false }),
        chunks[0],
    );

    let mut right = Vec::new();
    if roomy {
        right.push(Line::raw(""));
    }
    if let Some(error) = &app.error {
        right.push(error_line(&format!("Problem: {error}")));
        right.push(Line::raw(""));
    }
    right.extend(detail_lines(app));

    frame.render_widget(
        Paragraph::new(Text::from(right))
            .block(panel(" Details "))
            .wrap(Wrap { trim: false }),
        chunks[1],
    );
}

fn draw_status_narrow(frame: &mut Frame, app: &App, area: Rect) {
    let roomy = area.height >= 18;
    let max_lines = area.height.saturating_sub(2) as usize;

    // State and action come first so they stay visible when a short terminal
    // forces lower-priority details to be clipped.
    let mut lines = vec![state_line(app), action_line(app)];
    if let Some(hint) = state_hint(app) {
        lines.push(hint);
    }
    if let Some(error) = &app.error {
        lines.push(error_line(&format!("Problem: {error}")));
    }
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.push(field_line("Portal", &display(app.cfg.portal())));
    if !app.cfg.active.is_empty() {
        lines.push(field_line("Profile", &app.cfg.active));
    }
    lines.push(backend_line(app));
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.extend(detail_lines(app));

    lines.truncate(max_lines);
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .block(panel(" Status "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn error_line(message: &str) -> Line<'static> {
    Line::from(Span::styled(
        truncate(message, 240),
        Style::default()
            .fg(tint(Color::Red))
            .add_modifier(Modifier::BOLD),
    ))
}

fn state_line(app: &App) -> Line<'static> {
    let color = state_color(app.state());
    Line::from(vec![
        Span::styled(
            format!(" {} ", state_dot(app.state())),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            app.state().label(),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])
}

fn state_hint(app: &App) -> Option<Line<'static>> {
    let (text, color) = match app.state() {
        VpnState::WaitingBrowser => (
            "Browser opened. Complete SSO/MFA; this window updates automatically.",
            Color::Yellow,
        ),
        VpnState::WaitingSudo => (
            "Enter your sudo password in the prompt to start the tunnel.",
            Color::Yellow,
        ),
        VpnState::Connecting => ("Starting the tunnel...", Color::Yellow),
        VpnState::Disconnecting => ("Stopping the tunnel...", Color::Yellow),
        VpnState::Error => ("Something failed. Check the logs, then retry.", Color::Red),
        VpnState::NoBackend => ("Install a client or choose another backend.", Color::Yellow),
        VpnState::Unknown => {
            let text = match app.refresh_age() {
                Some(age) if age >= Duration::from_secs(12) => format!(
                    "Status is stale (last update {} ago). Press r to refresh.",
                    age_label(age)
                ),
                Some(age) => format!(
                    "Status unavailable (last update {} ago). Press r to refresh.",
                    age_label(age)
                ),
                None => "Status unavailable. Press r to refresh.".to_string(),
            };
            return Some(Line::from(Span::styled(
                text,
                Style::default().fg(tint(Color::Gray)),
            )));
        }
        VpnState::Disconnected | VpnState::Connected => return None,
    };
    Some(Line::from(Span::styled(
        text,
        Style::default().fg(tint(color)),
    )))
}

fn detail_lines(app: &App) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if !app.details.ip.is_empty() {
        lines.push(field_line("IP", &app.details.ip));
    }
    if !app.details.gateway.is_empty() {
        lines.push(field_line("Gateway", &app.details.gateway));
    }
    if !app.details.gateway_ip.is_empty() {
        lines.push(field_line("Gateway IP", &app.details.gateway_ip));
    }
    if !app.details.protocol.is_empty() {
        lines.push(field_line("Protocol", &app.details.protocol));
    }
    if !app.details.uptime.is_empty() {
        lines.push(field_line("Uptime", &app.details.uptime));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            if app.state() == VpnState::Connected {
                "No connection details yet."
            } else {
                "Connect to see IP, gateway and uptime."
            },
            Style::default().fg(tint(Color::Gray)),
        )));
    }
    if let Some(age) = app.refresh_age() {
        // Quiet while polling normally; surface the age once it stops being
        // fresh, so a stale state is never presented as live. Unknown already
        // reports its age in the hint above.
        if app.state() != VpnState::Unknown && age >= Duration::from_secs(10) {
            lines.push(Line::from(Span::styled(
                format!("Updated {} ago", age_label(age)),
                Style::default()
                    .fg(tint(Color::Gray))
                    .add_modifier(Modifier::DIM),
            )));
        }
    }
    lines
}

/// Backend, preference and helper state are diagnostics, not primary content:
/// one dim line instead of competing with the connection state.
fn backend_line(app: &App) -> Line<'static> {
    let dim = Style::default()
        .fg(tint(Color::Gray))
        .add_modifier(Modifier::DIM);
    let name = match app.backend {
        Backend::Official => "official",
        Backend::Gpclient => "gpclient",
        Backend::None => "none",
    };
    let mut spans = vec![Span::styled(
        format!("{name}{}pref {}", separator(), app.preference.as_str()),
        dim,
    )];
    match app.backend {
        Backend::Official => {
            spans.push(Span::styled(separator(), dim));
            if app.gpa_active {
                spans.push(Span::styled("agent active", dim));
            } else {
                spans.push(Span::styled(
                    "agent inactive (g)",
                    Style::default().fg(tint(Color::Yellow)),
                ));
            }
        }
        Backend::Gpclient => spans.push(Span::styled(
            format!("{}helper gpauth + sudo gpclient", separator()),
            dim,
        )),
        Backend::None => {}
    }
    Line::from(spans)
}

fn action_line(app: &App) -> Line<'static> {
    let mut spans = Vec::new();
    match app.state() {
        VpnState::Connected => {
            push_primary(&mut spans, "d", "Disconnect");
            push_secondary(&mut spans, "2 profiles");
            push_secondary(&mut spans, "r refresh");
        }
        VpnState::Disconnected => {
            push_primary(&mut spans, "c", "Connect");
            push_secondary(&mut spans, "2 profiles");
            push_secondary(&mut spans, "r refresh");
        }
        VpnState::Unknown => {
            push_primary(&mut spans, "r", "Refresh");
            push_secondary(&mut spans, "c connect");
            push_secondary(&mut spans, "2 profiles");
        }
        VpnState::Error => {
            push_primary(&mut spans, "c", "Retry");
            push_secondary(&mut spans, "3 logs");
            push_secondary(&mut spans, "2 profiles");
        }
        VpnState::NoBackend => {
            push_primary(&mut spans, "2", "Profiles");
            push_secondary(&mut spans, "? help");
        }
        VpnState::WaitingBrowser => {
            push_primary(&mut spans, "Esc", "Cancel auth");
            push_secondary(&mut spans, "? help");
        }
        VpnState::WaitingSudo | VpnState::Connecting | VpnState::Disconnecting => {
            spans.push(Span::styled(
                format!("{} {}", spinner(app.tick), working()),
                Style::default()
                    .fg(tint(Color::Yellow))
                    .add_modifier(Modifier::BOLD),
            ));
            push_secondary(&mut spans, "3 logs");
            push_secondary(&mut spans, "? help");
        }
    }
    Line::from(spans)
}

/// The one action worth pressing now, rendered as a filled button so the eye
/// lands on it before the secondary shortcuts.
fn push_primary(spans: &mut Vec<Span<'static>>, key: &str, label: &str) {
    if !spans.is_empty() {
        spans.push(Span::raw("   "));
    }
    spans.push(Span::styled(
        format!("[{key}] {label}"),
        Style::default()
            .fg(tint(Color::Black))
            .bg(tint(Color::Cyan))
            .add_modifier(Modifier::BOLD),
    ));
}

fn push_secondary(spans: &mut Vec<Span<'static>>, text: &str) {
    if !spans.is_empty() {
        spans.push(Span::raw("   "));
    }
    spans.push(Span::styled(
        text.to_string(),
        Style::default()
            .fg(tint(Color::Gray))
            .add_modifier(Modifier::DIM),
    ));
}
