use super::*;
use gpui::container_query;

use crate::components::text_field::{caret_scroll, CARET_WIDTH};

const ADDRESS_CARD_HEIGHT: f32 = 40.0;
const ADDRESS_FIELD_TEXT_SIZE: f32 = 12.0;
const ADDRESS_FIELD_PAD_X: f32 = 10.0;
const ADDRESS_FIELD_ICON_SIZE: f32 = 14.0;
const ADDRESS_FIELD_GAP: f32 = 8.0;
const ADDRESS_PLACEHOLDER: &str = "vpn.example.com";

pub(super) fn displayed_address(draft: &ConnectionDraft) -> String {
    match draft.mode {
        ConnectMode::Portal => draft.portal.clone(),
        ConnectMode::Gateway => {
            if draft.gateway.trim().is_empty() {
                draft.portal.clone()
            } else {
                draft.gateway.clone()
            }
        }
    }
}

pub(super) fn address_is_dirty(typed: &str, stored: &str) -> bool {
    normalize_server(typed) != normalize_server(stored)
}

pub(super) fn empty_address_message(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal cannot be empty. Enter a portal host.",
        ConnectMode::Gateway => "Gateway cannot be empty. Enter a gateway host.",
    }
}

pub(super) fn choose_organisation_visible(state: VpnState, has_child: bool, address: &str) -> bool {
    state == VpnState::Disconnected && !has_child && normalize_server(address).is_empty()
}

pub(super) struct AddressField {
    value: String,
    cursor: usize,
    pub(super) focus: FocusHandle,
    synced: String,
    pub(super) error: Option<String>,
}

impl AddressField {
    pub(super) fn new(value: String, focus: FocusHandle) -> Self {
        let cursor = value.len();
        Self {
            synced: value.clone(),
            value,
            cursor,
            focus,
            error: None,
        }
    }

    pub(super) fn sync(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value.clone();
        self.synced = value;
        self.error = None;
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }

    fn is_dirty(&self) -> bool {
        address_is_dirty(&self.value, &self.synced)
    }

    fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if text.is_empty() {
            return;
        }
        self.cursor = self.cursor.min(self.value.len());
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    fn backspace(&mut self) {
        self.cursor = self.cursor.min(self.value.len());
        if self.cursor == 0 {
            return;
        }
        let start = self.previous_boundary(self.cursor);
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    fn delete(&mut self) {
        self.cursor = self.cursor.min(self.value.len());
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return;
        }
        self.value.replace_range(self.cursor..end, "");
    }

    fn move_left(&mut self) {
        self.cursor = self.previous_boundary(self.cursor);
    }

    fn move_right(&mut self) {
        self.cursor = self.next_boundary(self.cursor);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[..offset]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[offset..]
            .chars()
            .next()
            .map(|ch| offset + ch.len_utf8())
            .unwrap_or(self.value.len())
    }
}

impl HomeView {
    pub(super) fn sync_address_from_store(&mut self, cx: &mut Context<Self>) {
        let address = displayed_address(&self.store.read(cx).connection());
        self.address.sync(address);
    }

    // Not while a connection operation is live.
    pub(super) fn editing_enabled(&self) -> bool {
        !self.state().is_active() && !self.snapshot.has_child
    }

    // A first-run No profile may open the pickers before a host is typed.
    pub(super) fn commit_address(&mut self, cx: &mut Context<Self>) -> bool {
        let draft = self.store.read(cx).connection();
        if self.address.value == self.address.synced {
            self.address.error = None;
            cx.notify();
            return true;
        }

        let normalized = normalize_server(&self.address.value);
        if normalized.is_empty() {
            self.address.error = Some(empty_address_message(draft.mode).to_string());
            cx.notify();
            return false;
        }

        // Only cosmetic differences (scheme, spaces, trailing slash): snap the
        // field back to the canonical store value without writing or detaching.
        if !self.address.is_dirty() {
            let synced = self.address.synced.clone();
            self.address.value = synced;
            self.address.cursor = self.address.value.len();
            self.address.error = None;
            cx.notify();
            return true;
        }

        let mut next = draft;
        match next.mode {
            ConnectMode::Portal => next.portal = normalized,
            ConnectMode::Gateway => next.gateway = normalized,
        }
        let result = self.store.update(cx, |store, cx| {
            let result = store.save_home_connection(&next);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.sync_address_from_store(cx);
                self.address.error = None;
                cx.notify();
                true
            }
            Err(error) => {
                self.address.error = Some(error);
                cx.notify();
                false
            }
        }
    }

    pub(super) fn validate_connect_address(&mut self, cx: &mut Context<Self>) -> bool {
        let draft = self.store.read(cx).connection();
        let portal = normalize_server(&draft.portal);
        let gateway = normalize_server(&draft.gateway);
        let missing = match draft.mode {
            ConnectMode::Portal => portal.is_empty(),
            ConnectMode::Gateway => portal.is_empty() && gateway.is_empty(),
        };
        if missing {
            self.address.error = Some(empty_address_message(draft.mode).to_string());
            cx.notify();
            false
        } else {
            true
        }
    }

