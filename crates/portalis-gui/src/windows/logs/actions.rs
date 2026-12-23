use super::*;

impl LogsView {
    pub(super) fn toggle_follow(&mut self, cx: &mut Context<Self>) {
        let following = self
            .store
            .update(cx, |store, cx| store.mutate(cx, LogBuffer::toggle_follow));
        if following {
            // Follow was just re-enabled: jump to the newest line now instead
            // of waiting for the next append.
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.mutate(cx, LogBuffer::clear);
        });
        self.selected = None;
        self.feedback = Some(Feedback::info(
            "View cleared. New lines keep arriving and log files stay on disk.",
        ));
        cx.notify();
    }

    fn export_text(&mut self, cx: &mut Context<Self>) -> (String, usize) {
        let entries = self.filtered(cx);
        let context = self.store.read(cx).report_context();
        let text = format_export(
            context.as_deref(),
            &self.filter,
            &portalis_core::clock::datetime(),
            entries.iter(),
        );
        (text, entries.len())
    }

    pub(super) fn copy_all(&mut self, cx: &mut Context<Self>) {
        let (text, count) = self.export_text(cx);
        if count == 0 {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success(format!(
            "Copied {count} line(s) with context to the clipboard (secrets redacted)"
        )));
        cx.notify();
    }

    pub(super) fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let Some(seq) = self.selected else {
            return;
        };
        let entries = self.filtered(cx);
        let Some(entry) = entries.iter().find(|entry| entry.seq == seq) else {
            return;
        };
        let text = portalis_core::redact::redact(&entry.export_line());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.feedback = Some(Feedback::success("Copied the selected line (redacted)"));
        cx.notify();
    }

    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let (text, count) = self.export_text(cx);
        let file_name = format!("portalis-logs-{}.log", portalis_core::clock::file_stamp());
        let fallback_dir = portalis_core::backend_api::download_dir();
        let start_dir = fallback_dir
            .clone()
            .filter(|dir| dir.is_dir())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        let prompt = cx.prompt_for_new_path(&start_dir, Some(&file_name));
        self.exporting = true;
        self.feedback = Some(Feedback::info("Choose where to save the log…"));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (target, via_fallback) = match prompt.await {
                Ok(Ok(Some(path))) => (Some(path), false),
                Ok(Ok(None)) => (None, false),
                Ok(Err(_)) | Err(_) => (fallback_dir.map(|dir| dir.join(&file_name)), true),
            };
            let result = match &target {
                Some(path) => {
                    let path = path.clone();
                    let text = text.clone();
                    Some(
                        cx.background_executor()
                            .spawn(async move { write_export(&path, &text) })
                            .await,
                    )
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                this.feedback = Some(match (target, result) {
                    (Some(path), Some(Ok(()))) if via_fallback => Feedback::success(format!(
                        "No save dialog available · saved {count} line(s) to {}",
                        path.display()
                    )),
                    (Some(path), Some(Ok(()))) => {
                        Feedback::success(format!("Saved {count} line(s) to {}", path.display()))
                    }
                    (Some(path), Some(Err(error))) => {
                        Feedback::warning(format!("Could not save {}: {error}", path.display()))
                    }
                    (None, _) if via_fallback => {
                        Feedback::warning("No save dialog and no download directory available")
                    }
                    _ => Feedback::info("Export cancelled"),
                });
                cx.notify();
            });
        })
        .detach();
    }
}
