use super::*;

impl SettingsView {
    pub(super) fn notice_banner(&self, notice: String) -> Div {
        div()
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::warning().alpha(0.30))
            .bg(theme::warning_soft())
            .p(px(14.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(ui::icon("icons/info.svg", 16.0, theme::warning()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child("Config loaded with a warning"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(notice),
                    ),
            )
    }

    pub(super) fn text_input(
        &self,
        field: Field,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = self.form.field(field);
        let focused = input.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let (before, after) = input.value.split_at(cursor);
        let empty = input.value.is_empty();
        let errored = self.field_error == Some(field);
        let input_handle = input.focus_handle();
        let placeholder = field.placeholder();

        // Keep the caret inside the fixed-width field: shape the value with the
        // same text style the row paints, then shift the line left by the
        // amount that keeps the caret visible. Unfocused fields show their start.
        let viewport_width = (width - FIELD_PAD_X * 2.0).max(1.0);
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
            .w(px(width))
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
                    let handle = this.form.field(field).focus_handle();
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.handle_field_key(field, event, window, cx);
            }))
            .child(content.when(empty && !focused, |this| {
                this.text_color(theme::muted()).child(placeholder)
            }))
    }

    pub(super) fn selector<T: Copy + PartialEq + 'static>(
        &self,
        id_prefix: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        apply: fn(&mut SettingsView, T),
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .children(options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                let active = value == selected;
                div()
                    .id(gpui::ElementId::named_usize(id_prefix, index))
                    .h(px(24.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .when(active, |this| {
                        this.bg(theme::accent_soft()).text_color(theme::accent())
                    })
                    .when(!active, |this| {
                        this.text_color(theme::muted()).hover(|this| {
                            this.bg(theme::surface_raised()).text_color(theme::text())
                        })
                    })
                    .child(*label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.blur(cx);
                        apply(this, value);
                        this.feedback = None;
                        cx.notify();
                    }))
                    .into_any_element()
            }))
    }

    pub(super) fn field_control(
        &self,
        field: Field,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let error = (self.field_error == Some(field))
            .then(|| {
                self.feedback
                    .as_ref()
                    .filter(|feedback| feedback.kind == FeedbackKind::Error)
                    .map(|feedback| feedback.message.clone())
            })
            .flatten();
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.0))
            .child(self.text_input(field, width, window, cx))
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .max_w(px(width))
                        .text_size(px(10.0))
                        .line_height(px(14.0))
                        .text_color(theme::error())
                        .child(error),
                )
            })
    }

    pub(super) fn toggle(
        &self,
        id_prefix: &'static str,
        value: bool,
        apply: fn(&mut SettingsView, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        self.selector(id_prefix, &[(false, "Off"), (true, "On")], value, apply, cx)
    }

    pub(super) fn note(&self, tone: Hsla, title: &'static str, body: String) -> Div {
        div()
            .rounded(px(10.0))
            .border_1()
            .border_color(tone.alpha(0.30))
            .bg(tone.alpha(0.08))
            .p(px(14.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(ui::icon("icons/info.svg", 16.0, tone))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(body),
                    ),
            )
    }

    pub(super) fn backend_scope_note(&self) -> Option<Div> {
        match self.form.backend {
            BackendPreference::Gpclient => None,
            BackendPreference::Official => Some(self.note(
                theme::error(),
                "Not supported by this backend",
                "This profile uses the official GlobalProtect CLI, which cannot apply these options. They are saved but ignored, and Home logs a warning on connect. Switch the backend to gpclient on the Connection page to use them.".to_string(),
            )),
            BackendPreference::Auto => Some(self.note(
                theme::warning(),
                "Applies to the gpclient backend only",
                "Auto prefers the official GlobalProtect CLI when it is installed. That backend does not support these options: they are ignored and Home logs a warning on connect.".to_string(),
            )),
        }
    }
}
