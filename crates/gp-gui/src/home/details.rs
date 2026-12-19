use super::*;

const ERROR_REPORT_LOG_LINES: usize = 30;

pub(super) fn format_error_report(snapshot: &EngineSnapshot, logs: &str) -> String {
    let error = snapshot.error.as_deref().unwrap_or("No error recorded");

    let mut report = String::new();
    report.push_str(&format!(
        "portalis v{} connection error report\n",
        portalis_vpn::VERSION
    ));
    report.push_str(&format!(
        "Platform: {}/{}\n\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    report.push_str(&format!("Error: {error}\n\n"));
    report.push_str(&format_report_context(snapshot));
    report.push_str("\n--- Recent engine log ---\n");

    let lines: Vec<&str> = logs
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        report.push_str("No engine events buffered\n");
    } else {
        let start = lines.len().saturating_sub(ERROR_REPORT_LOG_LINES);
        for line in &lines[start..] {
            report.push_str(line);
            report.push('\n');
        }
    }

    report
}

fn session_expiry_text(snapshot: &EngineSnapshot) -> String {
    match snapshot.session_expires_at {
        Some(at) => match at.duration_since(std::time::SystemTime::now()) {
            Ok(left) => format!("{} left", portalis_vpn::session::format_remaining(left)),
            Err(_) => "Expired".to_string(),
        },
        None if snapshot.state == VpnState::Connected => "Lifetime not reported".to_string(),
        None => "—".to_string(),
    }
}

fn details_row(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .py(px(2.0))
        .child(
            div()
                .w(px(78.0))
                .flex_none()
                .text_size(px(9.5))
                .line_height(px(14.0))
                .text_color(theme::muted())
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(10.5))
                .line_height(px(14.0))
                .text_color(theme::text())
                .child(value),
        )
}

fn details_section(title: &'static str, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::muted())
                .child(title),
        )
        .child(
            div()
                .rounded(px(8.0))
                .border_1()
                .border_color(theme::border())
                .bg(theme::bg())
                .p(px(9.0))
                .child(body),
        )
}

impl HomeView {
    pub(super) fn open_details(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();
        self.details_open = true;
        self.details_feedback = None;
        // Details is live session state; refresh once on open for an immediate snapshot.
        self.worker.refresh();
        cx.notify();
    }

    pub(super) fn copy_error(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.error.is_none() {
            return;
        }
        let logs = self.logs.read(cx).text();
        let report = portalis_vpn::redact::redact(&format_error_report(&self.snapshot, &logs));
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
            .h(px(24.0))
            .px(px(8.0))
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
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(label)
    }

    fn recovery_actions(&self, cx: &mut Context<Self>) -> Div {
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
                    div()
                        .id(gpui::ElementId::named_usize("recovery-gateway", index))
                        .h(px(24.0))
                        .px(px(8.0))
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
                        .child(format!("Switch to {}", gateway.name))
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

    fn copy_logs(&mut self, cx: &mut Context<Self>) {
        let logs = self.logs.read(cx).text();
        if logs.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(portalis_vpn::redact::redact(
            &logs,
        )));
        self.details_feedback = Some("Logs copied to clipboard".to_string());
        cx.notify();
    }

