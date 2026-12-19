use super::*;

const TAIL_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Status of one followed backend file, shown in the footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TailSource {
    pub(crate) label: Arc<str>,
    pub(crate) path: PathBuf,
    pub(crate) status: TailStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TailStatus {
    Waiting,
    Following,
    Missing,
    Error(String),
}

enum TailMessage {
    Lines { index: usize, lines: Vec<String> },
    Notice { index: usize, notice: TailNotice },
    Error { index: usize, error: String },
}

fn spawn_tail_thread(files: Vec<PathBuf>) -> Receiver<TailMessage> {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("portalis-log-tail".to_string())
        .spawn(move || run_tail_thread(files, tx));
    if let Err(error) = spawned {
        eprintln!("portalis: could not start the log tail thread: {error}");
    }
    rx
}

fn run_tail_thread(files: Vec<PathBuf>, tx: Sender<TailMessage>) {
    let mut tailers: Vec<LogTailer> = files.into_iter().map(LogTailer::new).collect();
    let mut last_error: Vec<Option<String>> = vec![None; tailers.len()];
    loop {
        for (index, tailer) in tailers.iter_mut().enumerate() {
            let message = match tailer.poll() {
                Ok(update) => {
                    last_error[index] = None;
                    for notice in update.notices {
                        if tx.send(TailMessage::Notice { index, notice }).is_err() {
                            return;
                        }
                    }
                    if update.lines.is_empty() {
                        continue;
                    }
                    TailMessage::Lines {
                        index,
                        lines: update.lines,
                    }
                }
                Err(error) => {
                    let error = error.to_string();
                    if last_error[index].as_deref() == Some(error.as_str()) {
                        continue;
                    }
                    last_error[index] = Some(error.clone());
                    TailMessage::Error { index, error }
                }
            };
            if tx.send(message).is_err() {
                return;
            }
        }
        thread::sleep(TAIL_POLL_INTERVAL);
    }
}

/// GPUI entity wrapper around [`LogBuffer`].
#[derive(Default)]
pub(crate) struct LogStore {
    buffer: LogBuffer,
    snapshot: Option<EngineSnapshot>,
    sources: Vec<TailSource>,
    tail_task: Option<Task<()>>,
}

impl LogStore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Start following every backend log file.
    pub(crate) fn start_tailing(&mut self, cx: &mut Context<Self>) {
        if self.tail_task.is_some() {
            return;
        }
        let files = portalis_core::backend_api::log_files();
        self.sources = files
            .iter()
            .map(|file| TailSource {
                label: Arc::from(file.label.as_str()),
                path: file.path.clone(),
                status: TailStatus::Waiting,
            })
            .collect();
        let receiver = spawn_tail_thread(files.into_iter().map(|file| file.path).collect());
        self.tail_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TAIL_PUMP_INTERVAL).await;
            let mut messages = Vec::new();
            let disconnected = loop {
                match receiver.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(TryRecvError::Empty) => break false,
                    Err(TryRecvError::Disconnected) => break true,
                }
            };
            if !messages.is_empty()
                && this
                    .update(cx, |store, cx| store.apply_tail(messages, cx))
                    .is_err()
            {
                break;
            }
            if disconnected {
                break;
            }
        }));
    }

    fn apply_tail(&mut self, messages: Vec<TailMessage>, cx: &mut Context<Self>) {
        let at = portalis_core::clock::timestamp();
        for message in messages {
            match message {
                TailMessage::Lines { index, lines } => {
                    let Some(source) = self.sources.get(index) else {
                        continue;
                    };
                    let label = source.label.clone();
                    self.buffer.push_backend_lines(&at, &label, lines);
                }
                TailMessage::Notice { index, notice } => {
                    let Some(source) = self.sources.get_mut(index) else {
                        continue;
                    };
                    let file = source
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let marker = match notice {
                        TailNotice::Opened => None,
                        TailNotice::Truncated => {
                            Some(format!("[{file} was truncated, reading from the start]"))
                        }
                        TailNotice::Rotated => {
                            Some(format!("[{file} was rotated, reading the new file]"))
                        }
                        TailNotice::Missing => None,
                    };
                    let had_file = source.status == TailStatus::Following;
                    source.status = if notice == TailNotice::Missing {
                        TailStatus::Missing
                    } else {
                        TailStatus::Following
                    };
                    let marker = marker.or_else(|| {
                        (notice == TailNotice::Missing && had_file)
                            .then(|| format!("[{file} was removed, waiting for it to return]"))
                    });
                    let label = source.label.clone();
                    if let Some(marker) = marker {
                        self.buffer.push_lines(
                            &at,
                            LogSource::Backend(label),
                            Some(LogLevel::Info),
                            [marker],
                        );
                    }
                }
                TailMessage::Error { index, error } => {
                    if let Some(source) = self.sources.get_mut(index) {
                        source.status = TailStatus::Error(error);
                    }
                }
            }
        }
        // Status-only changes do not bump the buffer revision but still need
        // a repaint of the footer.
        cx.notify();
    }

    /// Run a mutation and notify observers only when the buffer actually changed.
    pub(crate) fn mutate<R>(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut LogBuffer) -> R,
    ) -> R {
        let revision = self.buffer.revision;
        let result = update(&mut self.buffer);
        if revision != self.buffer.revision {
            cx.notify();
        }
        result
    }

    /// Publish the latest engine snapshot for export headers without notifying observers.
    pub(crate) fn set_snapshot(&mut self, snapshot: EngineSnapshot) {
        self.snapshot = Some(snapshot);
    }

    pub(crate) fn buffer(&self) -> &LogBuffer {
        &self.buffer
    }

    pub(crate) fn sources(&self) -> &[TailSource] {
        &self.sources
    }

    /// Connection context block for export headers.
    pub(crate) fn report_context(&self) -> Option<String> {
        self.snapshot
            .as_ref()
            .map(crate::windows::home::format_report_context)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub(crate) fn is_following(&self) -> bool {
        self.buffer.is_following()
    }

    pub(crate) fn text(&self) -> String {
        self.buffer.text()
    }
}
