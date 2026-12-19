use super::*;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

fn temp_dir() -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "portalis-logtail-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn append(path: &Path, text: &str) {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

#[test]
fn reads_existing_content_then_only_appended_lines() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "one\ntwo\n");

    let mut tailer = LogTailer::new(&path);
    let first = tailer.poll().unwrap();
    assert_eq!(first.lines, vec!["one", "two"]);
    assert_eq!(first.notices, vec![TailNotice::Opened]);

    assert!(tailer.poll().unwrap().is_empty());

    append(&path, "three\r\nfour\n");
    let next = tailer.poll().unwrap();
    assert_eq!(next.lines, vec!["three", "four"]);
    assert!(next.notices.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn holds_back_a_partial_line_until_its_newline_arrives() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "");
    let mut tailer = LogTailer::new(&path);
    tailer.poll().unwrap();

    append(&path, "hal");
    assert!(tailer.poll().unwrap().lines.is_empty());
    append(&path, "f\nnext");
    assert_eq!(tailer.poll().unwrap().lines, vec!["half"]);
    append(&path, "\n");
    assert_eq!(tailer.poll().unwrap().lines, vec!["next"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn initial_backlog_starts_on_a_line_boundary() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "aaaaaaaaaa\nbbbb\ncccc\n");

    let mut tailer = LogTailer::new(&path).with_initial_backlog(8);
    assert_eq!(tailer.poll().unwrap().lines, vec!["cccc"]);

    let mut exact = LogTailer::new(&path).with_initial_backlog(10);
    assert_eq!(exact.poll().unwrap().lines, vec!["bbbb", "cccc"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn truncation_restarts_from_the_beginning() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "old line one\nold line two\n");
    let mut tailer = LogTailer::new(&path);
    tailer.poll().unwrap();

    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(0).unwrap();
    drop(file);
    append(&path, "new\n");

    let update = tailer.poll().unwrap();
    assert_eq!(update.notices, vec![TailNotice::Truncated]);
    assert_eq!(update.lines, vec!["new"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rotation_switches_to_the_new_file() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "before rotate\n");
    let mut tailer = LogTailer::new(&path);
    tailer.poll().unwrap();
    append(&path, "last of old");

    fs::rename(&path, dir.join("gpclient.log.1")).unwrap();
    append(&path, "first of the rotated replacement file\n");

    let update = tailer.poll().unwrap();
    assert_eq!(update.notices, vec![TailNotice::Rotated]);
    assert_eq!(
        update.lines,
        vec!["last of old", "first of the rotated replacement file"]
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_file_is_reported_once_and_picked_up_when_created() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    let mut tailer = LogTailer::new(&path);

    let first = tailer.poll().unwrap();
    assert_eq!(first.notices, vec![TailNotice::Missing]);
    assert!(tailer.poll().unwrap().is_empty());

    append(&path, "hello\n");
    let created = tailer.poll().unwrap();
    assert_eq!(created.notices, vec![TailNotice::Opened]);
    assert_eq!(created.lines, vec!["hello"]);

    fs::remove_file(&path).unwrap();
    assert_eq!(tailer.poll().unwrap().notices, vec![TailNotice::Missing]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn large_appends_are_read_across_several_polls() {
    let dir = temp_dir();
    let path = dir.join("gpclient.log");
    append(&path, "");
    let mut tailer = LogTailer::new(&path).with_max_read(8);
    tailer.poll().unwrap();

    append(&path, "line-001\nline-002\nline-003\n");
    let mut lines = Vec::new();
    for _ in 0..10 {
        lines.extend(tailer.poll().unwrap().lines);
    }
    assert_eq!(lines, vec!["line-001", "line-002", "line-003"]);
    assert_eq!(tailer.offset(), 27);
    fs::remove_dir_all(dir).unwrap();
}
