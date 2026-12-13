use super::shared::*;
use crate::app::{App, VpnState};
use crate::client::Backend;
use crate::config::ConnectMode;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;

fn border_type() -> BorderType {
    if ascii_mode() {
        BorderType::Plain
    } else {
        BorderType::Rounded
    }
}

fn card_block() -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(border_type())
        .border_style(Style::default().fg(tint(CARD_BORDER)))
        .style(Style::default().bg(tint(CARD_BG)))
}

pub(super) fn draw_status_page(frame: &mut Frame, app: &App, area: Rect) {
    if !app.installed {
        draw_setup_page(frame, app, area);
    } else {
        draw_home_page(frame, app, area);
    }
}

fn draw_home_page(frame: &mut Frame, app: &App, area: Rect) {
    let card_width = if area.width >= 48 {
        area.width.min(64)
    } else {
        area.width
    };
    let card_height = area.height.min(20);
    let show_details = area.height.saturating_sub(card_height) >= 7;
    let details_height = area.height.saturating_sub(card_height + 1).min(8);
    let group_height = if show_details {
        card_height + 1 + details_height
    } else {
        card_height
    };
    let y = area.y + area.height.saturating_sub(group_height) / 2;
    let x = area.x + area.width.saturating_sub(card_width) / 2;
    let card_area = Rect::new(x, y, card_width, card_height);

    frame.render_widget(Clear, card_area);
    let block = card_block();
    let inner = block.inner(card_area);
    frame.render_widget(block, card_area);
    let lines = home_lines(app, inner.width as usize, inner.height as usize);
    frame.render_widget(
        Paragraph::new(Text::from(lines)).style(Style::default().bg(tint(CARD_BG))),
        inner,
    );

    let details_y = card_area.y + card_area.height + 1;
    if show_details && details_height >= 6 {
        let details_area = Rect::new(x, details_y, card_width, details_height);
        draw_details(frame, app, details_area);
    }
}

fn home_lines(app: &App, width: usize, height: usize) -> Vec<Line<'static>> {
    let roomy = height >= 17;
    let mut lines = vec![top_bar(width)];

    if roomy {
        lines.push(Line::raw(""));
        lines.extend(orb_lines(app));
        lines.push(center_line(
            app.state().label().to_string(),
            state_style(app.state()).add_modifier(Modifier::BOLD),
        ));
        if let Some(subline) = status_subline(app) {
            lines.push(chip_line(&subline, width));
        }
        lines.push(Line::raw(""));
    } else {
        lines.push(center_line(
            format!("{}  {}", state_dot(app.state()), app.state().label()),
            state_style(app.state()).add_modifier(Modifier::BOLD),
        ));
        if let Some(subline) = status_subline(app) {
            lines.push(center_line(
                truncate(&subline, width),
                Style::default().fg(tint(CARD_MUTED)),
            ));
        }
    }

    if let Some(error) = &app.error {
        lines.push(center_line(
            truncate(&format!("Problem: {error}"), width),
            Style::default()
                .fg(tint(CARD_RED))
                .add_modifier(Modifier::BOLD),
        ));
    }

    if app.state() == VpnState::Connected {
        if roomy {
            lines.extend(connected_box(app, width));
        } else {
            lines.push(field_line("Gateway", &gateway_label(app)));
            lines.push(field_line("Server", &display(app.cfg.portal())));
        }
    } else {
        lines.push(server_header_line(app, width));
        lines.extend(input_box(&server_value(app), width, roomy));
    }
    if roomy {
        lines.push(Line::raw(""));
    }
    lines.push(button_line(app, width));
    if roomy {
        lines.push(Line::raw(""));
    }
    let footer = if app.state() == VpnState::Error {
        "2 Servers   3 logs   e Server settings   a About"
    } else {
        "2 Servers   3 Logs   e Server settings   a About"
    };
    lines.push(center_line(
        footer.to_string(),
        Style::default().fg(tint(CARD_MUTED)),
    ));
    lines.push(center_line(
        backend_summary(app),
        Style::default()
            .fg(tint(CARD_MUTED))
            .add_modifier(Modifier::DIM),
    ));
    lines.truncate(height);
    lines
}

