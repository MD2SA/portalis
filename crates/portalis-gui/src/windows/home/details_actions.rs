use super::details::format_error_report;
use super::*;

pub(super) fn notification_copy_text(notification: &HomeNotification) -> String {
    let failure = &notification.failure;
    let mut text = failure.summary.clone();
    if let Some(detail) = &failure.detail {
        text.push('\n');
        text.push_str(detail);
    }
    portalis_core::redact::redact(&text)
}

impl HomeView {
    pub(super) fn copy_notification(&mut self, cx: &mut Context<Self>) {
        let Some(notification) = self.notification.as_ref() else {
            return;
        };
        let report = notification_copy_text(notification);
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.notification_copied = true;
        self.details_feedback = Some("Error copied to clipboard".to_string());
        cx.notify();
    }

    pub(super) fn notification_action(&mut self, cx: &mut Context<Self>) {
        let action = self
            .notification
            .as_ref()
            .and_then(|notification| notification.failure.action);
        match action {
            Some(FailureAction::SwitchToGpclient) => self.switch_to_gpclient(cx),
            None => {}
        }
    }

    fn switch_to_gpclient(&mut self, cx: &mut Context<Self>) {
        let result = self.store.update(cx, |store, cx| {
            let result = store.set_home_backend(BackendPreference::Gpclient);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.notification = None;
                self.notification_copied = false;
                self.notification_details_open = false;
            }
            Err(error) => {
                self.notification = Some(HomeNotification::from_failure(
                    self.state(),
                    Failure::local(error),
                ));
                self.notification_copied = false;
                self.notification_details_open = false;
            }
        }
        cx.notify();
    }

    pub(super) fn copy_error(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.error.is_none() {
            return;
        }
        let logs = self.logs.read(cx).text();
        let report = portalis_core::redact::redact(&format_error_report(&self.snapshot, &logs));
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.details_feedback = Some("Error report copied to clipboard".to_string());
        if self.notification.is_some() && !self.details_open {
            self.notification_copied = true;
        }
        cx.notify();
    }

    pub(super) fn action_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        action: fn(&mut HomeView, &mut Context<HomeView>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .text_size(px(9.5))
            .text_color(if enabled {
                theme::text()
            } else {
                theme::muted().alpha(0.5)
            })
            .a11y_button(label, enabled)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(label)
    }

    pub(super) fn recovery_actions(&self, cx: &mut Context<Self>) -> Div {
        let state = self.state();
        let idle = !state.is_busy() && self.snapshot.installed;
        let mut status = "No reconnect pending".to_string();
        if let Some(reconnect) = self.snapshot.reconnect {
            status = match reconnect.at {
                Some(at) => format!(
                    "{} in {}s (attempt {}/{})",
                    reconnect.reason.label(),
                    at.saturating_duration_since(Instant::now()).as_secs(),
                    reconnect.attempt,
                    reconnect.max_attempts
                ),
                None => format!("{} after disconnect", reconnect.reason.label()),
            };
        }
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(Self::action_button(
                "recovery-retry",
                "Retry",
                idle,
                |this, _| {
                    this.worker.retry();
                },
                cx,
            ));
        if state == VpnState::Connected {
            row = row.child(Self::action_button(
                "recovery-extend",
                "Re-authenticate (reconnects)",
                true,
                |this, _| {
                    this.worker.extend_session();
                },
                cx,
            ));
        }
        if self.snapshot.can_clear_credentials {
            row = if self.clear_confirm {
                row.child(Self::action_button(
                    "recovery-clear-confirm",
                    "Confirm: delete cached sign-in",
                    idle,
                    |this, cx| {
                        this.clear_confirm = false;
                        this.worker.clear_credentials(true);
                        cx.notify();
                    },
                    cx,
                ))
                .child(Self::action_button(
                    "recovery-clear-cancel",
                    "Keep",
                    true,
                    |this, cx| {
                        this.clear_confirm = false;
                        cx.notify();
                    },
                    cx,
                ))
            } else {
                row.child(Self::action_button(
                    "recovery-clear",
                    "Clear credentials & retry",
                    idle,
                    |this, cx| {
                        this.clear_confirm = true;
                        cx.notify();
                    },
                    cx,
                ))
            };
        }
        let live = self.snapshot.details.gateway.trim().to_string();
        let gateways: Vec<_> = if self.snapshot.can_switch_gateway && idle {
            self.snapshot
                .known_gateways
                .iter()
                .filter(|gateway| gateway.host != live && gateway.name != live)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let switch =
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.0))
                .children(gateways.into_iter().enumerate().map(|(index, gateway)| {
                    let host = gateway.host.clone();
                    let label = format!("Switch to {}", gateway.name);
                    div()
                        .id(gpui::ElementId::named_usize("recovery-gateway", index))
                        .a11y_button(label.clone(), true)
                        .h(px(22.0))
                        .px(px(7.0))
                        .flex()
                        .items_center()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::surface_raised())
                        .text_size(px(9.5))
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.border_color(theme::accent_line()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.worker.switch_gateway(host.clone());
                            cx.notify();
                        }))
                        .child(label)
                }));
        if self.snapshot.reconnect.is_some() {
            row = row.child(Self::action_button(
                "recovery-stop",
                "Stop reconnect",
                true,
                |this, _| this.worker.cancel_reconnect(),
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(status),
            )
            .child(row)
            .child(switch)
    }

    pub(super) fn copy_logs(&mut self, cx: &mut Context<Self>) {
        let logs = self.logs.read(cx).text();
        if logs.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(portalis_core::redact::redact(
            &logs,
        )));
        self.details_feedback = Some("Logs copied to clipboard".to_string());
        cx.notify();
    }

    pub(super) fn copy_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        action: fn(&mut HomeView, &mut Context<HomeView>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tone = if enabled {
            theme::text()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id(id)
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(tone)
            .a11y_button(label, enabled)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(ui::icon("icons/copy.svg", 10.0, tone))
            .child(label)
    }

    pub(super) fn view_logs_button(id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .cursor_pointer()
            .a11y_button("View logs", true)
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .on_click(cx.listener(|this, _, _, cx| {
                crate::open_logs(cx, this.logs.clone());
                cx.notify();
            }))
            .child("View logs")
    }
}
