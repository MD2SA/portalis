use super::search::{backspace_at, delete_at, insert_at};
use super::*;

fn backend_label() -> Arc<str> {
    Arc::from("gpclient")
}

#[test]
fn appends_are_stamped_and_capped_at_the_limit() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "first");
    assert_eq!(buffer.merged().len(), 1);
    let merged = buffer.merged();
    assert_eq!(merged.first().unwrap().at, "10:00:00");

    for index in 0..MAX_LOG_LINES + 5 {
        buffer.push_at("10:00:01", format!("line {index}"));
    }

    assert_eq!(buffer.merged().len(), MAX_LOG_LINES);
    let merged = buffer.merged();
    assert_eq!(merged.first().unwrap().text, "line 5");
    assert_eq!(
        merged.last().unwrap().text,
        format!("line {}", MAX_LOG_LINES + 4)
    );
    assert!(merged.iter().all(|entry| entry.at == "10:00:01"));
}

#[test]
fn backend_lines_have_their_own_cap_and_do_not_evict_engine_events() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "engine event");
    let label = backend_label();
    buffer.push_backend_lines(
        "10:00:01",
        &label,
        (0..MAX_BACKEND_LINES + 10).map(|index| format!("backend {index}")),
    );

    assert_eq!(
        buffer
            .merged()
            .iter()
            .filter(|entry| entry.source == LogSource::Engine)
            .count(),
        1
    );
    assert_eq!(buffer.total_len(), 1 + MAX_BACKEND_LINES);
    assert_eq!(buffer.text(), "10:00:00 engine event");
    let merged = buffer.merged();
    assert_eq!(merged[0].text, "engine event");
    assert_eq!(merged[1].text, "backend 10");
}

#[test]
fn merged_view_interleaves_sources_in_arrival_order() {
    let mut buffer = LogBuffer::default();
    let label = backend_label();
    buffer.push_at("10:00:00", "a");
    buffer.push_backend_lines("10:00:01", &label, ["b", "c"]);
    buffer.push_at("10:00:02", "d");
    buffer.push_backend_lines("10:00:03", &label, ["e"]);

    let texts: Vec<&str> = buffer
        .merged()
        .into_iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(texts, vec!["a", "b", "c", "d", "e"]);
    assert_eq!(buffer.merged()[1].source.label(), "gpclient");
    assert_eq!(buffer.merged()[0].source, LogSource::Engine);
}

#[test]
fn follow_defaults_on_and_toggles_without_dropping_lines() {
    let mut buffer = LogBuffer::default();
    assert!(buffer.is_following());

    buffer.push_at("10:00:00", "one");
    buffer.set_following(false);
    assert!(!buffer.is_following());
    buffer.push_at("10:00:01", "two");

    assert_eq!(buffer.merged().len(), 2);
    assert!(!buffer.is_following());

    buffer.toggle_follow();
    assert!(buffer.is_following());
}

#[test]
fn clear_empties_both_rings_and_keeps_follow_state() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "one");
    buffer.push_backend_lines("10:00:00", &backend_label(), ["two"]);
    buffer.set_following(false);
    buffer.clear();

    assert!(buffer.is_empty());
    assert_eq!(buffer.total_len(), 0);
    assert_eq!(buffer.text(), "");
    assert!(!buffer.is_following());
}

#[test]
fn multiline_and_blank_lines_become_separate_entries() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "one\r\n\r\ntwo\n");

    let texts: Vec<&str> = buffer
        .merged()
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(texts, vec!["one", "two"]);
}

#[test]
fn copy_text_includes_one_timestamp_per_line() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "one");
    buffer.push_at("10:00:01", "two");

    assert_eq!(buffer.text(), "10:00:00 one\n10:00:01 two");
}

#[test]
fn levels_are_classified_from_tokens_and_words() {
    assert_eq!(
        LogLevel::classify("[2024-01-01T00:00:00Z ERROR gpclient] boom"),
        LogLevel::Error
    );
    assert_eq!(
        LogLevel::classify("[2024-01-01T00:00:00Z WARN gpclient] slow"),
        LogLevel::Warn
    );
    assert_eq!(
        LogLevel::classify("[.. INFO gpclient] retry after error"),
        LogLevel::Info
    );
    assert_eq!(LogLevel::classify("DEBUG tun setup"), LogLevel::Debug);
    assert_eq!(
        LogLevel::classify("gpclient exited: connection refused"),
        LogLevel::Error
    );
    assert_eq!(LogLevel::classify("sign-in timed out"), LogLevel::Warn);
    assert_eq!(LogLevel::classify("Tunnel connected"), LogLevel::Info);
}

#[test]
fn explicit_engine_levels_are_kept() {
    let mut buffer = LogBuffer::default();
    buffer.push_engine_now(LogLevel::Error, "Error: x");
    buffer.push_engine_now(LogLevel::Info, "State → Connecting");
    let levels: Vec<LogLevel> = buffer.merged().iter().map(|entry| entry.level).collect();
    assert_eq!(levels, vec![LogLevel::Error, LogLevel::Info]);
}