fn top_bar(width: usize) -> Line<'static> {
    let left = "...";
    let right = "?";
    let title = "gp-tui";
    let available = width.saturating_sub(display_width(left) + display_width(right));
    let title = truncate(title, available);
    let left_pad = available.saturating_sub(display_width(&title)) / 2;
    let right_pad = available
        .saturating_sub(display_width(&title))
        .saturating_sub(left_pad);
    Line::from(vec![
        Span::styled(left, Style::default().fg(tint(CARD_MUTED))),
        Span::raw(" ".repeat(left_pad)),
        Span::styled(
            title,
            Style::default()
                .fg(tint(CARD_TEXT))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(right_pad)),
        Span::styled(right, Style::default().fg(tint(CARD_MUTED))),
    ])
}

fn orb_lines(app: &App) -> Vec<Line<'static>> {
    let color = state_style(app.state());
    let symbol = if app.state().is_busy() {
        spinner(app.tick)
    } else {
        state_dot(app.state())
    };
    let (top, middle, bottom) = if ascii_mode() {
        (
            "+-----+".to_string(),
            format!("|  {symbol}  |"),
            "+-----+".to_string(),
        )
    } else {
        (
            "╭─────╮".to_string(),
            format!("│  {symbol}  │"),
            "╰─────╯".to_string(),
        )
    };
    vec![
        center_line(top, Style::default().fg(tint(CARD_BORDER))),
        center_line(middle, color.add_modifier(Modifier::BOLD)),
        center_line(bottom, Style::default().fg(tint(CARD_BORDER))),
    ]
}

fn status_subline(app: &App) -> Option<String> {
    match app.state() {
        VpnState::Connected if !app.details.uptime.is_empty() => {
            Some(format!("Active for {}", app.details.uptime))
        }
        VpnState::Connected => None,
        VpnState::WaitingBrowser => Some(format!(
            "{} {} · Complete SSO/MFA in your browser",
            spinner(app.tick),
            working()
        )),
        VpnState::WaitingSudo => Some(format!(
            "{} {} · Enter your sudo password",
            spinner(app.tick),
            working()
        )),
        VpnState::Connecting => Some(format!(
            "{} {} · Starting the tunnel...",
            spinner(app.tick),
            working()
        )),
        VpnState::Disconnecting => Some(format!(
            "{} {} · Stopping the tunnel...",
            spinner(app.tick),
            working()
        )),
        VpnState::Error => None,
        VpnState::NoBackend => None,
        VpnState::Unknown => Some(match app.refresh_age() {
            Some(age) => format!("Status unavailable (last update {} ago)", age_label(age)),
            None => "Status unavailable".to_string(),
        }),
        VpnState::Disconnected => Some(gateway_label(app)),
    }
}

fn gateway_label(app: &App) -> String {
    match app.effective_mode() {
        ConnectMode::Portal => "Auto select".to_string(),
        ConnectMode::Gateway => {
            let gateway = app.effective_gateway();
            if gateway.is_empty() {
                "Auto select".to_string()
            } else {
                gateway
            }
        }
    }
}

fn server_header_line(app: &App, width: usize) -> Line<'static> {
    let kind = match app.effective_mode() {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    };
    let icon = if ascii_mode() { "+" } else { "⊕" };
    let chevron = if ascii_mode() { " v" } else { " ▾" };
    edge_line(
        "Server address".to_string(),
        format!("{icon} {kind}{chevron}"),
        width,
        Style::default().fg(tint(CARD_MUTED)),
        Style::default().fg(tint(CARD_BLUE)),
    )
}

fn server_value(app: &App) -> String {
    let value = match app.effective_mode() {
        ConnectMode::Portal => app.cfg.portal().to_string(),
        ConnectMode::Gateway => app.effective_gateway(),
    };
    if value.is_empty() {
        "(no server selected)".to_string()
    } else {
        value
    }
}

