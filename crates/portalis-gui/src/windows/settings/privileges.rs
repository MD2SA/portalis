use super::*;
use crate::desktop::passwordless;

impl SettingsView {
    fn backend_status(&self, cx: &App) -> Option<(bool, &'static str)> {
        cx.try_global::<crate::HomeHandle>().map(|handle| {
            let home = handle.0.read(cx);
            (home.backend_installed(), home.backend_label())
        })
    }

    fn copy_backend_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = crate::components::backend_help::install_guide().command else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(command.to_string()));
        self.backend_command_copied = true;
        cx.notify();
    }

    fn check_backend_again(&mut self, cx: &mut Context<Self>) {
        let home = cx
            .try_global::<crate::HomeHandle>()
            .map(|handle| handle.0.clone());
        if let Some(home) = home {
            home.update(cx, |home, cx| home.check_backend_again(cx));
        }
        self.feedback = None;
        cx.notify();
    }

    pub(super) fn refresh_passwordless(&mut self, cx: &mut Context<Self>) {
        if self.passwordless_checking || self.passwordless_waiting {
            return;
        }
        self.passwordless_checking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async { passwordless::status() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_checking = false;
                this.passwordless_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    fn passwordless_action(&mut self, cx: &mut Context<Self>) {
        if self.passwordless_checking || self.passwordless_waiting {
            return;
        }
        self.passwordless_waiting = true;
        self.feedback = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { passwordless::disable() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_waiting = false;
                this.passwordless_checking = true;
                this.feedback = Some(passwordless_feedback(result));
                cx.notify();
            });
            let status = cx
                .background_executor()
                .spawn(async { passwordless::status() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_checking = false;
                this.passwordless_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    fn passwordless_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::text())
            .cursor_pointer()
            .a11y_button(label, true)
            .hover(|this| this.bg(theme::surface_raised()))
            .child(label)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) {
                    window.blur(cx);
                }
                this.passwordless_action(cx);
            }))
    }

    fn passwordless_control(&self, cx: &mut Context<Self>) -> Div {
        if self.passwordless_waiting {
            return div()
                .text_size(px(10.5))
                .text_color(theme::muted())
                .child("Waiting for authorization…");
        }
        if self.passwordless_checking || self.passwordless_status.is_none() {
            return div()
                .text_size(px(10.5))
                .text_color(theme::muted())
                .child("Checking…");
        }
        let Some(status) = self.passwordless_status.as_ref() else {
            return div();
        };
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.0))
            .when(status.helper, |this| {
                this.child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::success())
                        .child("Enabled through the Portalis helper"),
                )
            })
            .when(!status.helper, |this| {
                this.child(ui::read_only_value(
                    "Install the Portalis package to enable this",
                    360.0,
                ))
            })
            .when(status.legacy_rule, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .max_w(px(210.0))
                                .text_size(px(10.0))
                                .line_height(px(13.0))
                                .text_color(theme::warning())
                                .child(
                                    "An old sudo rule from a previous version is still installed",
                                ),
                        )
                        .child(self.passwordless_button(
                            "passwordless-remove-old",
                            "Remove old sudo rule",
                            cx,
                        )),
                )
            })
    }

    pub(super) fn general_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .child(crate::windows::settings::desktop_card::card(cx))
            .child(self.session_card(cx))
    }

    pub(super) fn privileges_page(&self, cx: &mut Context<Self>) -> Div {
        let config_path = portalis_core::config::Config::path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Config directory unavailable".to_string());
        let (backend_installed, backend_label) = self.backend_status(cx).unwrap_or((true, "none"));
        let missing_card = (!backend_installed).then(|| {
            crate::components::backend_help::missing_card(
                "settings-backend",
                crate::components::backend_help::install_guide(),
                self.backend_command_copied,
                cx,
                |this, _, cx| this.copy_backend_command(cx),
                |this, _, cx| this.check_backend_again(cx),
            )
        });
        let backend_control = if backend_installed {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(ui::dot(5.0, theme::success()))
                .child(ui::read_only_value(backend_label.to_string(), 240.0))
        } else {
            div()
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::warning())
                .child("Not installed")
        };

        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .when_some(missing_card, |this, card| this.child(card))
            .child(ui::section(
                "Privileges",
                "How Portalis gets administrator access.",
                vec![ui::setting_row(
                    "Connect without a password",
                    "Uses the Portalis helper instead of asking for a password.",
                    self.passwordless_control(cx),
                    true,
                )
                .into_any_element()],
            ))
            .child(ui::section(
                "Diagnostics",
                "Backend, logs and configuration file location.",
                vec![
                    ui::setting_row(
                        "VPN backend",
                        "GlobalProtect client required for connections.",
                        backend_control,
                        false,
                    )
                    .into_any_element(),
                    ui::setting_row(
                        "Logs",
                        "Engine and backend output. Search, copy or export with secrets hidden.",
                        div()
                            .id("diagnostics-open-logs")
                            .h(px(28.0))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .cursor_pointer()
                            .a11y_button("Open logs", true)
                            .hover(|this| this.bg(theme::surface_raised()))
                            .child("Open logs")
                            .on_click(cx.listener(|_, _, _, cx| {
                                crate::desktop::open_logs(cx);
                            })),
                        false,
                    )
                    .into_any_element(),
                    ui::setting_row(
                        "Config file",
                        "Where portalis keeps its settings.",
                        ui::read_only_value(config_path, 360.0),
                        true,
                    )
                    .into_any_element(),
                ],
            ))
    }
}
