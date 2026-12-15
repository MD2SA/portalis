//! Local wall-clock timestamps for log lines.
//!
//! Log entries are stamped when the app receives them: old `gpclient.log`
//! lines have no reliable time of their own, and the arrival time is what the
//! user sees while watching the connection.

use std::time::{SystemTime, UNIX_EPOCH};

fn local_now() -> Option<libc::tm> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: `localtime_r` only writes through the pointer for the duration
    // of the call and keeps no reference to it.
    let converted = unsafe { libc::localtime_r(&seconds, &mut local) };
    (!converted.is_null()).then_some(local)
}

/// `HH:MM:SS` in the machine's local timezone.
pub fn timestamp() -> String {
    match local_now() {
        Some(local) => format!(
            "{:02}:{:02}:{:02}",
            local.tm_hour, local.tm_min, local.tm_sec
        ),
        None => "--:--:--".to_string(),
    }
}

/// `YYYY-MM-DD HH:MM:SS` in the machine's local timezone, for export headers.
pub fn datetime() -> String {
    match local_now() {
        Some(local) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.tm_year + 1900,
            local.tm_mon + 1,
            local.tm_mday,
            local.tm_hour,
            local.tm_min,
            local.tm_sec
        ),
        None => "unknown time".to_string(),
    }
}

/// `YYYYMMDD-HHMMSS`, safe for file names.
pub fn file_stamp() -> String {
    match local_now() {
        Some(local) => format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            local.tm_year + 1900,
            local.tm_mon + 1,
            local.tm_mday,
            local.tm_hour,
            local.tm_min,
            local.tm_sec
        ),
        None => "00000000-000000".to_string(),
    }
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

    #[test]
    fn date_stamps_have_fixed_shapes() {
        let stamp = datetime();
        assert_eq!(stamp.len(), 19, "unexpected datetime: {stamp:?}");
        assert_eq!(&stamp[4..5], "-");
        let file = file_stamp();
        assert_eq!(file.len(), 15, "unexpected file stamp: {file:?}");
        assert!(file
            .chars()
            .enumerate()
            .all(|(index, character)| index == 8 || character.is_ascii_digit()));
    }
}