fn connected_box(app: &App, width: usize) -> Vec<Line<'static>> {
    let box_width = width.saturating_sub(4).max(10).min(width);
    let pad = width.saturating_sub(box_width) / 2;
    let inner_width = box_width.saturating_sub(2);
    let border = if ascii_mode() { "-" } else { "─" };
    let corner_left = if ascii_mode() { "+" } else { "╭" };
    let corner_right = if ascii_mode() { "+" } else { "╮" };
    let bottom_left = if ascii_mode() { "+" } else { "╰" };
    let bottom_right = if ascii_mode() { "+" } else { "╯" };
    let vertical = if ascii_mode() { "|" } else { "│" };
    let border_style = Style::default().fg(tint(CARD_BORDER));
    let label_style = Style::default().fg(tint(CARD_MUTED));
    let value_style = Style::default().fg(tint(CARD_TEXT));
    let padding = " ".repeat(pad);
    let row = |label: &str, value: &str| {
        let label_width = 10;
        let value_width = inner_width.saturating_sub(label_width + 1);
        let value = truncate(value, value_width);
        Line::from(vec![
            Span::raw(padding.clone()),
            Span::styled(vertical.to_string(), border_style),
            Span::styled(format!(" {:<label_width$}", label), label_style),
            Span::styled(format!("{:<value_width$}", value), value_style),
            Span::styled(vertical.to_string(), border_style),
        ])
    };
    vec![
        Line::from(vec![
            Span::raw(padding.clone()),
            Span::styled(
                format!("{corner_left}{}{corner_right}", border.repeat(inner_width)),
                border_style,
            ),
        ]),
        row("Gateway", &gateway_label(app)),
        row("Server", &display(app.cfg.portal())),
        Line::from(vec![
            Span::raw(padding),
            Span::styled(
                format!("{bottom_left}{}{bottom_right}", border.repeat(inner_width)),
                border_style,
            ),
        ]),
    ]
}

fn input_box(value: &str, width: usize, roomy: bool) -> Vec<Line<'static>> {
    let box_width = width.saturating_sub(4).max(10).min(width);
    let pad = width.saturating_sub(box_width) / 2;
    let suffix = if ascii_mode() { "v" } else { "▾" };
    let inner_width = box_width.saturating_sub(2);
    let content_width = inner_width.saturating_sub(2 + display_width(suffix));
    let value = truncate(value, content_width);
    let border = if ascii_mode() { "-" } else { "─" };
    let corner_left = if ascii_mode() { "+" } else { "╭" };
    let corner_right = if ascii_mode() { "+" } else { "╮" };
    let bottom_left = if ascii_mode() { "+" } else { "╰" };
    let bottom_right = if ascii_mode() { "+" } else { "╯" };
    let vertical = if ascii_mode() { "|" } else { "│" };
    let border_style = Style::default().fg(tint(CARD_BORDER));
    let field_style = Style::default().fg(tint(CARD_TEXT)).bg(tint(CARD_ALT));
    let suffix_style = Style::default().fg(tint(CARD_MUTED)).bg(tint(CARD_ALT));
    let content = format!(" {:<content_width$} ", value, content_width = content_width);
    let padding = " ".repeat(pad);
    let middle = |padding: &str| {
        Line::from(vec![
            Span::raw(padding.to_string()),
            Span::styled(vertical.to_string(), border_style),
            Span::styled(content.clone(), field_style),
            Span::styled(suffix.to_string(), suffix_style),
            Span::styled(vertical.to_string(), border_style),
        ])
    };

    if !roomy {
        return vec![middle(&padding)];
    }

    vec![
        Line::from(vec![
            Span::raw(padding.clone()),
            Span::styled(
                format!("{corner_left}{}{corner_right}", border.repeat(inner_width)),
                border_style,
            ),
        ]),
        middle(&padding),
        Line::from(vec![
            Span::raw(padding),
            Span::styled(
                format!("{bottom_left}{}{bottom_right}", border.repeat(inner_width)),
                border_style,
            ),
        ]),
    ]
}

