use super::*;

impl ServersView {
    pub(crate) fn activate(&mut self, name: &str, cx: &mut Context<Self>) {
        let current = {
            let store = self.store.read(cx);
            (!store.is_no_profile()).then(|| store.config().active.clone())
        };
        if current.as_deref() == Some(name) {
            self.notice = Some(Notice::info(format!(
                "'{name}' is already the active server."
            )));
            cx.notify();
            return;
        }

        let connected = self.connected(cx);
        let result = self.store.update(cx, |store, cx| {
            let result = store.select_profile(name);
            if result.is_ok() {
                cx.notify();
            }
            result
        });

        self.notice = Some(match result {
            Ok(()) if connected => Notice::success(format!(
                "'{name}' will be used on the next connection. The current tunnel stays up."
            )),
            Ok(()) => Notice::success(format!("'{name}' is now active.")),
            Err(error) => Notice::error(error),
        });
        cx.notify();
    }

    pub(super) fn editor(&self) -> Option<&ServerForm> {
        match self.dialog.as_ref()? {
            Dialog::Editor(form) => Some(form),
            Dialog::Delete(_) => None,
        }
    }

    pub(super) fn editor_mut(&mut self) -> Option<&mut ServerForm> {
        match self.dialog.as_mut()? {
            Dialog::Editor(form) => Some(form),
            Dialog::Delete(_) => None,
        }
    }

    fn refuse_edit(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.notice = Some(Notice::error(message));
        cx.notify();
    }

    pub(crate) fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(message) = edit_block_message(self.connected(cx)) {
            self.refuse_edit(message, cx);
            return;
        }

        let mut form = ServerForm::add();
        form.ensure_focus(cx);
        window.focus(&form.organisation_search.focus_handle(), cx);
        self.dialog = Some(Dialog::Editor(Box::new(form)));
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn open_rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(message) = edit_block_message(self.connected(cx)) {
            self.refuse_edit(message, cx);
            return;
        }

