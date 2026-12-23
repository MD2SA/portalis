use super::*;

pub(super) fn reconcile_notification(
    notification: &mut Option<HomeNotification>,
    last_error: &mut Option<Failure>,
    state: VpnState,
    snapshot_error: Option<&Failure>,
    error_event: Option<&Failure>,
    prompt_open: bool,
    prompt_owns_error: bool,
) -> bool {
    let mut replaced = false;
    if let Some(failure) = error_event {
        if prompt_owns_error {
            // The sudo modal shows this error itself; remember it so closing
            // the prompt cannot surface the same lockout as a stale toast.
            *last_error = snapshot_error.or(Some(failure)).cloned();
        } else {
            *notification = Some(HomeNotification::from_failure(state, failure.clone()));
            *last_error = Some(failure.clone());
            replaced = true;
        }
    }

    match snapshot_error {
        Some(error) => {
            if last_error.as_ref() != Some(error) {
                if prompt_open {
                    *last_error = Some(error.clone());
                } else {
                    *notification = Some(HomeNotification::from_failure(state, error.clone()));
                    *last_error = Some(error.clone());
                    replaced = true;
                }
            }
        }
        None if error_event.is_none() => {
            // Error cleared: drop any stale notice and allow a future failure
            // with the same text to notify again.
            if notification.is_some() {
                replaced = true;
            }
            *notification = None;
            *last_error = None;
        }
        None => {}
    }

    replaced
}

