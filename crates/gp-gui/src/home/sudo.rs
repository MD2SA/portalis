use super::*;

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

        // Move the buffer into the worker: no clone, and the engine zeroes the
        // bytes after the worker finishes.
        let kind = prompt.kind;
        let password = std::mem::take(&mut prompt.password);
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

    fn cancel_sudo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_prompt(cx);
        window.focus(&self.root_focus, cx);
    }

    fn on_sudo_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return;
        };
        // Once `sudo -S -v` owns the buffer, ignore further typing and editing
        // until the worker resolves the prompt.
        if prompt.busy {
            return;
        }

        let command = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if command {
            if event.keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let printable: String = text.chars().filter(|ch| !ch.is_control()).collect();
                    if !printable.is_empty() {
                        if let Some(prompt) = self.events.prompt.as_mut() {
                            prompt.password.push_str(&printable);
                        }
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
                let printable: String = text.chars().filter(|ch| !ch.is_control()).collect();
                if printable.is_empty() {
                    return;
                }
                if let Some(prompt) = self.events.prompt.as_mut() {
                    prompt.password.push_str(&printable);
                }
                cx.notify();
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

    pub(super) fn sudo_modal(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(prompt) = self.events.prompt.as_ref() else {
            return div();
        };

        let masked = "•".repeat(prompt.password.chars().count());
        let empty = prompt.password.is_empty();
        let busy = prompt.busy;
        let can_submit = !busy && !empty;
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
        let busy_label = match kind {
            PromptKind::Sudo => "Authenticating…",
            PromptKind::VpnPassword => "Signing in…",
        };
        let submit_label = match kind {
            PromptKind::Sudo => "Continue",
            PromptKind::VpnPassword => "Sign in",
        };
        let focused = self.sudo_focus.is_focused(window);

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
                    .w(px(312.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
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
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .child(ui::icon(
                                        "icons/lock-keyhole.svg",
                                        15.0,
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
                                            .child(description),
                                    )
                                    .when(kind == PromptKind::Sudo, |this| {
                                        this.child(
                                            div()
                                                .text_size(px(9.5))
                                                .line_height(px(13.0))
                                                .text_color(theme::muted())
                                                .child(
                                                    "Tip: install the Portalis package to connect without a sudo password (Settings › General).",
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("sudo-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_sudo(window, cx);
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .child(
                        div()
                            .id("sudo-password")
                            .track_focus(&self.sudo_focus)
                            .h(px(40.0))
                            .px(px(11.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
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
                                    .text_size(px(13.0))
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
                                this.child(div().w(px(1.5)).h(px(16.0)).bg(theme::accent()))
                            }),
                    )
                    .when_some(prompt.error.clone(), |this, error| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("sudo-cancel")
                                    .flex_1()
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .cursor_pointer()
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
                                    .h(px(38.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .bg(if can_submit {
                                        theme::accent()
                                    } else {
                                        theme::surface_raised()
                                    })
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if can_submit {
                                        theme::white()
                                    } else {
                                        theme::muted().alpha(0.65)
                                    })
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
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Esc cancels · Enter submits"),
                    ),
            )
    }
}