    pub(super) fn copy_button(
        id: &'static str,
        label: &'static str,
        height: f32,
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
            .h(px(height))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(tone)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.border_color(theme::accent_line()))
                    .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            })
            .child(ui::icon("icons/copy.svg", 11.0, tone))
            .child(label)
    }

    pub(super) fn view_logs_button(id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .text_size(px(9.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .on_click(cx.listener(|this, _, _, cx| {
                crate::open_logs(cx, this.logs.clone());
                cx.notify();
            }))
            .child("View logs")
    }

    pub(super) fn details_sheet(&self, cx: &mut Context<Self>) -> Div {
        let error = self.snapshot.error.clone();
        let has_error = error.is_some();
        let (logs, has_logs) = {
            let store = self.logs.read(cx);
            (store.text(), !store.is_empty())
        };
        let feedback = self.details_feedback.clone();
        let state = self.state();
        let tone = if state == VpnState::Error {
            theme::error()
        } else {
            theme::warning()
        };

        let tunnel = div()
            .flex()
            .flex_col()
            .child(details_row("State", state.label().to_string()))
            .child(details_row("Backend", self.backend_summary()))
            .child(details_row("Profile", self.profile_display()))
            .child(details_row(
                "Mode",
                mode_label(self.snapshot.mode).to_string(),
            ))
            .child(details_row("Portal", self.portal_display()))
            .child(details_row("Gateway", self.gateway_label()))
            .child(details_row(
                "Live gateway",
                display_or(&self.snapshot.details.gateway, "—"),
            ))
            .child(details_row(
                "Gateway IP",
                display_or(&self.snapshot.details.gateway_ip, "—"),
            ))
            .child(details_row(
                "IP",
                display_or(&self.snapshot.details.ip, "—"),
            ))
            .child(details_row(
                "Protocol",
                display_or(&self.snapshot.details.protocol, "—"),
            ))
            .child(details_row(
                "Active for",
                display_or(&self.snapshot.details.uptime, "—"),
            ))
            .child(details_row("Session", session_expiry_text(&self.snapshot)))
            .child(details_row(
                "Tracked tunnel",
                if self.snapshot.has_child {
                    "Yes · a child process is still tracked".to_string()
                } else {
                    "No".to_string()
                },
            ));

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w(px(332.0))
                    .h(px(462.0))
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .child(
                        div()
                            .h(px(44.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .border_b_1()
                            .border_color(theme::divider())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Connection details"),
                            )
                            .child(Self::copy_button(
                                "details-copy-error",
                                "Copy error",
                                24.0,
                                has_error,
                                HomeView::copy_error,
                                cx,
                            ))
                            .child(
                                div()
                                    .id("details-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.details_open = false;
                                        this.details_feedback = None;
                                        cx.notify();
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .when_some(feedback, |this, feedback| {
                        this.child(
                            div()
                                .px(px(14.0))
                                .py(px(7.0))
                                .border_b_1()
                                .border_color(theme::divider())
                                .bg(theme::success_soft())
                                .text_size(px(9.5))
                                .text_color(theme::success())
                                .child(feedback),
                        )
                    })
                    .child(
                        div()
                            .id("details-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_y_scroll()
                            .scrollbar_width(px(6.0))
                            .p(px(12.0))
                            .flex()
                            .flex_col()
                            .gap(px(11.0))
                            .child(details_section(
                                "Error",
                                div()
                                    .text_size(px(10.0))
                                    .line_height(px(15.0))
                                    .text_color(if has_error { tone } else { theme::muted() })
                                    .child(
                                        error
                                            .clone()
                                            .unwrap_or_else(|| "No error recorded".to_string()),
                                    ),
                            ))
                            .child(details_section("Recovery", self.recovery_actions(cx)))
                            .child(details_section("Tunnel", tunnel))
                            .child(details_section(
                                "Engine log",
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .line_height(px(13.0))
                                            .text_color(if has_logs {
                                                theme::text()
                                            } else {
                                                theme::muted()
                                            })
                                            .child(if has_logs {
                                                logs
                                            } else {
                                                "No engine events buffered yet".to_string()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(Self::copy_button(
                                                "details-copy-logs",
                                                "Copy logs",
                                                26.0,
                                                has_logs,
                                                HomeView::copy_logs,
                                                cx,
                                            ))
                                            .child(Self::view_logs_button("details-view-logs", cx)),
                                    ),
                            )),
                    )
                    .child(
                        div()
                            .h(px(30.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_t_1()
                            .border_color(theme::divider())
                            .text_size(px(9.0))
                            .text_color(theme::muted())
                            .child("Scroll for the full log")
                            .child("Esc closes"),
                    ),
            )
    }
}
