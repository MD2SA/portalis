//! Small shared visual primitives.
//!

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, px, svg, App, ClickEvent, Context, Div, ElementId, Hsla, SharedString, Stateful, Window,
};

use crate::theme;

pub fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

pub fn icon_button(
    id: &'static str,
    path: &'static str,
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
        .when(active, |this| this.bg(theme::surface_raised()))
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

pub fn dot(size: f32, color: Hsla) -> Div {
    div().size(px(size)).rounded_full().bg(color)
}

pub fn card(children: Vec<gpui::AnyElement>) -> Div {
    div()
        .w_full()
        .overflow_hidden()
        .rounded(px(12.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .children(children)
}

pub fn section_heading(title: &'static str, description: &'static str) -> Div {
    section_heading_with_title(
        div()
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(title),
        description,
    )
}

/// A section heading with a trailing control (for example a help button)
/// beside the title.
pub fn section_heading_with_help(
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

pub fn setting_row(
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
        .px(px(16.0))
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

/// The one segmented selector used for every choice and boolean toggle.
pub fn segmented<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    segmented_inner(id, options, selected, false, cx, apply)
}

/// [`segmented`] stretched to the full width, with equal-width segments (tab bars).
pub fn segmented_full<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    segmented_inner(id, options, selected, true, cx, apply)
}

fn segmented_inner<T: Copy + PartialEq + 'static, V: 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    fill: bool,
    cx: &mut Context<V>,
    apply: impl Fn(&mut V, T, &mut Context<V>) + 'static,
) -> Div {
    let apply = Rc::new(apply);
    let mut children = Vec::with_capacity(options.len());
    for (index, (value, label)) in options.iter().enumerate() {
        let value = *value;
        let label = *label;
        let active = value == selected;
        let apply = apply.clone();
        let listener = cx.listener(move |view, _, window, cx| {
            window.blur(cx);
            apply(view, value, cx);
            cx.notify();
        });
        children.push(
            div()
                .id(ElementId::named_usize(id, index))
                .h(px(if fill { 28.0 } else { 24.0 }))
                .px(px(10.0))
                .when(fill, |this| this.flex_1().min_w(px(0.0)))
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
                    this.text_color(theme::muted())
                        .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                })
                .child(label)
                .on_click(listener)
                .into_any_element(),
        );
    }

    div()
        .flex()
        .items_center()
        .when(fill, |this| this.w_full())
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .children(children)
}

/// A value shown in place of an editable control.
pub fn read_only_value(value: impl Into<SharedString>, max_width: f32) -> Div {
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