fn button_line(app: &App, width: usize) -> Line<'static> {
    let label = match app.state() {
        VpnState::Connected => "Disconnect",
        VpnState::WaitingBrowser => "Cancel",
        VpnState::WaitingSudo | VpnState::Connecting | VpnState::Disconnecting => working(),
        VpnState::Error => "Retry",
        _ => "Connect",
    };
    let background = match app.state() {
        VpnState::Connected
        | VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting => CARD_ALT,
        _ => CARD_BLUE,
    };
    let foreground = match app.state() {
        VpnState::Connected
        | VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting => CARD_TEXT,
        _ => CARD_TEXT,
    };
    let button_width = width.saturating_sub(4).max(8).min(width);
    let pad = width.saturating_sub(button_width) / 2;
    let text = format!("{:^button_width$}", truncate(label, button_width));
    Line::from(vec![
        Span::raw(" ".repeat(pad)),
        Span::styled(
            text,
            Style::default()
                .fg(tint(foreground))
                .bg(tint(background))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(width.saturating_sub(pad + button_width))),
    ])
}

fn backend_summary(app: &App) -> String {
    let backend = match app.backend {
        Backend::Official => "official",
        Backend::Gpclient => "gpclient",
        Backend::None => "none",
    };
    format!("{backend}{}pref {}", separator(), app.preference.as_str())
}

fn center_line(text: impl Into<String>, style: Style) -> Line<'static> {
    Line::from(Span::styled(text.into(), style)).alignment(Alignment::Center)
}

fn chip_line(text: &str, width: usize) -> Line<'static> {
    let label = format!("  {text}  ");
    let label = truncate(&label, width);
    let pad = width.saturating_sub(display_width(&label)) / 2;
    Line::from(vec![
        Span::raw(" ".repeat(pad)),
        Span::styled(
            label.clone(),
            Style::default().fg(tint(CARD_MUTED)).bg(tint(CARD_ALT)),
        ),
        Span::raw(" ".repeat(width.saturating_sub(pad + display_width(&label)))),
    ])
}

fn edge_line(
    left: String,
    right: String,
    width: usize,
    left_style: Style,
    right_style: Style,
) -> Line<'static> {
    let right_width = display_width(&right);
    let left = truncate(&left, width.saturating_sub(right_width.saturating_add(1)));
    let left_width = display_width(&left);
    let gap = width.saturating_sub(left_width + right_width);
    Line::from(vec![
        Span::styled(left, left_style),
        Span::raw(" ".repeat(gap)),
        Span::styled(right, right_style),
    ])
}

fn state_style(state: VpnState) -> Style {
    Style::default().fg(match state {
        VpnState::Connected => tint(CARD_GREEN),
        VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting => tint(CARD_YELLOW),
        VpnState::Error => tint(CARD_RED),
        VpnState::NoBackend => tint(CARD_YELLOW),
        VpnState::Disconnected | VpnState::Unknown => tint(CARD_MUTED),
    })
}

fn draw_details(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type())
        .border_style(Style::default().fg(tint(CARD_BORDER)))
        .style(Style::default().bg(tint(CARD_SURFACE)))
        .title(" Details ");
    let inner = block.inner(area);
    let mut lines = Vec::new();
    if let Some(error) = &app.error {
        lines.push(error_line(&format!("Problem: {error}")));
        lines.push(Line::raw(""));
    }
    for (label, value) in [
        ("IP", &app.details.ip),
        ("Gateway", &app.details.gateway),
        ("Gateway IP", &app.details.gateway_ip),
        ("Protocol", &app.details.protocol),
        ("Uptime", &app.details.uptime),
    ] {
        if !value.is_empty() {
            lines.push(field_line(label, value));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "No connection details yet.",
            Style::default().fg(tint(CARD_MUTED)),
        )));
    }
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(Text::from(lines))
            .style(Style::default().bg(tint(CARD_SURFACE)))
            .wrap(Wrap { trim: false }),
        inner,
    );
}

fn draw_setup_page(frame: &mut Frame, app: &App, area: Rect) {
    let roomy = area.height >= 18;
    let warning = Style::default()
        .fg(tint(CARD_YELLOW))
        .add_modifier(Modifier::BOLD);
    let command = Style::default().fg(tint(CARD_BLUE));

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

fn error_line(message: &str) -> Line<'static> {
    Line::from(Span::styled(
        truncate(message, 240),
        Style::default()
            .fg(tint(CARD_RED))
            .add_modifier(Modifier::BOLD),
    ))
}

