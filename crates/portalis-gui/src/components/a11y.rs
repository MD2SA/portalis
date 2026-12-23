use gpui::prelude::*;
use gpui::{
    accesskit, px, BoxShadow, Div, FocusHandle, KeyDownEvent, Keystroke, Role, SharedString,
    Stateful, StyleRefinement, Toggled, Window,
};

use crate::components::focus_scroll::RevealOnFocus;
use crate::components::theme;

pub(crate) fn focus_ring_style(style: StyleRefinement) -> StyleRefinement {
    style.shadow(vec![BoxShadow::new(px(0.0), px(0.0), theme::focus_ring())
        .spread_radius(px(2.0))
        .inset()])
}

pub(crate) fn tab_direction(keystroke: &Keystroke) -> Option<bool> {
    if keystroke.key != "tab"
        || keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.platform
        || keystroke.modifiers.function
    {
        return None;
    }
    Some(keystroke.modifiers.shift)
}

pub(crate) fn arrow_direction(key: &str) -> Option<bool> {
    match key {
        "right" | "down" => Some(true),
        "left" | "up" => Some(false),
        _ => None,
    }
}

pub(crate) fn adjacent_index(len: usize, current: usize, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if forward {
        (current + 1 < len).then(|| current + 1)
    } else {
        (current > 0).then(|| current - 1)
    }
}

pub(crate) fn cycle_index(current: Option<usize>, len: usize, backwards: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (current, backwards) {
        (Some(index), false) => (index + 1) % len,
        (Some(index), true) => (index + len - 1) % len,
        (None, false) => 0,
        (None, true) => len - 1,
    })
}

pub(crate) trait A11yExt: Sized {
    fn a11y_focusable(self) -> Self;
    fn a11y_focus_ring(self) -> Self;
    fn a11y_role_label(self, role: Role, label: impl Into<SharedString>) -> Self;
    fn a11y_button(self, label: impl Into<SharedString>, enabled: bool) -> Self;
    fn a11y_link(self, label: impl Into<SharedString>) -> Self;
    fn a11y_option(
        self,
        role: Role,
        label: impl Into<SharedString>,
        selected: bool,
        enabled: bool,
    ) -> Self;
    fn a11y_list_option(self, role: Role, label: impl Into<SharedString>, selected: bool) -> Self;
    fn a11y_toggle(
        self,
        role: Role,
        label: impl Into<SharedString>,
        on: bool,
        enabled: bool,
    ) -> Self;
    fn a11y_disabled(self) -> Self;
    fn a11y_toggled_state(self, on: bool) -> Self;
    fn a11y_live(self, live: accesskit::Live) -> Self;
    fn a11y_busy(self, busy: bool) -> Self;
    fn a11y_node_state(self, disabled: bool, busy: bool, live: Option<accesskit::Live>) -> Self;
}

impl A11yExt for Stateful<Div> {
    fn a11y_focusable(self) -> Self {
        self.focusable().tab_stop(true).a11y_focus_ring()
    }

    fn a11y_focus_ring(self) -> Self {
        self.focus_visible(focus_ring_style).child(RevealOnFocus)
    }

    fn a11y_role_label(self, role: Role, label: impl Into<SharedString>) -> Self {
        self.role(role).aria_label(label)
    }

    fn a11y_button(self, label: impl Into<SharedString>, enabled: bool) -> Self {
        let this = self.role(Role::Button).aria_label(label);
        if enabled {
            this.a11y_focusable()
        } else {
            this.a11y_disabled()
        }
    }

    fn a11y_link(self, label: impl Into<SharedString>) -> Self {
        self.role(Role::Link).aria_label(label).a11y_focusable()
    }

    fn a11y_option(
        self,
        role: Role,
        label: impl Into<SharedString>,
        selected: bool,
        enabled: bool,
    ) -> Self {
        let this = self.role(role).aria_label(label).aria_selected(selected);
        if enabled {
            this.a11y_focusable()
        } else {
            this.a11y_disabled()
        }
    }

