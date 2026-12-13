//! Small shared visual primitives.
//!
//! The production GPUI crate can reuse these almost verbatim; they encode the
//! spacing, radii, and control shapes from the visual spike.

use gpui::prelude::*;
use gpui::{App, ClickEvent, Div, Hsla, Stateful, Window, div, px, svg};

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
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .mb(px(10.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title),
        )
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
        .items_center()
        .justify_between()
        .gap(px(28.0))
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
        .child(div().flex_none().child(control))
}

pub fn segmented(segments: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .children(segments)
}

pub fn segment(
    id: &'static str,
    label: &'static str,
    selected: bool,
    interactive: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .text_size(px(11.5))
        .when(selected, |this| {
            this.bg(theme::surface_raised())
                .text_color(theme::text())
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .when(!selected, |this| {
            this.text_color(theme::muted()).when(interactive, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(theme::surface()).text_color(theme::text()))
            })
        })
        .when(selected && interactive, |this| this.cursor_pointer())
        .child(label)
}

pub fn toggle(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(22.0))
        .w(px(38.0))
        .flex()
        .items_center()
        .rounded_full()
        .cursor_pointer()
        .p(px(2.0))
        .when(on, |this| this.bg(theme::accent()).justify_end())
        .when(!on, |this| {
            this.bg(theme::surface_raised())
                .border_1()
                .border_color(theme::border())
                .justify_start()
        })
        .child(
            div()
                .size(px(16.0))
                .rounded_full()
                .bg(theme::text())
                .shadow_sm(),
        )
}

pub fn select_box(label: &'static str, width: f32) -> Div {
    div()
        .w(px(width))
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .text_size(px(11.5))
        .text_color(theme::text())
        .child(label)
        .child(icon("icons/chevron-down.svg", 12.0, theme::muted()))
}

pub fn value_box(value: &'static str, width: f32) -> Div {
    div()
        .w(px(width))
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .text_size(px(11.5))
        .text_color(theme::text())
        .child(value)
}

pub fn ghost_button(
    id: &'static str,
    label: &'static str,
    icon_path: Option<&'static str>,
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
        .hover(|this| {
            this.bg(theme::surface_raised())
                .border_color(theme::muted())
        })
        .when_some(icon_path, |this, path| {
            this.child(icon(path, 12.0, theme::muted()))
        })
        .child(label)
}
