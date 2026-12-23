use super::*;

pub(super) fn byte_index(text: &str, cursor: usize) -> usize {
    text.char_indices()
        .nth(cursor)
        .map_or(text.len(), |(index, _)| index)
}

pub(super) fn insert_at(text: &mut String, cursor: usize, insert: &str) -> usize {
    let cursor = cursor.min(text.chars().count());
    text.insert_str(byte_index(text, cursor), insert);
    cursor + insert.chars().count()
}

pub(super) fn backspace_at(text: &mut String, cursor: usize) -> usize {
    let cursor = cursor.min(text.chars().count());
    if cursor == 0 {
        return 0;
    }
    text.remove(byte_index(text, cursor - 1));
    cursor - 1
}

pub(super) fn delete_at(text: &mut String, cursor: usize) {
    if cursor < text.chars().count() {
        text.remove(byte_index(text, cursor));
    }
}

impl LogsView {
    fn on_search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;
        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    self.insert_query(&text);
                    cx.notify();
                }
                cx.stop_propagation();
            } else if keystroke.key == "backspace" {
                self.filter.query.clear();
                self.query_cursor = 0;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if keystroke.modifiers.alt {
            return;
        }
        match keystroke.key.as_str() {
            "escape" => {
                if self.filter.query.is_empty() {
                    window.focus(&self.root_focus, cx);
                } else {
                    self.filter.query.clear();
                    self.query_cursor = 0;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                self.query_cursor = backspace_at(&mut self.filter.query, self.query_cursor);
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                delete_at(&mut self.filter.query, self.query_cursor);
                cx.stop_propagation();
                cx.notify();
            }
            "left" => {
                let cursor = self.query_cursor.min(self.filter.query.chars().count());
                self.query_cursor = cursor.saturating_sub(1);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                let len = self.filter.query.chars().count();
                self.query_cursor = (self.query_cursor + 1).min(len);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.query_cursor = 0;
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.query_cursor = self.filter.query.chars().count();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                window.focus(&self.root_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                a11y::handle_tab_key(event, None, window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
                if text.is_empty() {
                    return;
                }
                self.insert_query(&text);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn insert_query(&mut self, text: &str) {
        self.query_cursor = insert_at(&mut self.filter.query, self.query_cursor, text);
    }

    pub(super) fn search_box(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let focused = self.search_focus.is_focused(window);
        let query = self.filter.query.clone();
        let empty = query.is_empty();
        let split = byte_index(&query, self.query_cursor);
        let (before, after) = (query[..split].to_string(), query[split..].to_string());

        div()
            .id("logs-search")
            .role(Role::SearchInput)
            .aria_label("Search logs")
            .aria_placeholder("Search logs (Ctrl+F)")
            .aria_value(query.clone())
            .a11y_focus_ring()
            .h(px(28.0))
            .flex_1()
            .min_w(px(140.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if focused {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(theme::surface())
            .cursor_text()
            .track_focus(&self.search_focus)
            .on_key_down(cx.listener(Self::on_search_key))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.search_focus, cx);
                cx.notify();
            }))
            .child(ui::icon("icons/search.svg", 12.0, theme::muted()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(10.5))
                    .text_color(if empty { theme::muted() } else { theme::text() })
                    .child(if empty && !focused {
                        "Search logs (Ctrl+F)".to_string()
                    } else {
                        before
                    })
                    .when(focused, |this| {
                        this.child(div().w(px(1.5)).h(px(13.0)).bg(theme::accent()))
                    })
                    .when(!after.is_empty(), |this| this.child(after)),
            )
            .when(!empty, |this| {
                this.child(
                    div()
                        .id("logs-search-clear")
                        .flex_none()
                        .cursor_pointer()
                        .a11y_button("Clear search", true)
                        .child(ui::icon("icons/x.svg", 11.0, theme::muted()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filter.query.clear();
                            this.query_cursor = 0;
                            window.focus(&this.search_focus, cx);
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
            })
    }
}
