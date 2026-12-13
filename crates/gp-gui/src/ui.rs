//! Small shared visual primitives.
//!
//! These encode the spacing, radii and control shapes from the visual
//! prototype. Interactive controls are only kept where the production shell
//! has a real action behind them.

use gpui::prelude::*;
use gpui::{div, px, svg, App, ClickEvent, Div, Hsla, SharedString, Stateful, Window};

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

/// A value shown in place of an editable control. Values come from the real
/// config and are deliberately plain text, not styled form fields.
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

/// A neutral label for a disabled or not-yet-wired capability.
pub fn coming_pill(label: &'static str) -> Div {
    div()
        .h(px(22.0))
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(5.0))
        .rounded_full()
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface_raised())
        .text_size(px(9.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::muted())
        .child(dot(4.0, theme::warning()))
        .child(label)
}