        let mut form = ServerForm::rename(name);
        form.ensure_focus(cx);
        window.focus(&form.name.focus_handle(), cx);
        self.dialog = Some(Dialog::Editor(Box::new(form)));
        self.notice = None;
        cx.notify();
    }

    pub(crate) fn open_delete(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let server_count = self.store.read(cx).config().profiles.len();
        if let Some(message) = delete_block_message(self.connected(cx), server_count) {
            self.refuse_edit(message, cx);
            return;
        }

        self.dialog = Some(Dialog::Delete(DeleteDialog {
            name: name.to_string(),
            error: None,
        }));
        self.notice = None;
        window.focus(&self.dialog_focus, cx);
        cx.notify();
    }

    pub(super) fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            window.blur(cx);
            cx.notify();
        }
    }

    pub(super) fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.editor() else {
            return;
        };
        let draft = form.draft();

        if let Some(message) = edit_block_message(self.connected(cx)) {
            if let Some(form) = self.editor_mut() {
                form.error = Some(message.to_string());
            }
            cx.notify();
            return;
        }

        let result = match draft.mode {
            FormMode::Add => self.store.update(cx, |store, cx| {
                let result = match draft.organisation.as_ref() {
                    Some(organisation) => store.add_organisation_profile(&draft.name, organisation),
                    None => store.add_profile(&draft.name, &draft.portal),
                };
                if result.is_ok() {
                    cx.notify();
                }
                result
            }),
            FormMode::Rename => self.store.update(cx, |store, cx| {
                let result = store.rename_profile(&draft.target, &draft.name);
                if result.is_ok() {
                    cx.notify();
                }
                result
            }),
        };

        match result {
            Ok(()) => {
                let message = match draft.mode {
                    FormMode::Add => format!(
                        "Added '{}'. It is now the active server.",
                        draft.name.trim()
                    ),
                    FormMode::Rename => {
                        format!("Renamed '{}' to '{}'.", draft.target, draft.name.trim())
                    }
                };
                self.dialog = None;
                self.notice = Some(Notice::success(message));
                window.blur(cx);
                let settings = self.settings.clone();
                match draft.mode {
                    FormMode::Add => {
                        let name = draft.name.trim().to_string();
                        let _ = settings.update(cx, |settings, cx| {
                            settings.open_server_detail(name, cx);
                        });
                    }
                    FormMode::Rename => {
                        let old = draft.target.clone();
                        let new = draft.name.trim().to_string();
                        let _ = settings.update(cx, |settings, cx| {
                            settings.server_renamed(&old, &new, cx);
                        });
                    }
                }
            }
            Err(error) => {
                // Keep the typed values and the dialog open so the user can fix
                // the name or retry after a transient write failure.
                if let Some(form) = self.editor_mut() {
                    form.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Delete(dialog)) = self.dialog.as_ref() else {
            return;
        };
        let name = dialog.name.clone();

        if let Some(message) = edit_block_message(self.connected(cx)) {
            if let Some(Dialog::Delete(dialog)) = self.dialog.as_mut() {
                dialog.error = Some(message.to_string());
            }
            cx.notify();
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.delete_profile(&name);
            if result.is_ok() {
                cx.notify();
            }
            result
        });

        match result {
            Ok(()) => {
                let message = {
                    let store = self.store.read(cx);
                    delete_notice(&name, &store.config().active, store.is_no_profile())
                };
                self.dialog = None;
                self.notice = Some(Notice::success(message));
                window.blur(cx);
                let settings = self.settings.clone();
                let _ = settings.update(cx, |settings, cx| {
                    settings.server_deleted(&name, cx);
                });
            }
            Err(error) => {
                if let Some(Dialog::Delete(dialog)) = self.dialog.as_mut() {
                    dialog.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn save_manual_as_server(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).is_no_profile() {
            return;
        }
        let result = self.store.update(cx, |store, cx| {
            let name = store.config().suggested_profile_name();
            let result = store.save_manual_as_profile(&name).map(|()| name);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(name) => {
                self.notice = Some(Notice::success(format!(
                    "Saved the connection as server '{name}'."
                )));
                let settings = self.settings.clone();
                let _ = settings.update(cx, |settings, cx| {
                    settings.open_server_detail(name, cx);
                });
            }
            Err(error) => self.notice = Some(Notice::error(error)),
        }
        cx.notify();
    }

    fn focus_editor_field(
        &mut self,
        field: EditorField,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.editor() else {
            return;
        };
        if form.mode == FormMode::Add
            && matches!(
                (field, backwards),
                (EditorField::Name, true) | (EditorField::Portal, false)
            )
        {
            let handle = form.organisation_search.focus_handle();
            window.focus(&handle, cx);
            return;
        }
        let next = match (form.mode, field, backwards) {
            (FormMode::Rename, _, _) => EditorField::Name,
            (FormMode::Add, EditorField::Name, true) => EditorField::Name,
            (FormMode::Add, EditorField::Portal, true) => EditorField::Name,
            (FormMode::Add, EditorField::Name, false) => EditorField::Portal,
            (FormMode::Add, EditorField::Portal, false) => EditorField::Name,
        };
        let handle = form.field(next).focus_handle();
        window.focus(&handle, cx);
    }

    pub(super) fn handle_editor_key(
        &mut self,
        field: EditorField,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    if let Some(form) = self.editor_mut() {
                        if field == EditorField::Portal {
                            form.edit_address(|input| input.insert(&text));
                        } else {
                            form.field_mut(field).insert(&text);
                            form.error = None;
                        }
                    }
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }

        if keystroke.modifiers.alt {
            return;
        }

        match keystroke.key.as_str() {
            "escape" => {
                self.cancel_dialog(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.submit_editor(window, cx);
                cx.stop_propagation();
            }
            "tab" => {
                self.focus_editor_field(field, keystroke.modifiers.shift, window, cx);
                cx.stop_propagation();
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                if let Some(form) = self.editor_mut() {
                    let key = keystroke.key.as_str();
                    let edits_text = matches!(key, "backspace" | "delete");
                    if field == EditorField::Portal && edits_text {
                        form.edit_address(|input| match key {
                            "backspace" => input.backspace(),
                            "delete" => input.delete(),
                            _ => {}
                        });
                    } else {
                        let input = form.field_mut(field);
                        match key {
                            "backspace" => input.backspace(),
                            "delete" => input.delete(),
                            "left" => input.move_left(),
                            "right" => input.move_right(),
                            "home" => input.cursor = 0,
                            "end" => input.cursor = input.value.len(),
                            _ => {}
                        }
                        form.error = None;
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                if let Some(form) = self.editor_mut() {
                    if field == EditorField::Portal {
                        form.edit_address(|input| input.insert(text));
                    } else {
                        form.field_mut(field).insert(text);
                        form.error = None;
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    pub(super) fn handle_delete_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_dialog(window, cx),
            "enter" => self.confirm_delete(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}
