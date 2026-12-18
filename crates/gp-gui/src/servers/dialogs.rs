use super::*;

impl ServersView {
    pub(super) fn dialog_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        match self.dialog.as_ref()? {
            Dialog::Editor(form) => Some(self.editor_overlay(form, window, cx)),
            Dialog::Delete(dialog) => Some(self.delete_overlay(dialog, cx)),
        }
    }

    fn modal_shell(content: Div) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.78))
            .child(content)
    }

    fn dialog_card() -> Div {
        div()
            .w(px(EDITOR_WIDTH))
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft()).blur_radius(px(36.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
    }

    fn dialog_heading(mode: FormMode, title: String, subtitle: &str) -> Div {
        let glyph = match mode {
            FormMode::Add => "icons/server.svg",
            FormMode::Rename => "icons/file-text.svg",
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .size(px(34.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .child(ui::icon(glyph, 17.0, theme::accent())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(15.0))
                            .text_color(theme::muted())
                            .child(subtitle.to_string()),
                    ),
            )
    }

    fn editor_overlay(&self, form: &ProfileForm, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut card = Self::dialog_card().child(Self::dialog_heading(
            form.mode,
            form.mode.title().to_string(),
            form.mode.subtitle(),
        ));

        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(field_label("Server name"))
                .child(self.editor_input(
                    EditorField::Name,
                    form.field(EditorField::Name),
                    form.error.as_deref().is_some_and(name_error),
                    window,
                    cx,
                )),
        );

        if form.mode == FormMode::Add {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(field_label("Portal (optional)"))
                    .child(self.editor_input(
                        EditorField::Portal,
                        form.field(EditorField::Portal),
                        false,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .line_height(px(14.0))
                            .text_color(theme::muted())
                            .child(
                                "Leave empty to configure the portal in Settings. \
                                 https:// is removed when the profile is saved.",
                            ),
                    ),
            );
        }

        if let Some(error) = form.error.clone() {
            card = card.child(error_banner(&error));
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("server-editor-cancel")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::bg())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_dialog(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("server-editor-submit")
                        .h(px(30.0))
                        .px(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .bg(theme::accent())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::accent_hover()))
                        .child(form.mode.submit_label())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_editor(window, cx);
                        })),
                ),
        );

        Self::modal_shell(card)
    }

    fn delete_overlay(&self, dialog: &DeleteDialog, cx: &mut Context<Self>) -> Div {
        let mut card = Self::dialog_card().child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .size(px(34.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(9.0))
                        .border_1()
                        .border_color(theme::error().alpha(0.40))
                        .bg(theme::error_soft())
                        .child(ui::icon("icons/x.svg", 17.0, theme::error())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(format!("Delete server '{}'?", dialog.name)),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(15.0))
                                .text_color(theme::muted())
                                .child("The profile is removed from the Portalis config."),
                        ),
                ),
        );

        card = card.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(theme::muted())
                .child(
                    "This cannot be undone unless you add the server again. A live tunnel is \
                     not affected, and at least one server must remain.",
                ),
        );

        if let Some(error) = dialog.error.clone() {
            card = card.child(error_banner(&error));
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("server-delete-cancel")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::bg())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_dialog(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("server-delete-confirm")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::error().alpha(0.55))
                        .bg(theme::error_soft())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::error())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::error().alpha(0.16)))
                        .child("Delete server")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_delete(window, cx);
                        })),
                ),
        );

        Self::modal_shell(card)
            .track_focus(&self.dialog_focus)
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.handle_delete_key(event, window, cx);
            }))
    }

    fn editor_input(
        &self,
        field: EditorField,
        input: &TextField,
        errored: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = input.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let (before, after) = input.value.split_at(cursor);
        let empty = input.value.is_empty();
        let input_handle = input.focus_handle();
        let placeholder = field.placeholder();

        // Keep the caret inside the fixed-width field: shape the value with the
        // same text style the field paints, then shift the line left by the
        // amount that keeps the caret visible. Unfocused fields show their start.
        let viewport_width = (EDITOR_FIELD_WIDTH - FIELD_PAD_X * 2.0).max(1.0);
        let scroll = if focused && !empty {
            let run = TextRun {
                len: input.value.len(),
                font: gpui::font(theme::FONT_UI),
                color: theme::text(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                input.value.clone().into(),
                px(FIELD_TEXT_SIZE),
                &[run],
                None,
            );
            let caret_x: f32 = line.x_for_index(cursor).into();
            scroll_offset_for_caret(caret_x, line.width().into(), viewport_width)
        } else {
            0.0
        };

        let mut content = div()
            .flex()
            .flex_none()
            .items_center()
            .whitespace_nowrap()
            .ml(px(-scroll))
            .text_size(px(FIELD_TEXT_SIZE))
            .text_color(theme::text())
            .child(div().flex_none().child(before.to_string()));

        if focused {
            content = content.child(
                div()
                    .w(px(CARET_WIDTH))
                    .h(px(14.0))
                    .flex_none()
                    .bg(theme::accent()),
            );
        }

        content = content.child(div().flex_none().child(after.to_string()));

        div()
            .id(field.id())
            .w(px(EDITOR_FIELD_WIDTH))
            .h(px(32.0))
            .px(px(FIELD_PAD_X))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(7.0))
            .border_1()
            .border_color(if errored {
                theme::error()
            } else if focused {
                theme::accent()
            } else {
                theme::border()
            })
            .bg(theme::bg())
            .cursor(CursorStyle::IBeam)
            .track_focus(&input_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    let Some(form) = this.editor() else {
                        return;
                    };
                    let handle = form.field(field).focus_handle();
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.handle_editor_key(field, event, window, cx);
            }))
            .child(content.when(empty && !focused, |this| {
                this.text_color(theme::muted()).child(placeholder)
            }))
    }
}

fn field_label(label: &'static str) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::muted())
        .child(label)
}

fn error_banner(message: &str) -> Div {
    div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::error().alpha(0.35))
        .bg(theme::error_soft())
        .text_size(px(10.5))
        .line_height(px(15.0))
        .text_color(theme::error())
        .child(ui::icon("icons/info.svg", 11.0, theme::error()))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .line_clamp(3)
                .child(message.to_string()),
        )
}
