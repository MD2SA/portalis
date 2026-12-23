use gpui::prelude::*;
use gpui::{
    accesskit, div, px, App, ClickEvent, Context, Div, ElementId, Hsla, Role, Stateful, Window,
};

use portalis_core::platform::InstallPlan;

use crate::components::a11y::A11yExt;
use crate::components::theme;
use crate::components::ui;
use crate::desktop::backend_install::{self, State as InstallState};

pub(crate) const MISSING_TITLE: &str = "GlobalProtect client not found";
pub(crate) const MISSING_BODY: &str = "Portalis needs globalprotect-openconnect to connect.";

const INSTALLING_TEXT: &str = "Installing globalprotect-openconnect…";
const DONE_TEXT: &str =
    "Installed globalprotect-openconnect. Press Check again if this message stays.";

pub(crate) fn install_guide() -> InstallPlan {
    InstallPlan::for_system()
}

fn id(prefix: &'static str, suffix: &'static str) -> ElementId {
    ElementId::Name(format!("{prefix}-{suffix}").into())
}

fn button_frame(id: ElementId) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(8.0))
        .border_1()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

fn primary_button(
    id: ElementId,
    label: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button_frame(id)
        .border_color(theme::accent())
        .bg(theme::accent())
        .text_color(theme::white())
        .cursor_pointer()
        .a11y_button(label, true)
        .hover(|this| this.bg(theme::accent_hover()))
        .child(label)
        .on_click(listener)
}

fn secondary_button(
    id: ElementId,
    label: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button_frame(id)
        .border_color(theme::border())
        .bg(theme::surface_raised())
        .text_color(theme::text())
        .cursor_pointer()
        .a11y_button(label, true)
        .hover(|this| this.border_color(theme::accent_line()))
        .child(label)
        .on_click(listener)
}

fn disabled_button(id: ElementId, label: &'static str) -> Stateful<Div> {
    button_frame(id)
        .border_color(theme::border().alpha(0.6))
        .bg(theme::surface_raised())
        .text_color(theme::muted().alpha(0.65))
        .a11y_button(label, false)
        .child(label)
}

fn primary_icon_button(
    id: ElementId,
    icon: &'static str,
    label: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button_frame(id)
        .border_color(theme::accent())
        .bg(theme::accent())
        .text_color(theme::white())
        .cursor_pointer()
        .a11y_button(label, true)
        .hover(|this| this.bg(theme::accent_hover()))
        .child(ui::icon(icon, 13.0, theme::white()))
        .child(label)
        .on_click(listener)
}

fn secondary_icon_button(
    id: ElementId,
    icon: &'static str,
    label: &'static str,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button_frame(id)
        .font_weight(gpui::FontWeight::MEDIUM)
        .border_color(theme::border())
        .bg(theme::surface_raised())
        .text_color(theme::text())
        .cursor_pointer()
        .a11y_button(label, true)
        .hover(|this| this.border_color(theme::accent_line()))
        .child(ui::icon(icon, 12.0, theme::muted()))
        .child(label)
        .on_click(listener)
}

pub(crate) fn missing_card<T: 'static>(
    id_prefix: &'static str,
    guide: InstallPlan,
    command_copied: bool,
    cx: &mut Context<T>,
    on_copy: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    on_check: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> Div {
    let guide_url = guide.url;
    let guide_click = cx.listener(move |_, _, _, cx| {
        cx.open_url(guide_url);
    });
    let copy_click = cx.listener(move |this, _, window, cx| on_copy(this, window, cx));
    let check_click = cx.listener(move |this, _, window, cx| on_check(this, window, cx));

    let state = crate::desktop::backend_install_state(cx);
    let quit_notice = crate::desktop::backend_install_quit_notice(cx);
    let can_install = crate::desktop::backend_install_available(cx);
    let method = guide.method;

    let mut feedback: Option<(String, Hsla)> = None;
    let mut show_install = false;
    let mut install_disabled = false;
    let mut install_label = "Install";
    let mut show_cancel = false;

    if let Some(method) = method {
        match &state {
            InstallState::Idle { note } => {
                show_install = can_install;
                if let Some(note) = note {
                    feedback = Some((note.clone(), theme::warning()));
                }
            }
            InstallState::Confirm { .. } => {
                show_install = can_install;
                show_cancel = true;
                feedback = Some((
                    backend_install::confirmation(method).to_string(),
                    theme::text(),
                ));
            }
            InstallState::Installing { .. } => {
                show_install = true;
                install_disabled = true;
                install_label = "Installing…";
                let (text, color) = if quit_notice {
                    (backend_install::QUIT_BLOCKED_NOTICE, theme::warning())
                } else {
                    (INSTALLING_TEXT, theme::muted())
                };
                feedback = Some((text.to_string(), color));
            }
            InstallState::Failed { message } => {
                show_install = can_install;
                feedback = Some((message.clone(), theme::error()));
            }
            InstallState::Done => {
                feedback = Some((DONE_TEXT.to_string(), theme::success()));
            }
        }
    }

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
                        .a11y_button(
                            if command_copied {
                                "Install command copied"
                            } else {
                                "Copy install command"
                            },
                            true,
                        )
                        .child(if command_copied { "Copied" } else { "Copy" })
                        .on_click(copy_click),
                ),
        );
    }

    if let Some((text, color)) = feedback {
        let error = color == theme::error();
        card = card.child(
            div()
                .id(id(id_prefix, "feedback"))
                .role(if error { Role::Alert } else { Role::Status })
                .aria_label(text.clone())
                .a11y_live(if error {
                    accesskit::Live::Assertive
                } else {
                    accesskit::Live::Polite
                })
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(color)
                .child(text),
        );
    }

    let install_click = cx.listener(move |_, _, _, cx| {
        let Some(method) = method else {
            return;
        };
        if matches!(
            crate::desktop::backend_install_state(cx),
            InstallState::Confirm { .. }
        ) {
            crate::desktop::confirm_backend_install(cx, method);
        } else {
            crate::desktop::request_backend_install(cx, method);
        }
    });
    let cancel_click = cx.listener(|_, _, _, cx| {
        crate::desktop::cancel_backend_install(cx);
    });

    let guide_primary = !show_install;
    let mut buttons = div().flex().flex_wrap().items_center().gap(px(8.0));
    if show_install {
        let install_id = id(id_prefix, "install");
        if install_disabled {
            buttons = buttons.child(disabled_button(install_id, install_label));
        } else {
            buttons = buttons.child(primary_button(install_id, install_label, install_click));
        }
    }
    if show_cancel {
        buttons = buttons.child(secondary_button(
            id(id_prefix, "install-cancel"),
            "Cancel",
            cancel_click,
        ));
    }
    if guide_primary {
        buttons = buttons.child(primary_icon_button(
            id(id_prefix, "guide"),
            "icons/external-link.svg",
            "Open install guide",
            guide_click,
        ));
    } else {
        buttons = buttons.child(secondary_icon_button(
            id(id_prefix, "guide"),
            "icons/external-link.svg",
            "Open install guide",
            guide_click,
        ));
    }
    buttons = buttons.child(secondary_icon_button(
        id(id_prefix, "check"),
        "icons/rotate-ccw.svg",
        "Check again",
        check_click,
    ));
    card.child(buttons)
}
