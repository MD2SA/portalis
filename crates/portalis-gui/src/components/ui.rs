use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, px, svg, App, BoxShadow, ClickEvent, Context, Div, ElementId, Hsla, KeyDownEvent, Role,
    SharedString, Stateful, Window,
};
use portalis_core::config::ConnectMode;

use crate::components::a11y::{self, A11yExt};
use crate::components::theme;

pub(crate) const PAGE_GAP: f32 = 22.0;

pub(crate) fn mode_label(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    }
}

pub(crate) fn mode_icon(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "icons/globe.svg",
        ConnectMode::Gateway => "icons/server.svg",
    }
}

pub(crate) fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub(crate) fn icon_button(
    id: &'static str,
    path: &'static str,
    label: &'static str,
    active: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .cursor_pointer()
        .a11y_button(label, true)
        .when(active, |this| {
            this.bg(theme::surface_raised()).a11y_toggled_state(true)
        })
        .hover(|this| this.bg(theme::surface_raised()))
        .child(icon(
            path,
            16.0,
            if active {
                theme::text()
            } else {
                theme::muted()
            },
        ))
        .on_click(listener)
}

pub(crate) fn dot(size: f32, color: Hsla) -> Div {
    div().size(px(size)).rounded_full().bg(color)
}

pub(crate) fn card(children: Vec<gpui::AnyElement>) -> Div {
    div()
        .w_full()
        .overflow_hidden()
        .rounded(px(12.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .children(children)
}

pub(crate) fn section_heading(title: &'static str, description: &'static str) -> Div {
    section_heading_with_title(
        div()
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(title),
        description,
    )
}

pub(crate) fn section_heading_with_help(
    title: &'static str,
    description: &'static str,
    help: impl IntoElement,
) -> Div {
    section_heading_with_title(
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(title),
            )
            .child(help),
        description,
    )
}

fn section_heading_with_title(title: impl IntoElement, description: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .mb(px(10.0))
        .child(title)
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(theme::muted())
                .child(description),
        )
}

pub(crate) fn section(
    title: &'static str,
    description: &'static str,
    rows: Vec<gpui::AnyElement>,
) -> Div {
    section_with_heading(section_heading(title, description), rows)
}

pub(crate) fn section_with_heading(heading: impl IntoElement, rows: Vec<gpui::AnyElement>) -> Div {
    div().flex().flex_col().child(heading).child(card(rows))
}

pub(crate) const CARD_PAD_X: f32 = 16.0;

pub(crate) fn setting_row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
    last: bool,
) -> Div {
    div()
        .w_full()
        .flex()
        // Narrow windows wrap the control under its label instead of letting
        // it overflow the card.
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(28.0))
        .gap_y(px(10.0))
        .px(px(CARD_PAD_X))
        .py(px(12.0))
        .when(!last, |this| {
            this.border_b_1().border_color(theme::divider())
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(220.0))
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(16.0))
                        .text_color(theme::muted())
                        .child(description),
                ),
        )
        // No auto margin: alone on a wrapped line, space-between keeps it at the start.
        .child(div().flex_none().max_w_full().child(control))
}

pub(crate) fn segmented<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    segmented_inner(
        id,
        options,
        selected,
        false,
        SegmentedRole::Radio,
        cx,
        apply,
    )
}

pub(crate) fn segmented_tabs_full<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    segmented_inner(id, options, selected, true, SegmentedRole::Tab, cx, apply)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmentedRole {
    Radio,
    Tab,
}

fn segmented_inner<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    fill: bool,
    role: SegmentedRole,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    let apply = Rc::new(apply);
    let option_values: Vec<(T, &'static str, bool)> = options
        .iter()
        .map(|(value, label)| (*value, *label, *value == selected))
        .collect();
    let values: Vec<(T, &'static str)> = options.to_vec();
    let mut children = Vec::with_capacity(options.len());
    for (index, (value, label, active)) in option_values.into_iter().enumerate() {
        let apply = apply.clone();
        let apply_click = apply.clone();
        let listener = cx.listener(move |view, event: &ClickEvent, window, cx| {
            if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) {
                window.blur(cx);
            }
            apply_click(view, value, cx);
            cx.notify();
        });
        let option_role = match role {
            SegmentedRole::Radio => Role::RadioButton,
            SegmentedRole::Tab => Role::Tab,
        };
        let mut option = div()
            .id(ElementId::named_usize(id, index))
            .h(px(if fill { 28.0 } else { 24.0 }))
            .px(px(if fill { 4.0 } else { 10.0 }))
            .when(fill, |this| this.flex_1().whitespace_nowrap())
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM);
        if role == SegmentedRole::Tab {
            option = option.a11y_option(option_role, label, active, true);
        } else {
            option = option.a11y_toggle(option_role, label, active, true);
        }
        let key_values = values.clone();
        let apply_key = apply.clone();
        option = option
            .when(active, |this| {
                this.bg(theme::accent_soft()).text_color(theme::accent())
            })
            .when(!active, |this| {
                this.text_color(theme::muted())
                    .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            })
            .child(label)
            .on_click(listener)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.modifiers.control
                    || keystroke.modifiers.alt
                    || keystroke.modifiers.platform
                    || keystroke.modifiers.function
                {
                    return;
                }
                let Some(forward) = a11y::arrow_direction(&keystroke.key) else {
                    return;
                };
                let Some(next) = a11y::adjacent_index(key_values.len(), index, forward) else {
                    return;
                };
                if forward {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
                let (next_value, _) = key_values[next];
                apply_key(view, next_value, cx);
                cx.stop_propagation();
                cx.notify();
            }));
        children.push(option.into_any_element());
    }

    div()
        .flex()
        .items_center()
        .when(fill, |this| this.w_full())
        .when(!fill, |this| this.flex_wrap())
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .children(children)
}

pub(crate) fn read_only_value(value: impl Into<SharedString>, max_width: f32) -> Div {
    div()
        .max_w(px(max_width))
        .flex()
        .items_center()
        .justify_end()
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .truncate()
        .child(value.into())
}

pub(crate) fn close_button<V: 'static>(
    id: &'static str,
    cx: &mut Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .a11y_button("Close", true)
        .hover(|this| this.bg(theme::surface_raised()))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
        .child(icon("icons/x.svg", 13.0, theme::muted()))
}

pub(crate) fn link_button(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .text_size(px(11.5))
        .text_color(theme::text())
        .cursor_pointer()
        .a11y_link(label)
        .hover(|this| this.bg(theme::surface_raised()))
        .on_click(listener)
        .child(icon(glyph, 12.0, theme::muted()))
        .child(label)
}

pub(crate) fn modal_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft()).blur_radius(px(36.0)),
        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
    ]
}
