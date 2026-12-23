use super::Details;

pub fn parse_status(text: &str) -> String {
    let lower = text.to_lowercase();
    if lower.contains("disconnected") || lower.contains("not connected") {
        "Disconnected".to_string()
    } else if lower.contains("disconnecting") {
        // VpnState::from_snapshot does not recognize Disconnecting yet.
        "Unknown".to_string()
    } else if lower.contains("connected") {
        "Connected".to_string()
    } else if lower.contains("connecting") {
        "Connecting".to_string()
    } else {
        "Unknown".to_string()
    }
}

pub fn parse_details(text: &str) -> Details {
    let mut details = Details::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().to_string();
        match key {
            "Assigned IP Address" => details.ip = value,
            "Gateway Name" => details.gateway = value,
            "Gateway IP Address" => details.gateway_ip = value,
            "Protocol" => details.protocol = value,
            "Uptime(sec)" => details.uptime = format_uptime(&value),
            _ => {}
        }
    }
    details
}

fn format_uptime(value: &str) -> String {
    let Ok(seconds) = value.parse::<u64>() else {
        return value.to_string();
    };
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

pub fn parse_ssl_only(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    if !(lower.contains("ssl only") || lower.contains("ssl-only")) {
        return None;
    }
    if lower.contains("yes") || lower.contains("enabled") {
        Some(true)
    } else if lower.contains("no") || lower.contains("disabled") {
        Some(false)
    } else {
        None
    }
}

pub fn clean_output(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for character in chars.by_ref() {
                        if ('@'..='~').contains(&character) {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            '\x08' => {
                output.pop();
            }
            _ => output.push(character),
        }
    }
    output
}

pub(crate) fn combine_bytes(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stdout).to_string();
    text.push_str(&String::from_utf8_lossy(stderr));
    clean_output(&text)
}

pub(crate) fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn error_message(text: &str, action: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        format!("{action} failed")
    } else {
        text.to_string()
    }
}

pub(crate) fn plain_command(program: &str, args: &[String]) -> String {
    let mut text = program.to_string();
    for arg in args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}
