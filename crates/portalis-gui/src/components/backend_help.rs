use gpui::prelude::*;
use gpui::{div, px, Context, Div, ElementId, Window};

use portalis_core::platform::InstallGuide;

use crate::components::theme;
use crate::components::ui;

pub(crate) const MISSING_TITLE: &str = "GlobalProtect client not found";
pub(crate) const MISSING_BODY: &str = "Portalis needs globalprotect-openconnect to connect.";

pub(crate) fn install_guide() -> InstallGuide {
    InstallGuide::for_system()
}

fn id(prefix: &'static str, suffix: &'static str) -> ElementId {
    ElementId::Name(format!("{prefix}-{suffix}").into())
}

pub(crate) fn missing_card<T: 'static>(
    id_prefix: &'static str,
    guide: InstallGuide,
    command_copied: bool,
    cx: &mut Context<T>,
    on_copy: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    on_check: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> Div {
    let guide_click = cx.listener(move |_, _, _, cx| {
        cx.open_url(guide.url);
    });
    let copy_click = cx.listener(move |this, _, window, cx| on_copy(this, window, cx));
    let check_click = cx.listener(move |this, _, window, cx| on_check(this, window, cx));

    let mut card = div()
        .w_full()
        .rounded(px(12.0))
        .border_1()
        .border_color(theme::warning().alpha(0.30))
        .bg(theme::surface())
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(
                    div()
                        .size(px(32.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::warning().alpha(0.30))
                        .bg(theme::warning_soft())
                        .child(ui::icon("icons/info.svg", 16.0, theme::warning())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(MISSING_TITLE),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.0))
                                .text_color(theme::muted())
                                .child(MISSING_BODY),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(theme::muted())
                .child(guide.steps),
        );

    if let Some(command) = guide.command {
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg())
                .p(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child(command),
                )
                .child(
                    div()
                        .id(id(id_prefix, "copy"))
                        .h(px(24.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::surface_raised())
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.border_color(theme::accent_line()))
                        .child(if command_copied { "Copied" } else { "Copy" })
                        .on_click(copy_click),
                ),
        );
    }

    card.child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id(id(id_prefix, "guide"))
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .rounded(px(8.0))
                    .bg(theme::accent())
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::white())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::accent_hover()))
                    .child(ui::icon("icons/external-link.svg", 13.0, theme::white()))
                    .child("Open install guide")
                    .on_click(guide_click),
            )
            .child(
                div()
                    .id(id(id_prefix, "check"))
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .child(ui::icon("icons/rotate-ccw.svg", 12.0, theme::text()))
                    .child("Check again")
                    .on_click(check_click),
            ),
    )
}
