use super::*;
use zeroize::Zeroize;

impl HomeView {
    fn submit_sudo(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.events.prompt.as_mut() else {
            return;
        };
        if prompt.busy {
            return;
        }
        if prompt.password.is_empty() {
            prompt.error = Some("password cannot be empty".to_string());
            cx.notify();
            return;
        }

        // Move the buffer into the worker so no copy lingers; the engine zeroes it after use.
        let kind = prompt.kind;
        let password = prompt.take_password();
        prompt.busy = true;
        prompt.error = None;
        match kind {
            PromptKind::Sudo => self.worker.submit_sudo(password.into_bytes()),
            PromptKind::VpnPassword => self.worker.submit_vpn_password(password.into_bytes()),
        }
        cx.notify();
    }

    pub(super) fn cancel_prompt(&mut self, cx: &mut Context<Self>) {
        if self.events.prompt.take().is_some() {
            self.worker.cancel_auth();
        }
        cx.notify();
    }

    pub(super) fn cancel_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_prompt(cx);
        window.focus(&self.root_focus, cx);
    }

    fn on_sudo_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return;
        };
        // Once `sudo -S -v` owns the buffer, ignore edits until the worker resolves the prompt.
        if prompt.busy {
            return;
        }

        let command = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if command {
            if event.keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(mut text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let changed = self
                        .events
                        .prompt
                        .as_mut()
                        .is_some_and(|prompt| prompt.add_text(&text));
                    text.zeroize();
                    if changed {
                        cx.notify();
                    }
                }
                cx.stop_propagation();
            }
            return;
        }

        match event.keystroke.key.as_str() {
            "escape" => self.cancel_sudo(window, cx),
            "enter" => self.submit_sudo(cx),
            "backspace" => {
                if let Some(prompt) = self.events.prompt.as_mut() {
                    prompt.password.pop();
                    cx.notify();
                }
            }
            _ => {
                let modifiers = &event.keystroke.modifiers;
                if modifiers.alt || modifiers.function {
                    return;
                }
                let Some(text) = event.keystroke.key_char.as_deref() else {
                    return;
                };
                let changed = self
                    .events
                    .prompt
                    .as_mut()
                    .is_some_and(|prompt| prompt.add_text(text));
                if changed {
                    cx.notify();
                }
            }
        }
    }

    fn vpn_password_description(&self) -> String {
        let username = self.snapshot.username.trim();
        let portal = self.snapshot.portal.trim();
        if username.is_empty() || portal.is_empty() {
            "Enter your VPN password.".to_string()
        } else {
            format!("Enter the password for {username} on {portal}.")
        }
    }

    pub(super) fn sudo_modal(
        &self,
        window: &Window,
        width: f32,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return div();
        };

        let can_submit = !prompt.busy && !prompt.password.is_empty();
        let busy = prompt.busy;
        let busy_label = match prompt.kind {
            PromptKind::Sudo => "Authenticating…",
            PromptKind::VpnPassword => "Signing in…",
        };
        let submit_label = match prompt.kind {
            PromptKind::Sudo => "Continue",
            PromptKind::VpnPassword => "Sign in",
        };
        let kind = prompt.kind;
        let purpose = prompt.purpose.label();
        let title = match kind {
            PromptKind::Sudo => "sudo password",
            PromptKind::VpnPassword => "VPN password",
        };
        let description = match kind {
            PromptKind::Sudo => format!("Required to {purpose} the tunnel"),
            PromptKind::VpnPassword => self.vpn_password_description(),
        };

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            // Swallow clicks outside the card so the main window stays inert.
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .id("sudo-modal-card")
                    .track_focus(&self.sudo_modal_focus)
                    .tab_group()
                    .role(Role::Dialog)
                    .aria_label(title)
                    .w(px(width))
                    .max_h(px(max_height))
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(ui::modal_shadow())
                    .overflow_y_hidden()
                    .child(self.sudo_header(kind, title, description.clone(), cx))
                    .child(self.sudo_password_field(kind, description.clone(), window, cx))
                    .when_some(prompt.error.clone(), |this, error| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .line_clamp(3)
                                .child(error),
                        )
                    })
                    .child(self.sudo_actions(can_submit, busy, busy_label, submit_label, cx))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Esc cancels · Enter submits"),
                    ),
            )
    }

    fn sudo_header(
        &self,
        kind: PromptKind,
        title: &'static str,
        description: String,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .child(ui::icon(
                        "icons/lock-keyhole.svg",
                        14.0,
                        theme::accent(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme::muted())
                            .line_clamp(2)
                            .child(description),
                    )
                    .when(kind == PromptKind::Sudo, |this| {
                        this.child(
                            div()
                                .text_size(px(9.5))
                                .line_height(px(13.0))
                                .text_color(theme::muted())
                                .line_clamp(3)
                                .child(
                                    "Tip: install the Portalis package to connect without a sudo password (Settings › Privileges & diagnostics).",
                                ),
                        )
                    }),
            )
            .child(ui::close_button("sudo-close", cx, |this, window, cx| {
                this.cancel_sudo(window, cx);
            }))
    }

    fn sudo_password_field(
        &self,
        kind: PromptKind,
        description: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return div().id("sudo-password");
        };
        let title = match kind {
            PromptKind::Sudo => "sudo password",
            PromptKind::VpnPassword => "VPN password",
        };
        let busy_label = match kind {
            PromptKind::Sudo => "Authenticating…",
            PromptKind::VpnPassword => "Signing in…",
        };
        let busy = prompt.busy;
        let empty = prompt.password.is_empty();
        let masked = "•".repeat(prompt.password.chars().count());
        let focused = self.sudo_focus.is_focused(window);
        div()
            .id("sudo-password")
            .track_focus(&self.sudo_focus)
            .role(Role::PasswordInput)
            .aria_label(title)
            .aria_description(description)
            .aria_placeholder("Password")
            .a11y_busy(busy)
            .a11y_focus_ring()
            .h(px(36.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if focused {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(theme::bg())
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.sudo_focus, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_sudo_key))
            .child(ui::icon("icons/key-round.svg", 14.0, theme::muted()))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(if empty { theme::muted() } else { theme::text() })
                    .child(if busy {
                        busy_label.to_string()
                    } else if empty {
                        "Password".to_string()
                    } else {
                        masked
                    }),
            )
            .when(focused && !busy, |this| {
                this.child(div().w(px(1.5)).h(px(14.0)).bg(theme::accent()))
            })
    }

    fn sudo_actions(
        &self,
        can_submit: bool,
        busy: bool,
        busy_label: &'static str,
        submit_label: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(
                div()
                    .id("sudo-cancel")
                    .flex_1()
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .a11y_button("Cancel", true)
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cancel_sudo(window, cx);
                    }))
                    .child("Cancel"),
            )
            .child(
                div()
                    .id("sudo-submit")
                    .flex_1()
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .bg(if can_submit {
                        theme::accent()
                    } else {
                        theme::surface_raised()
                    })
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if can_submit {
                        theme::white()
                    } else {
                        theme::muted().alpha(0.65)
                    })
                    .a11y_button(if busy { busy_label } else { submit_label }, can_submit)
                    .when(can_submit, |this| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(theme::accent_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_sudo(cx);
                            }))
                    })
                    .child(if busy {
                        busy_label.to_string()
                    } else {
                        submit_label.to_string()
                    }),
            )
    }
}