    fn a11y_list_option(self, role: Role, label: impl Into<SharedString>, selected: bool) -> Self {
        self.role(role)
            .aria_label(label)
            .aria_selected(selected)
            .aria_active_descendant()
    }

    fn a11y_toggle(
        self,
        role: Role,
        label: impl Into<SharedString>,
        on: bool,
        enabled: bool,
    ) -> Self {
        let this = self.role(role).aria_label(label).aria_toggled(if on {
            Toggled::True
        } else {
            Toggled::False
        });
        if enabled {
            this.a11y_focusable()
        } else {
            this.a11y_disabled()
        }
    }

    fn a11y_disabled(self) -> Self {
        self.a11y_node_state(true, false, None)
    }

    fn a11y_toggled_state(self, on: bool) -> Self {
        self.aria_toggled(if on { Toggled::True } else { Toggled::False })
    }

    fn a11y_live(self, live: accesskit::Live) -> Self {
        self.a11y_node_state(false, false, Some(live))
    }

    fn a11y_busy(self, busy: bool) -> Self {
        self.a11y_node_state(false, busy, None)
    }

    fn a11y_node_state(self, disabled: bool, busy: bool, live: Option<accesskit::Live>) -> Self {
        self.a11y_synthetic_children(move |builder| {
            let node = builder.parent_node();
            if disabled {
                node.set_disabled();
            }
            if busy {
                node.set_busy();
            }
            if let Some(live) = live {
                node.set_live(live);
            }
        })
    }
}

pub(crate) fn handle_tab_key(
    event: &KeyDownEvent,
    trap: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    let Some(backwards) = tab_direction(&event.keystroke) else {
        return false;
    };
    if let Some(container) = trap {
        trap_tab(container, backwards, window, cx);
    } else if backwards {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
    true
}

pub(crate) fn handle_menu_key(
    event: &KeyDownEvent,
    container: &FocusHandle,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    if event.keystroke.modifiers.control
        || event.keystroke.modifiers.alt
        || event.keystroke.modifiers.platform
        || event.keystroke.modifiers.function
    {
        return false;
    }
    let backwards = match event.keystroke.key.as_str() {
        "down" => false,
        "up" => true,
        "home" => {
            focus_first_in(container, window, cx);
            return true;
        }
        "end" => {
            focus_last_in(container, window, cx);
            return true;
        }
        _ => return false,
    };
    trap_tab(container, backwards, window, cx);
    true
}

pub(crate) fn trap_tab(
    container: &FocusHandle,
    backwards: bool,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if !container.contains_focused(window, cx) {
        focus_edge(container, backwards, window, cx);
        return;
    }
    if backwards {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
    if !container.contains_focused(window, cx) {
        focus_edge(container, backwards, window, cx);
    }
}

fn focus_edge(container: &FocusHandle, backwards: bool, window: &mut Window, cx: &mut gpui::App) {
    if backwards {
        focus_last_in(container, window, cx);
    } else {
        focus_first_in(container, window, cx);
    }
}

pub(crate) fn focus_first_in(container: &FocusHandle, window: &mut Window, cx: &mut gpui::App) {
    window.focus(container, cx);
    window.focus_next(cx);
    if !container.contains_focused(window, cx) {
        window.focus(container, cx);
    }
}

pub(crate) fn focus_last_in(container: &FocusHandle, window: &mut Window, cx: &mut gpui::App) {
    const MAX_TAB_STOPS: usize = 256;
    window.focus(container, cx);
    let mut last = container.clone();
    for _ in 0..MAX_TAB_STOPS {
        let before = window.focused(cx);
        window.focus_next(cx);
        let after = window.focused(cx);
        if after == before {
            break;
        }
        match after {
            Some(handle) if container.contains(&handle, window) => last = handle,
            _ => break,
        }
    }
    window.focus(&last, cx);
}

pub(crate) fn restore_focus(
    handle: Option<FocusHandle>,
    fallback: &FocusHandle,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let Some(handle) = handle.filter(|handle| handle.is_rendered(window)) {
        window.focus(&handle, cx);
    } else {
        window.focus(fallback, cx);
    }
}

#[cfg(test)]
mod tests;