#[test]
fn search_cursor_editing() {
    let mut text = "abd".to_string();
    let cursor = insert_at(&mut text, 2, "c");
    assert_eq!((text.as_str(), cursor), ("abcd", 3));
    assert_eq!(backspace_at(&mut text, 1), 0);
    assert_eq!(text, "bcd");
    delete_at(&mut text, 1);
    assert_eq!(text, "bd");
    assert_eq!(backspace_at(&mut text, 0), 0);
    let mut text = "é".to_string();
    assert_eq!(insert_at(&mut text, 9, "x"), 2);
    assert_eq!(text, "éx");
}

#[test]
fn filter_matches_search_source_and_level() {
    let mut buffer = LogBuffer::default();
    let label = backend_label();
    buffer.push_at("10:00:00", "Tunnel connected");
    buffer.push_backend_lines("10:00:01", &label, ["ERROR tls handshake", "INFO hello"]);
    let merged = buffer.merged();

    let all = LogFilter::default();
    assert!(!all.is_active());
    assert_eq!(merged.iter().filter(|e| all.matches(e)).count(), 3);

    let search = LogFilter {
        query: "  TLS ".to_string(),
        ..LogFilter::default()
    };
    assert!(search.is_active());
    assert_eq!(merged.iter().filter(|e| search.matches(e)).count(), 1);

    let by_source_label = LogFilter {
        query: "gpclient".to_string(),
        ..LogFilter::default()
    };
    assert_eq!(
        merged.iter().filter(|e| by_source_label.matches(e)).count(),
        2
    );

    let engine = LogFilter {
        source: SourceFilter::Engine,
        ..LogFilter::default()
    };
    assert_eq!(merged.iter().filter(|e| engine.matches(e)).count(), 1);

    let errors = LogFilter {
        min_level: Some(LogLevel::Error),
        ..LogFilter::default()
    };
    let matched: Vec<&str> = merged
        .iter()
        .filter(|e| errors.matches(e))
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(matched, vec!["ERROR tls handshake"]);
}

#[test]
fn level_filter_cycles_back_to_all() {
    let mut level = None;
    let mut seen = Vec::new();
    for _ in 0..4 {
        level = next_level_filter(level);
        seen.push(level);
    }
    assert_eq!(
        seen,
        vec![
            Some(LogLevel::Info),
            Some(LogLevel::Warn),
            Some(LogLevel::Error),
            None
        ]
    );
    assert_eq!(SourceFilter::All.next().next().next(), SourceFilter::All);
}

#[test]
fn export_has_header_context_and_redacted_lines() {
    let mut buffer = LogBuffer::default();
    buffer.push_at("10:00:00", "Tunnel connected");
    buffer.push_backend_lines(
        "10:00:01",
        &backend_label(),
        [
            "POST login.esp prelogin-cookie=SECRETVALUE&user=alice",
            "Authorization: Bearer abc.def.ghi",
        ],
    );
    let filter = LogFilter::default();
    let text = format_export(
        Some("State: Connected\nProfile: Work\n"),
        &filter,
        "2026-12-15 10:00:02",
        buffer.merged(),
    );

    assert!(text.starts_with(&format!(
        "portalis v{} log export\n",
        portalis_core::VERSION
    )));
    assert!(text.contains("Exported: 2026-12-15 10:00:02"));
    assert!(text.contains("Filter: All sources · All levels"));
    assert!(text.contains("State: Connected\nProfile: Work\n"));
    assert!(text.contains("--- Log (3 line(s)) ---"));
    assert!(text.contains("10:00:00 [app] INFO  Tunnel connected"));
    assert!(text.contains("prelogin-cookie=[REDACTED]&user=alice"));
    assert!(text.contains("Authorization: [REDACTED]"));
    assert!(!text.contains("SECRETVALUE"));
    assert!(!text.contains("abc.def.ghi"));
}

#[test]
fn export_without_context_says_so() {
    let text = format_export(None, &LogFilter::default(), "now", std::iter::empty());
    assert!(text.contains("Connection context: not available yet"));
    assert!(text.contains("--- Log (0 line(s)) ---"));
}

#[test]
fn export_file_is_private_and_parent_is_created() {
    let dir = std::env::temp_dir().join(format!("portalis-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("nested/out.log");
    write_export(&path, "hello\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn log_row_label_names_time_source_level_and_text() {
    let entry = LogEntry {
        seq: 1,
        at: "10:00:00".to_string(),
        source: LogSource::Backend("gpclient".into()),
        level: LogLevel::Error,
        text: "tunnel dropped".to_string(),
    };
    assert_eq!(
        log_row_label(&entry),
        "10:00:00 gpclient. ERROR. tunnel dropped"
    );
}
