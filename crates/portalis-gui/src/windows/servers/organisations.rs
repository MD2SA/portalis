use super::*;
use crate::components::text_field::{caret_scroll, CARET_WIDTH, FIELD_TEXT_SIZE};
use portalis_core::organisations::{self, Organisation};

const SEARCH_HEIGHT: f32 = 30.0;
const TOGGLE_SIZE: f32 = 22.0;
const LIST_MAX_HEIGHT: f32 = 168.0;

impl ServersView {
    pub(super) fn organisation_picker(
        &self,
        form: &ServerForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let results = organisations::search(&form.organisation_search.value);
        let no_matches = results.is_empty();
        let selected = form
            .organisation_selected
            .min(results.len().saturating_sub(1));

        let list_content: Vec<AnyElement> = if no_matches {
            vec![div()
                .px(px(6.0))
                .py(px(8.0))
                .text_size(px(10.0))
                .text_color(theme::muted())
                .child("No matching organisation.")
                .into_any_element()]
        } else {
            results
                .into_iter()
                .enumerate()
                .map(|(index, organisation)| {
                    let picked = form
                        .organisation
                        .as_ref()
                        .is_some_and(|picked| picked.address == organisation.address);
                    self.organisation_option(organisation, index, index == selected, picked, cx)
                        .into_any_element()
                })
                .collect()
        };

        let list = div()
            .id("organisation-results")
            .role(Role::ListBox)
            .aria_label("Organisations")
            .w(px(EDITOR_FIELD_WIDTH))
            .max_h(px(LIST_MAX_HEIGHT))
            .overflow_y_scroll()
            .scrollbar_width(px(5.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .p(px(4.0))
            .track_scroll(&form.organisation_scroll)
            .children(list_content);

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .child("Choose your organisation (optional)"),
            )
            .child(self.organisation_search_box(form, window, cx))
            .when(form.organisations_open, |this| this.child(list))
            .when(form.organisations_open && no_matches, |this| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(14.0))
                        .text_color(theme::text())
                        .child("Not listed? Enter the server address below."),
                )
            })
            .when(form.organisations_open, |this| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(14.0))
                        .text_color(theme::muted())
                        .child("Portalis is not affiliated with these organisations."),
                )
            })
    }

    fn organisation_option(
        &self,
        organisation: &Organisation,
        index: usize,
        selected: bool,
        picked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let picked_organisation = organisation.clone();
        let label = format!(
            "{}. {} · {}",
            organisation.name, organisation.country, organisation.address
        );
        div()
            .id(("organisation-option", index))
            .a11y_list_option(Role::ListBoxOption, label, selected)
            .w_full()
            .h(px(32.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if selected {
                theme::accent_line()
            } else {
                theme::transparent()
            })
            .bg(if selected {
                theme::accent_soft()
            } else if picked {
                theme::surface_raised()
            } else {
                theme::transparent()
            })
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_organisation(&picked_organisation, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(organisation.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child(format!(
                                "{} · {}",
                                organisation.country, organisation.address
                            )),
                    ),
            )
            .when(picked, |this| {
                this.child(ui::icon("icons/check.svg", 11.0, theme::accent()))
            })
    }

    fn organisation_search_box(
        &self,
        form: &ServerForm,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = &form.organisation_search;
        let focused = input.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let (before, after) = input.value.split_at(cursor);
        let empty = input.value.is_empty();
        let input_handle = input.focus_handle();
        let viewport_width = EDITOR_FIELD_WIDTH - FIELD_PAD_X * 2.0 - TOGGLE_SIZE;
        let scroll = if focused {
            caret_scroll(
                window,
                &input.value,
                cursor,
                FIELD_TEXT_SIZE,
                viewport_width,
            )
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
        content = content.when(empty && !focused, |this| {
            this.text_color(theme::muted())
                .child("Search name, country or server")
        });

        div()
            .id("server-editor-organisation-search")
            .role(Role::ComboBox)
            .aria_label("Search organisations")
            .aria_value(input.value.clone())
            .aria_expanded(form.organisations_open)
            .aria_placeholder("Search name, country or server")
            .a11y_focus_ring()
            .w(px(EDITOR_FIELD_WIDTH))
            .h(px(SEARCH_HEIGHT))
            .px(px(FIELD_PAD_X))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(7.0))
            .border_1()
            .border_color(if focused {
                theme::accent()
            } else {
                theme::border()
            })
            .bg(theme::bg())
            .cursor(CursorStyle::IBeam)
            .track_focus(&input_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let Some(form) = this.editor() else {
                        return;
                    };
                    let handle = form.organisation_search.focus_handle();
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.handle_organisation_search_key(event, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(content),
            )
            .child(
                div()
                    .id("organisation-toggle")
                    .size(px(TOGGLE_SIZE))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
                    .child(ui::icon("icons/chevron-down.svg", 12.0, theme::muted()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(form) = this.editor_mut() {
                            form.organisations_open = !form.organisations_open;
                        }
                        cx.notify();
                    })),
            )
    }

    pub(super) fn pick_organisation(
        &mut self,
        organisation: &Organisation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = self.store.read(cx).config().clone();
        let focus = if let Some(form) = self.editor_mut() {
            form.pick_organisation(organisation, &config);
            Some(form.name.focus_handle())
        } else {
            None
        };
        if let Some(handle) = focus {
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    pub(super) fn handle_organisation_search_key(
        &mut self,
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
                        form.edit_search_text(|input| input.insert(&text));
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

        let open = self.editor().is_some_and(|form| form.organisations_open);
        let results_len = self
            .editor()
            .map(|form| organisations::search(&form.organisation_search.value).len())
            .unwrap_or(0);

        match keystroke.key.as_str() {
            "escape" if open => {
                if let Some(form) = self.editor_mut() {
                    form.organisations_open = false;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "escape" => {
                self.cancel_dialog(window, cx);
                cx.stop_propagation();
            }
            "down" if !open => {
                if let Some(form) = self.editor_mut() {
                    form.organisations_open = true;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "down" => {
                let delta = if keystroke.key == "up" { -1 } else { 1 };
                if let Some(form) = self.editor_mut() {
                    form.move_selection(delta, results_len);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "enter" if !open => {
                self.submit_editor(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                let selected = self
                    .editor()
                    .map(|form| {
                        form.organisation_selected
                            .min(results_len.saturating_sub(1))
                    })
                    .unwrap_or(0);
                let picked = if results_len == 0 {
                    None
                } else {
                    self.editor().and_then(|form| {
                        organisations::search(&form.organisation_search.value)
                            .get(selected)
                            .map(|organisation| (*organisation).clone())
                    })
                };
                if let Some(organisation) = picked {
                    self.pick_organisation(&organisation, window, cx);
                }
                cx.stop_propagation();
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                let key = keystroke.key.as_str();
                if let Some(form) = self.editor_mut() {
                    if matches!(key, "backspace" | "delete") {
                        form.edit_search_text(|input| match key {
                            "backspace" => input.backspace(),
                            "delete" => input.delete(),
                            _ => {}
                        });
                    } else {
                        form.move_search_cursor(|input| match key {
                            "left" => input.move_left(),
                            "right" => input.move_right(),
                            "home" => input.cursor = 0,
                            "end" => input.cursor = input.value.len(),
                            _ => {}
                        });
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
                    form.edit_search_text(|input| input.insert(text));
                }
                cx.stop_propagation();
                cx.notify();
            }
        }
    }
}