impl HomeView {
    // Sibling of the base content so it never consumes layout height or moves Connect.
    pub(super) fn notification(
        &self,
        cx: &mut Context<Self>,
        top: f32,
        inset: f32,
    ) -> Option<Stateful<Div>> {
        if !self.snapshot.installed {
            return None;
        }
        let notification = self.notification.clone()?;
        let tone = notification.tone_color();
        let has_error = self.snapshot.error.is_some();
        let copy_label = if self.notification_copied {
            "Copied"
        } else {
            "Copy error"
        };
        let failure = &notification.failure;
        let detail = failure.detail.clone();
        let details_open = self.notification_details_open;

        let label = notification_label(&notification);
        Some(
            div()
                .id("home-notification")
                .role(Role::Alert)
                .aria_label(label)
                .a11y_live(accesskit::Live::Assertive)
                .absolute()
                .top(px(top))
                .left(px(inset))
                .right(px(inset))
                .occlude()
                .overflow_hidden()
                .rounded(px(9.0))
                .border_1()
                .border_color(tone.alpha(0.38))
                .bg(theme::surface())
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(12.0), theme::shadow_soft()).blur_radius(px(24.0)),
                    BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                ])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_stretch()
                        .child(div().w(px(3.0)).flex_none().bg(tone))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .p(px(9.0))
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(ui::icon("icons/info.svg", 13.0, tone))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(notification.title),
                                        )
                                        .child(
                                            div()
                                                .id("home-notification-dismiss")
                                                .size(px(20.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(5.0))
                                                .cursor_pointer()
                                                .a11y_button("Dismiss notification", true)
                                                .hover(|this| this.bg(theme::surface_raised()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.dismiss_notification(cx);
                                                }))
                                                .child(ui::icon(
                                                    "icons/x.svg",
                                                    11.0,
                                                    theme::muted(),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .line_height(px(13.0))
                                        .text_color(theme::text())
                                        .child(failure.summary.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(5.0))
                                        .when_some(failure.action, |this, action| {
                                            this.child(Self::action_button(
                                                "home-notification-action",
                                                action.label(),
                                                !self.state().is_busy() && self.snapshot.installed,
                                                HomeView::notification_action,
                                                cx,
                                            ))
                                        })
                                        .child(Self::copy_button(
                                            "home-notification-copy",
                                            copy_label,
                                            has_error,
                                            HomeView::copy_notification,
                                            cx,
                                        ))
                                        .when_some(detail.clone(), |this, _| {
                                            this.child(
                                                div()
                                                    .id("home-notification-details")
                                                    .h(px(22.0))
                                                    .px(px(8.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(px(6.0))
                                                    .border_1()
                                                    .border_color(theme::border())
                                                    .bg(theme::surface_raised())
                                                    .text_size(px(9.5))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text())
                                                    .cursor_pointer()
                                                    .a11y_button(
                                                        if details_open {
                                                            "Hide error details"
                                                        } else {
                                                            "Show error details"
                                                        },
                                                        true,
                                                    )
                                                    .aria_expanded(details_open)
                                                    .hover(|this| {
                                                        this.border_color(theme::accent_line())
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.notification_details_open =
                                                            !this.notification_details_open;
                                                        cx.notify();
                                                    }))
                                                    .child(if details_open {
                                                        "Hide details"
                                                    } else {
                                                        "Details"
                                                    }),
                                            )
                                        })
                                        .when(view_logs_action_visible(self.state()), |this| {
                                            this.child(Self::view_logs_button(
                                                "home-notification-logs",
                                                cx,
                                            ))
                                        }),
                                )
                                .when_some(detail.filter(|_| details_open), |this, detail| {
                                    this.child(
                                        div()
                                            .id("home-notification-technical")
                                            .role(Role::Label)
                                            .aria_label(format!("Error details: {detail}"))
                                            .w_full()
                                            .max_h(px(110.0))
                                            .overflow_y_scroll()
                                            .scrollbar_width(px(5.0))
                                            .rounded(px(6.0))
                                            .border_1()
                                            .border_color(theme::border())
                                            .bg(theme::bg())
                                            .p(px(7.0))
                                            .text_size(px(9.5))
                                            .line_height(px(13.0))
                                            .text_color(theme::muted())
                                            .child(detail),
                                    )
                                }),
                        ),
                ),
        )
    }

    fn dismiss_notification(&mut self, cx: &mut Context<Self>) {
        if self.notification.take().is_some() {
            self.notification_copied = false;
            self.notification_details_open = false;
            cx.notify();
        }
    }

    fn update_banner() -> Stateful<Div> {
        div()
            .id("home-update-notice")
            .mt(px(6.0))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::accent_line())
            .bg(theme::surface())
            .px(px(9.0))
            .py(px(6.0))
    }

    fn update_text(text: impl Into<gpui::SharedString>, color: Hsla) -> Div {
        div()
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(10.0))
            .line_height(px(13.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(color)
            .child(text.into())
    }

    pub(super) fn update_notice(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        use crate::desktop::update_install::{Stage, State as UpdateState};

        match crate::desktop::update_install_state(cx) {
            UpdateState::Running { stage, .. } => {
                let message =
                    if crate::desktop::update_quit_notice(cx) && stage == Stage::Installing {
                        crate::desktop::update_install::QUIT_BLOCKED_NOTICE
                    } else {
                        stage.label()
                    };
                Some(
                    Self::update_banner()
                        .role(Role::Status)
                        .aria_label(message.to_string())
                        .a11y_live(accesskit::Live::Polite)
                        .child(ui::icon("icons/info.svg", 12.0, theme::accent()))
                        .child(Self::update_text(message, theme::text())),
                )
            }
            UpdateState::Installed { .. } => Some(
                Self::update_banner()
                    .role(Role::Status)
                    .aria_label("Update installed. Restart portalis to finish the update.")
                    .a11y_live(accesskit::Live::Polite)
                    .child(ui::icon("icons/check.svg", 12.0, theme::success()))
                    .child(Self::update_text(
                        "Restart portalis to finish the update.",
                        theme::text(),
                    )),
            ),
            UpdateState::Failed { version, message } => {
                let text = format!("Update to {version} failed: {message}");
                Some(
                    Self::update_banner()
                        .role(Role::Alert)
                        .aria_label(text.clone())
                        .a11y_live(accesskit::Live::Assertive)
                        .child(ui::icon("icons/info.svg", 12.0, theme::error()))
                        .child(Self::update_text(text, theme::error()))
                        .child(
                            div()
                                .id("home-update-details")
                                .flex_none()
                                .h(px(20.0))
                                .px(px(6.0))
                                .flex()
                                .items_center()
                                .rounded(px(5.0))
                                .text_size(px(9.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::accent())
                                .cursor_pointer()
                                .a11y_button("Open update details", true)
                                .hover(|this| this.bg(theme::surface_raised()))
                                .child("Details")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_overlays();
                                    crate::open_settings_at(
                                        cx,
                                        this.store.clone(),
                                        crate::SettingsSection::About,
                                    );
                                    cx.notify();
                                })),
                        ),
                )
            }
            UpdateState::Idle => {
                let release = crate::desktop::available_update(cx)?;
                let version = release.version.to_string();
                let install_release = release.clone();
                let dismiss_version = version.clone();
                let text = format!("Portalis {version} is available.");
                Some(
                    Self::update_banner()
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .a11y_live(accesskit::Live::Polite)
                        .child(ui::icon("icons/info.svg", 12.0, theme::accent()))
                        .child(Self::update_text(text, theme::text()))
                        .child(
                            div()
                                .id("home-update-install")
                                .flex_none()
                                .h(px(20.0))
                                .px(px(6.0))
                                .flex()
                                .items_center()
                                .rounded(px(5.0))
                                .bg(theme::accent())
                                .text_size(px(9.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .cursor_pointer()
                                .a11y_button(format!("Install update {version}"), true)
                                .hover(|this| this.bg(theme::accent_hover()))
                                .child("Update")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    crate::desktop::start_update(cx, install_release.clone());
                                })),
                        )
                        .child(
                            div()
                                .id("home-update-dismiss")
                                .flex_none()
                                .size(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .a11y_button("Dismiss update notice", true)
                                .hover(|this| this.bg(theme::surface_raised()))
                                .child(ui::icon("icons/x.svg", 11.0, theme::muted()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    crate::desktop::dismiss_update(cx, &dismiss_version);
                                    this.notification_copied = false;
                                    cx.notify();
                                })),
                        ),
                )
            }
        }
    }
}
