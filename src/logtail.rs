//! Incremental `tail -F` style follower for backend log files.
//!

// Handles a missing file, in-place truncation (`gpclient_start` recreates with `File::create`),
// rotation to a new inode, and a half-written last line.
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// On first open, start this many bytes before the end so the viewer shows recent context without reading a huge historic file.
pub const DEFAULT_INITIAL_BACKLOG: u64 = 64 * 1024;
// A flooding writer is read across several polls instead of one giant allocation.
pub const DEFAULT_MAX_READ: u64 = 1024 * 1024;
// Emitted as-is so a binary or runaway writer cannot grow the pending buffer without bound.
const MAX_PENDING_LINE: usize = 64 * 1024;

/// What changed about the followed file during one poll, besides new lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailNotice {
    Opened,
    Truncated,
    Rotated,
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
    Fresh,
    Missing,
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
mod tests;