fn action_line(app: &App) -> Line<'static> {
    let mut spans = Vec::new();
    match app.state() {
        VpnState::Connected => {
            push_primary(&mut spans, "d", "Disconnect");
            push_secondary(&mut spans, "2 servers");
            push_secondary(&mut spans, "r refresh");
        }
        VpnState::Disconnected => {
            push_primary(&mut spans, "c", "Connect");
            push_secondary(&mut spans, "2 servers");
            push_secondary(&mut spans, "r refresh");
        }
        VpnState::Unknown => {
            push_primary(&mut spans, "r", "Refresh");
            push_secondary(&mut spans, "c connect");
            push_secondary(&mut spans, "2 servers");
        }
        VpnState::Error => {
            push_primary(&mut spans, "c", "Retry");
            push_secondary(&mut spans, "3 logs");
            push_secondary(&mut spans, "2 servers");
        }
        VpnState::NoBackend => {
            push_primary(&mut spans, "2", "Servers");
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
                    .fg(tint(CARD_YELLOW))
                    .add_modifier(Modifier::BOLD),
            ));
            push_secondary(&mut spans, "3 logs");
            push_secondary(&mut spans, "? help");
        }
    }
    Line::from(spans)
}

fn push_primary(spans: &mut Vec<Span<'static>>, key: &str, label: &str) {
    if !spans.is_empty() {
        spans.push(Span::raw("   "));
    }
    spans.push(Span::styled(
        format!("[{key}] {label}"),
        Style::default()
            .fg(tint(Color::Black))
            .bg(tint(CARD_BLUE))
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
            .fg(tint(CARD_MUTED))
            .add_modifier(Modifier::DIM),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn test_app(state: VpnState) -> App {
        let mut config = Config::default();
        config
            .add_profile("default".to_string(), "vpn.example.com".to_string())
            .unwrap();
        let mut app = App::new(config);
        app.installed = true;
        app.backend = Backend::Official;
        app.connection.reset(state);
        app
    }

    fn render(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect()
    }

    #[test]
    fn home_shows_state_identity_and_one_primary_action() {
        let text = render(&test_app(VpnState::Disconnected), 100, 32);
        assert!(text.contains("gp-tui"), "{text}");
        assert!(text.contains("Disconnected"), "{text}");
        assert!(text.contains("Server address"), "{text}");
        assert!(text.contains("vpn.example.com"), "{text}");
        assert!(text.contains("Portal"), "{text}");
        assert!(text.contains("Auto select"), "{text}");
        assert!(text.contains("Connect"), "{text}");
        assert!(text.contains("Details"), "{text}");
    }

    #[test]
    fn connected_gateway_shows_uptime_and_disconnect() {
        let mut app = test_app(VpnState::Connected);
        app.cfg.set_mode(ConnectMode::Gateway);
        app.cfg.set_gateway("gw.example.com".to_string());
        app.details.uptime = "01:02:03".to_string();

        let text = render(&app, 100, 32);
        assert!(text.contains("Gateway"), "{text}");
        assert!(text.contains("gw.example.com"), "{text}");
        assert!(text.contains("Active for 01:02:03"), "{text}");
        assert!(text.contains("Disconnect"), "{text}");
    }

    #[test]
    fn portal_mode_reports_auto_gateway_even_when_one_is_configured() {
        let mut app = test_app(VpnState::Disconnected);
        app.cfg.set_gateway("unused.example.com".to_string());

        let text = render(&app, 100, 32);
        assert!(text.contains("Auto select"), "{text}");
        assert!(!text.contains("unused.example.com"), "{text}");
    }

    #[test]
    fn narrow_home_keeps_state_action_and_identity_visible() {
        for (width, height) in [(60, 16), (80, 24)] {
            let text = render(&test_app(VpnState::Disconnected), width, height);
            assert!(text.contains("Disconnected"), "{width}x{height}: {text}");
            assert!(text.contains("Connect"), "{width}x{height}: {text}");
            assert!(text.contains("Server address"), "{width}x{height}: {text}");
            assert!(text.contains("vpn.example.com"), "{width}x{height}: {text}");
            assert!(text.contains("Portal"), "{width}x{height}: {text}");
            assert!(text.contains("Auto select"), "{width}x{height}: {text}");
            assert!(
                text.contains("official") && text.contains("pref auto"),
                "{width}x{height}: {text}"
            );
        }
    }
}
