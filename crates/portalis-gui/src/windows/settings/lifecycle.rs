use super::*;

impl SettingsView {
    fn is_stale(&self, cx: &App) -> bool {
        let Some(name) = self.detail.as_deref() else {
            return false;
        };
        let store = self.store.read(cx);
        if store.revision() == self.form_revision {
            return false;
        }
        store
            .connection_for(name)
            .is_none_or(|current| current != self.baseline)
    }

    pub(super) fn form_dirty(&self) -> bool {
        draft_is_dirty(&self.form, &self.baseline)
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.detail.is_some() && self.form_dirty()
    }

    pub(crate) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_dirty() {
            self.pending = Some(PendingAction::Close);
            self.feedback = None;
            cx.notify();
            false
        } else {
            true
        }
    }

    pub(super) fn request_reload(&mut self, cx: &mut Context<Self>) {
        if self.is_dirty() {
            self.pending = Some(PendingAction::Reload);
            self.feedback = None;
            cx.notify();
        } else {
            self.reload(cx);
        }
    }

    pub(super) fn resolve_confirmation(
        &mut self,
        choice: ConfirmChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.pending.take();
        let mut moved_focus = false;
        match choice {
            ConfirmChoice::Stay => {
                self.focus_after_navigation(window, cx);
                moved_focus = true;
            }
            ConfirmChoice::Discard => match pending {
                Some(PendingAction::Close) => {
                    // Drop the draft before closing so a second close request
                    // (for example from the platform) sees a clean form.
                    self.form.apply_draft(self.baseline.clone());
                    window.remove_window();
                }
                Some(PendingAction::Reload) => {
                    self.reload(cx);
                    self.focus_after_navigation(window, cx);
                    moved_focus = true;
                }
                Some(PendingAction::Navigate(target)) => {
                    self.feedback = None;
                    self.apply_navigation(target, cx);
                    self.focus_after_navigation(window, cx);
                    moved_focus = true;
                }
                None => {}
            },
            ConfirmChoice::Save => {
                if self.save(window, cx) {
                    match pending {
                        Some(PendingAction::Close) => window.remove_window(),
                        Some(PendingAction::Reload) => {
                            self.reload(cx);
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                        Some(PendingAction::Navigate(target)) => {
                            self.apply_navigation(target, cx);
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                        None => {
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                    }
                }
            }
        }
        if !moved_focus {
            cx.notify();
        }
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(name) = self.detail.clone() else {
            return false;
        };
        if self.is_stale(cx) {
            self.pending = None;
            self.field_error = None;
            self.feedback = Some(Feedback::error(
                "Config changed in another window. Reload before saving.",
            ));
            cx.notify();
            return false;
        }

        let draft = self.form.draft();
        if let Err(error) = draft.validate_with_files() {
            let field = Field::from_connection_field(error.field);
            // Show the tab that holds the field so the highlight is visible.
            self.tab = field.tab();
            self.open_help = None;
            // Keep the typed values, highlight the field and put the caret in it
            // so the blocked save is actionable rather than only a footer line.
            self.field_error = Some(field);
            self.feedback = Some(Feedback::error(error.message));
            self.pending = None;
            let handle = self.form.field(field).focus_handle();
            window.focus(&handle, cx);
            window.play_system_bell();
            cx.notify();
            return false;
        }

        self.syncing_store = true;
        let result = self.store.update(cx, |store, cx| {
            let result = store.save_connection_for(&name, &draft);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        self.syncing_store = false;
        match result {
            Ok(()) => {
                self.load_detail_form(&name, cx);
                let (no_profile, active) = {
                    let store = self.store.read(cx);
                    (store.is_no_profile(), store.config().active.clone())
                };
                self.field_error = None;
                self.pending = None;
                let message = if no_profile {
                    format!("Saved '{name}'. Home still uses No profile.")
                } else if active == name {
                    format!("Saved '{name}'. Home is using it.")
                } else {
                    format!("Saved '{name}'. Home still uses '{active}'.")
                };
                self.servers
                    .update(cx, |servers, cx| servers.clear_notice(cx));
                self.feedback = Some(Feedback::success(message));
                cx.notify();
                true
            }
            Err(message) => {
                // Keep the window and the typed values so the user can fix the
                // field or retry after a transient write failure.
                self.field_error = None;
                self.pending = None;
                self.feedback = Some(Feedback::error(message));
                cx.notify();
                false
            }
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.syncing_store = true;
        self.store.update(cx, |store, cx| {
            store.reload();
            cx.notify();
        });
        self.syncing_store = false;
        if let Some(name) = self.detail.clone() {
            self.load_detail_form(&name, cx);
        }
        self.pending = None;
        self.field_error = None;
        self.feedback = Some(Feedback::info("Reloaded the config from disk."));
        cx.notify();
    }

    pub(super) fn handle_field_key(
        &mut self,
        field: Field,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.form.field_mut(field).insert(&text);
                    self.feedback = None;
                    self.field_error = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }

        if keystroke.modifiers.alt {
            return;
        }

        let handled = match keystroke.key.as_str() {
            "backspace" => {
                self.form.field_mut(field).backspace();
                true
            }
            "delete" => {
                self.form.field_mut(field).delete();
                true
            }
            "left" => {
                self.form.field_mut(field).move_left();
                true
            }
            "right" => {
                self.form.field_mut(field).move_right();
                true
            }
            "home" => {
                self.form.field_mut(field).cursor = 0;
                true
            }
            "end" => {
                let end = self.form.field_mut(field).value.len();
                self.form.field_mut(field).cursor = end;
                true
            }
            "enter" => {
                self.save(window, cx);
                true
            }
            _ => match keystroke.key_char.as_deref() {
                Some(text) if !text.is_empty() => {
                    self.form.field_mut(field).insert(text);
                    true
                }
                _ => false,
            },
        };

        if handled {
            if keystroke.key != "enter" {
                self.feedback = None;
                self.field_error = None;
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(crate) fn root_focus(&self) -> FocusHandle {
        self.root_focus.clone()
    }

    pub(in crate::windows) fn focus_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    pub(in crate::windows) fn close_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_help.take().is_some() {
            let return_focus = self.help_return_focus.take();
            a11y::restore_focus(return_focus, &self.root_focus, window, cx);
            cx.notify();
        }
    }

    pub(super) fn on_settings_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.servers.read(cx).has_dialog() {
            // Closing a dialog can focus this view, which GPUI forbids during its own update.
            let servers = self.servers.clone();
            let event = event.clone();
            window.defer(cx, move |window, cx| {
                servers.update(cx, |servers, cx| {
                    servers.handle_dialog_key(&event, window, cx);
                });
            });
            return;
        }
        let trap = self.open_help.map(|_| &self.help_focus);
        if a11y::handle_tab_key(event, trap, window, cx) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        if self.open_help.is_some() {
            self.close_help(window, cx);
            cx.stop_propagation();
        } else if self.pending.is_some() {
            self.resolve_confirmation(ConfirmChoice::Stay, window, cx);
            cx.stop_propagation();
        }
    }
}
