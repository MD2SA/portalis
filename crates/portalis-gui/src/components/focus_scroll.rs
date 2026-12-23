use gpui::prelude::*;
use gpui::{canvas, div, point, px, App, Div, FocusHandle, Pixels, ScrollHandle, Window};

const REVEAL_MARGIN: Pixels = px(12.0);

struct RevealState {
    marker: FocusHandle,
    was_focused: bool,
}

/// Child of a tab stop that asks the surrounding scroll area to show it when
/// the keyboard moves focus there.
#[derive(IntoElement)]
pub(crate) struct RevealOnFocus;

impl RenderOnce for RevealOnFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("reveal-on-focus", cx, |_, cx| RevealState {
            marker: cx.focus_handle(),
            was_focused: false,
        });
        let marker = state.read(cx).marker.clone();
        // GPUI does not tell an element that its parent has focus, so a marker inside it checks.
        // Zero width keeps the marker from taking the parent's clicks.
        div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(0.0))
            .h_full()
            .track_focus(&marker)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let focused = window.focused(cx).is_some_and(|handle| handle.tab_stop)
                            && marker.within_focused(window, cx);
                        let gained = focused && !state.read(cx).was_focused;
                        if state.read(cx).was_focused != focused {
                            state.update(cx, |state, _| state.was_focused = focused);
                        }
                        if gained && window.last_input_was_keyboard() {
                            window.request_autoscroll(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full(),
            )
    }
}

/// Scrolls `handle` when a tab stop inside `content` asks to be shown.
pub(crate) fn follow_focus(content: Div, handle: &ScrollHandle) -> Div {
    let handle = handle.clone();
    content.on_children_prepainted(move |_, window, cx| {
        let Some(target) = window.take_autoscroll() else {
            return;
        };
        let view = handle.bounds();
        let shift = reveal_shift(view.top(), view.bottom(), target.top(), target.bottom());
        if shift != px(0.0) {
            let offset = handle.offset();
            let y = (offset.y + shift).clamp(-handle.max_offset().y, px(0.0));
            handle.set_offset(point(offset.x, y));
            window.defer(cx, |window, _| window.refresh());
        }
    })
}

fn reveal_shift(
    view_top: Pixels,
    view_bottom: Pixels,
    target_top: Pixels,
    target_bottom: Pixels,
) -> Pixels {
    let top = view_top + REVEAL_MARGIN;
    let bottom = view_bottom - REVEAL_MARGIN;
    if target_top < top || target_bottom - target_top > bottom - top {
        top - target_top
    } else if target_bottom > bottom {
        bottom - target_bottom
    } else {
        px(0.0)
    }
}

#[cfg(test)]
mod tests;