    fn on_address_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() {
            return;
        }
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.address.insert(&text);
                    self.address.error = None;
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
                if self.quit_prompt
                    || self.mode_modal_open
                    || self.profile_popover_open
                    || self.details_open
                {
                    // Let the root Escape handler close the active overlay.
                    return;
                }
                self.sync_address_from_store(cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.commit_address(cx);
                cx.stop_propagation();
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                let input = &mut self.address;
                match keystroke.key.as_str() {
                    "backspace" => input.backspace(),
                    "delete" => input.delete(),
                    "left" => input.move_left(),
                    "right" => input.move_right(),
                    "home" => input.cursor = 0,
                    "end" => input.cursor = input.value.len(),
                    _ => {}
                }
                input.error = None;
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
                self.address.insert(text);
                self.address.error = None;
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    pub(super) fn commit_dirty_non_empty_address(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.address.is_dirty()
            && !normalize_server(&self.address.value).is_empty()
            && !self.commit_address(cx)
        {
            window.focus(&self.address.focus, cx);
            return false;
        }
        true
    }

    pub(super) fn address_card(
        &self,
        mode: ConnectMode,
        editing: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = &self.address;
        let focused = editing && input.focus.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let value = input.value.as_str();
        let (before, after) = value.split_at(cursor);
        let before = before.to_string();
        let after = after.to_string();
        let empty = value.is_empty();
        let errored = editing && input.error.is_some();
        let input_handle = input.focus.clone();
        let value_color = if editing {
            theme::text()
        } else {
            theme::muted()
        };
        let placeholder_color = theme::muted().alpha(if editing { 1.0 } else { 0.75 });
        let scroll_value = input.value.clone();

        let caret = || {
            div()
                .w(px(CARET_WIDTH))
                .h(px(14.0))
                .flex_none()
                .bg(theme::accent())
        };
        let text_area = container_query(move |size, window, _| {
            let viewport_width: f32 = size.width.into();
            let scroll = if focused {
                caret_scroll(
                    window,
                    &scroll_value,
                    cursor,
                    ADDRESS_FIELD_TEXT_SIZE,
                    viewport_width.max(1.0),
                )
            } else {
                0.0
            };
            let mut line = div()
                .flex()
                .flex_none()
                .items_center()
                .whitespace_nowrap()
                .ml(px(-scroll))
                .text_size(px(ADDRESS_FIELD_TEXT_SIZE))
                .text_color(value_color);
            if empty {
                if focused {
                    line = line.child(caret());
                }
                line = line.child(
                    div()
                        .flex_none()
                        .text_color(placeholder_color)
                        .child(ADDRESS_PLACEHOLDER),
                );
            } else {
                line = line.child(div().flex_none().child(before));
                if focused {
                    line = line.child(caret());
                }
                line = line.child(div().flex_none().child(after));
            }
            div()
                .size_full()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(line)
        });

        let leading_icon = if editing {
            ui::mode_icon(mode)
        } else {
            "icons/lock-keyhole.svg"
        };
        let leading_color = if editing {
            theme::muted()
        } else {
            theme::muted().alpha(0.7)
        };

        let accessible_value = input.value.clone();
        let readable_address = display_or(input.value(), "not configured");
        div()
            .id("home-address-field")
            .when(editing, |this| {
                this.role(Role::TextInput)
                    .aria_label("Server address")
                    .aria_value(accessible_value)
                    .aria_placeholder(ADDRESS_PLACEHOLDER)
                    .aria_description("Type an address and press Enter to save it")
                    .a11y_focus_ring()
            })
            .when(!editing, |this| {
                this.role(Role::Label)
                    .aria_label(format!("Server address: {readable_address}"))
            })
            .w_full()
            .h(px(ADDRESS_CARD_HEIGHT))
            .px(px(ADDRESS_FIELD_PAD_X))
            .flex()
            .items_center()
            .gap(px(ADDRESS_FIELD_GAP))
            .overflow_hidden()
            .rounded(px(8.0))
            .border_1()
            .border_color(if errored {
                theme::error()
            } else if focused {
                theme::accent()
            } else if editing {
                theme::border()
            } else {
                theme::border().alpha(0.6)
            })
            .bg(theme::surface())
            .when(editing, |this| {
                this.cursor(CursorStyle::IBeam)
                    .track_focus(&input_handle)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.address.focus, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(Self::on_address_key))
            })
            .child(ui::icon(
                leading_icon,
                ADDRESS_FIELD_ICON_SIZE,
                leading_color,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    .child(text_area),
            )
    }
}
