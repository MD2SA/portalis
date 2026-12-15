//! Incremental `tail -F` style follower for backend log files.
//!
//! A [`LogTailer`] remembers the byte offset and file identity of the last
//! read, so each [`LogTailer::poll`] only reads newly appended bytes instead of
//! the whole file. It copes with the cases a long-lived viewer sees in practice:
//!
//! * the file does not exist yet (gpclient has never run) or disappears;
//! * the file is truncated in place (`gpclient_start` recreates it with
//!   `File::create` on every connect);
//! * the file is rotated, i.e. replaced by a new inode at the same path;
//! * a writer is half-way through a line (the partial tail is held back until
//!   its newline arrives).
//!
//! The tailer is synchronous and pure IO; callers run it on a background
//! thread.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// On first open, start this many bytes before the end so the viewer shows
/// recent context without reading a huge historic file.
pub const DEFAULT_INITIAL_BACKLOG: u64 = 64 * 1024;
/// Upper bound for one poll. A writer that floods the file is read across
/// several polls instead of stalling on one giant allocation.
pub const DEFAULT_MAX_READ: u64 = 1024 * 1024;
/// A line longer than this without a newline is emitted as-is so a binary or
/// runaway writer cannot grow the pending buffer without bound.
const MAX_PENDING_LINE: usize = 64 * 1024;

/// What changed about the followed file during one poll, besides new lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailNotice {
    /// The file was opened for the first time (or reappeared after missing).
    Opened,
    /// The file shrank below the last read offset; reading restarted at 0.
    Truncated,
    /// The path now names a different file; reading restarted at 0.
    Rotated,
    /// The file does not exist (or vanished since the last poll).
    Missing,
}

/// Result of one [`LogTailer::poll`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TailUpdate {
    /// Complete new lines, without trailing `\n` / `\r\n`.
    pub lines: Vec<String>,
    /// File lifecycle changes observed during this poll, in order.
    pub notices: Vec<TailNotice>,
}

impl TailUpdate {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.notices.is_empty()
    }
}

/// Identity of the file behind the path, used to detect rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
}

fn file_id(metadata: &fs::Metadata) -> FileId {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileId {
            dev: metadata.dev(),
            ino: metadata.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        FileId { dev: 0, ino: 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TailState {
    /// Never polled.
    Fresh,
    /// Last poll found no file.
    Missing,
    /// Following an open file.
    Open,
}

/// Follows one log file by path.
#[derive(Debug)]
pub struct LogTailer {
    path: PathBuf,
    file: Option<File>,
    id: Option<FileId>,
    offset: u64,
    pending: Vec<u8>,
    state: TailState,
    initial_backlog: u64,
    max_read: u64,
}

impl LogTailer {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            file: None,
            id: None,
            offset: 0,
            pending: Vec::new(),
            state: TailState::Fresh,
            initial_backlog: DEFAULT_INITIAL_BACKLOG,
            max_read: DEFAULT_MAX_READ,
        }
    }

    /// Override how much existing content the first open shows.
    pub fn with_initial_backlog(mut self, bytes: u64) -> Self {
        self.initial_backlog = bytes;
        self
    }

    /// Override the per-poll read cap.
    pub fn with_max_read(mut self, bytes: u64) -> Self {
        self.max_read = bytes.max(1);
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Byte offset of the next read in the current file.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Read whatever was appended since the last poll.
    ///
    /// IO errors other than "not found" are returned; the tailer stays usable
    /// and simply retries on the next poll.
    pub fn poll(&mut self) -> io::Result<TailUpdate> {
        let mut update = TailUpdate::default();

        let metadata = match fs::metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.state != TailState::Missing {
                    self.flush_pending(&mut update);
                    update.notices.push(TailNotice::Missing);
                }
                self.reset(TailState::Missing);
                return Ok(update);
            }
            Err(error) => return Err(error),
        };
        let id = file_id(&metadata);
        let len = metadata.len();

        match self.state {
            TailState::Fresh => {
                self.open(id)?;
                // Show recent context but never start mid-line: skip to the
                // first newline after the backlog start.
                let start = len.saturating_sub(self.initial_backlog);
                self.offset = start;
                if start > 0 {
                    self.skip_partial_line(len)?;
                }
                update.notices.push(TailNotice::Opened);
            }
            TailState::Missing => {
                // A file that appears while we watch is new content: read it
                // from the beginning.
                self.open(id)?;
                self.offset = 0;
                update.notices.push(TailNotice::Opened);
            }
            TailState::Open => {
                if self.id != Some(id) {
                    // Drain whatever the writer added to the old file before
                    // it was moved away, then switch to the new one.
                    let old_len = match self.file.as_ref().map(File::metadata) {
                        Some(Ok(metadata)) => metadata.len(),
                        _ => self.offset,
                    };
                    self.read_new(old_len, &mut update)?;
                    self.flush_pending(&mut update);
                    self.open(id)?;
                    self.offset = 0;
                    update.notices.push(TailNotice::Rotated);
                } else if len < self.offset {
                    self.pending.clear();
                    self.offset = 0;
                    update.notices.push(TailNotice::Truncated);
                }
            }
        }

        self.read_new(len, &mut update)?;
        Ok(update)
    }

    fn reset(&mut self, state: TailState) {
        self.file = None;
        self.id = None;
        self.offset = 0;
        self.pending.clear();
        self.state = state;
    }

    fn open(&mut self, id: FileId) -> io::Result<()> {
        let file = File::open(&self.path)?;
        self.file = Some(file);
        self.id = Some(id);
        self.pending.clear();
        self.state = TailState::Open;
        Ok(())
    }

    /// Advance `offset` past the next `\n` (bounded by `len`).
    fn skip_partial_line(&mut self, len: u64) -> io::Result<()> {
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        file.seek(SeekFrom::Start(self.offset - 1))?;
        let mut byte = [0u8; 1];
        // If the byte just before the backlog start is a newline, we already
        // start on a line boundary.
        if file.read(&mut byte)? == 1 && byte[0] == b'\n' {
            return Ok(());
        }
        let mut buffer = [0u8; 4096];
        while self.offset < len {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            if let Some(position) = buffer[..read].iter().position(|byte| *byte == b'\n') {
                self.offset += position as u64 + 1;
                return Ok(());
            }
            self.offset += read as u64;
        }
        Ok(())
    }

    fn read_new(&mut self, len: u64, update: &mut TailUpdate) -> io::Result<()> {
        if len <= self.offset {
            return Ok(());
        }
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        let want = (len - self.offset).min(self.max_read);
        file.seek(SeekFrom::Start(self.offset))?;
        let mut chunk = Vec::with_capacity(want as usize);
        file.by_ref().take(want).read_to_end(&mut chunk)?;
        self.offset += chunk.len() as u64;

        self.pending.extend_from_slice(&chunk);
        let mut start = 0;
        while let Some(position) = self.pending[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + position;
            update.lines.push(decode_line(&self.pending[start..end]));
            start = end + 1;
        }
        self.pending.drain(..start);
        if self.pending.len() > MAX_PENDING_LINE {
            self.flush_pending(update);
        }
        Ok(())
    }

    fn flush_pending(&mut self, update: &mut TailUpdate) {
        if !self.pending.is_empty() {
            update.lines.push(decode_line(&self.pending));
            self.pending.clear();
        }
    }
}

fn decode_line(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir() -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "gp-tui-logtail-{}-{}",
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

        // Same inode, shorter content: what `File::create` does on reconnect.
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
        // Longer than the old file, so a size check alone would miss it.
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
}
