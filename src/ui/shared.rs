use crate::app::VpnState;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(super) const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
pub(super) const SPINNER_ASCII: [&str; 4] = ["|", "/", "-", "\\"];

// Dark desktop-card palette used by the Home and Settings surfaces. These
// are only ever rendered through `tint`, so NO_COLOR keeps the terminal's own
// colors rather than forcing a dark theme.
pub(super) const CARD_BG: Color = Color::Rgb(24, 24, 27);
pub(super) const CARD_SURFACE: Color = Color::Rgb(32, 32, 36);
pub(super) const CARD_ALT: Color = Color::Rgb(39, 39, 42);
pub(super) const CARD_BORDER: Color = Color::Rgb(63, 63, 70);
pub(super) const CARD_TEXT: Color = Color::Rgb(244, 244, 245);
pub(super) const CARD_MUTED: Color = Color::Rgb(161, 161, 170);
pub(super) const CARD_BLUE: Color = Color::Rgb(59, 130, 246);
pub(super) const CARD_GREEN: Color = Color::Rgb(34, 197, 94);
pub(super) const CARD_RED: Color = Color::Red;
pub(super) const CARD_YELLOW: Color = Color::Rgb(234, 179, 8);

pub(crate) fn ascii_mode() -> bool {
    std::env::var_os("GP_TUI_ASCII").is_some()
        || std::env::var("TERM")
            .map(|term| term == "linux" || term == "dumb")
            .unwrap_or(false)
}

pub(super) fn tint(color: Color) -> Color {
    if std::env::var_os("NO_COLOR").is_some() {
        Color::Reset
    } else {
        color
    }
}

pub(super) fn separator() -> &'static str {
    if ascii_mode() {
        " | "
    } else {
        " · "
    }
}

pub(super) fn cursor() -> &'static str {
    if ascii_mode() {
        "|"
    } else {
        "█"
    }
}

pub(super) fn spinner(tick: u64) -> &'static str {
    if ascii_mode() {
        SPINNER_ASCII[(tick as usize / 2) % SPINNER_ASCII.len()]
    } else {
        SPINNER[(tick as usize / 2) % SPINNER.len()]
    }
}

pub(super) fn panel(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(if ascii_mode() {
            BorderType::Plain
        } else {
            BorderType::Rounded
        })
        .title(title.to_string())
}
pub(super) fn tab_span(label: &str, active: bool) -> Span<'static> {
    if active {
        Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(tint(Color::Black))
                .bg(tint(Color::Cyan))
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(format!(" {label} "), Style::default().fg(tint(Color::Gray)))
    }
}
pub(super) fn field_line(label: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{label}: "),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::raw(value.to_string()),
    ])
}

pub(super) fn display(value: &str) -> String {
    if value.is_empty() {
        "(not set)".to_string()
    } else {
        value.to_string()
    }
}

pub(super) fn state_dot(state: VpnState) -> &'static str {
    if ascii_mode() {
        state.ascii_dot()
    } else {
        state.dot()
    }
}

/// Label for an operation that is in progress, with an ASCII fallback.
pub(super) fn working() -> &'static str {
    if ascii_mode() {
        "Working..."
    } else {
        "Working…"
    }
}

/// Compact age such as `4s`, `2m 05s` or `1h 12m`.
pub(super) fn age_label(age: std::time::Duration) -> String {
    let seconds = age.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

pub(super) fn state_hue(state: VpnState) -> Color {
    match state {
        VpnState::Connected => Color::Green,
        VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting => Color::Yellow,
        VpnState::NoBackend => Color::Yellow,
        VpnState::Error => Color::Red,
        VpnState::Disconnected | VpnState::Unknown => Color::Gray,
    }
}

pub(super) fn state_color(state: VpnState) -> Color {
    tint(state_hue(state))
}

/// Terminal cell width of a string. CJK characters and emoji occupy two cells,
/// while combining marks occupy none.
pub(super) fn display_width(value: &str) -> usize {
    UnicodeWidthStr::width(value)
}

/// Display clusters keep zero-width marks and joiners attached to their base
/// character so truncation never leaves a dangling accent or joiner.
fn display_clusters(value: &str) -> Vec<(usize, usize)> {
    let mut clusters = Vec::new();
    let mut start = 0;
    let mut previous_was_joiner = false;
    for (index, character) in value.char_indices() {
        if index > start {
            let attaches = character.width().unwrap_or(0) == 0
                || previous_was_joiner
                || character == '\u{200d}';
            if !attaches {
                clusters.push((start, index));
                start = index;
            }
        }
        previous_was_joiner = character == '\u{200d}';
    }
    if start < value.len() {
        clusters.push((start, value.len()));
    }
    clusters
}

fn take_width(value: &str, max: usize) -> String {
    let mut taken = String::new();
    let mut used = 0;
    for (start, end) in display_clusters(value) {
        let cluster = &value[start..end];
        let width = display_width(cluster);
        if used + width > max {
            break;
        }
        taken.push_str(cluster);
        used += width;
    }
    taken
}

fn take_width_from_right(value: &str, max: usize) -> String {
    let mut taken = Vec::new();
    let mut used = 0;
    for (start, end) in display_clusters(value).into_iter().rev() {
        let cluster = &value[start..end];
        let width = display_width(cluster);
        if used + width > max {
            break;
        }
        taken.push(cluster);
        used += width;
    }
    taken.into_iter().rev().collect()
}

pub(super) fn truncate(value: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if display_width(value) <= max {
        return value.to_string();
    }
    let suffix = if ascii_mode() { "..." } else { "…" };
    let suffix_width = display_width(suffix);
    if max < suffix_width {
        return take_width(value, max);
    }
    if max == suffix_width {
        return suffix.to_string();
    }
    let mut truncated = take_width(value, max - suffix_width);
    truncated.push_str(suffix);
    truncated
}

pub(super) fn pad_to(value: String, width: usize) -> String {
    let length = display_width(&value);
    if length >= width {
        value
    } else {
        format!("{value}{}", " ".repeat(width - length))
    }
}

/// Single-line editor viewport that keeps the cursor attached to the tail of
/// the value, even when the value is wider than the available space.
pub(super) fn editor_viewport(value: &str, width: usize) -> String {
    let cursor = cursor();
    let cursor_width = display_width(cursor);
    if width == 0 {
        return String::new();
    }
    if width <= cursor_width {
        return take_width(cursor, width);
    }
    let budget = width - cursor_width;
    if display_width(value) <= budget {
        return format!("{value}{cursor}");
    }
    let ellipsis = if ascii_mode() { "..." } else { "…" };
    let ellipsis_width = display_width(ellipsis);
    if budget <= ellipsis_width {
        return format!("{}{cursor}", take_width(ellipsis, budget));
    }
    format!(
        "{ellipsis}{}{cursor}",
        take_width_from_right(value, budget - ellipsis_width)
    )
}
