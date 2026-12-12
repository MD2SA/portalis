//! Local wall-clock timestamps for log lines.
//!
//! Log entries are stamped when the TUI receives them: old `gpclient.log`
//! lines have no reliable time of their own, and the arrival time is what the
//! user sees while watching the connection.

use std::time::{SystemTime, UNIX_EPOCH};

/// `HH:MM:SS` in the machine's local timezone.
pub fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `localtime_r` only writes through the pointer for the duration
    // of the call and keeps no reference to it.
    let converted = unsafe { libc::localtime_r(&seconds, &mut local) };
    if converted.is_null() {
        return "--:--:--".to_string();
    }
    format!(
        "{:02}:{:02}:{:02}",
        local.tm_hour, local.tm_min, local.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_a_fixed_width_clock() {
        let stamp = timestamp();
        assert_eq!(stamp.len(), 8, "unexpected timestamp: {stamp:?}");
        assert_eq!(stamp.as_bytes()[2], b':');
        assert_eq!(stamp.as_bytes()[5], b':');
        assert!(stamp
            .chars()
            .enumerate()
            .all(|(index, character)| index == 2 || index == 5 || character.is_ascii_digit()));
    }
}
