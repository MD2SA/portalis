use super::*;

// Waits so a tunnel is never dropped; on timeout it returns to the confirmation.
const QUIT_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy)]
pub(super) struct QuitPending {
    started: Instant,
    cancel_sent: bool,
    disconnect_sent: bool,
}

impl QuitPending {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            cancel_sent: false,
            disconnect_sent: false,
        }
    }
}

impl HomeView {
    pub(super) fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();

        if self.allow_quit || !quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.allow_quit = true;
            cx.quit();
            return;
        }
        self.quit_prompt = true;
        self.quit_pending = None;
        self.quit_error = None;
        cx.notify();
    }

    pub(crate) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.allow_quit || crate::desktop::keep_in_tray(cx) {
            // Keep-in-tray: closing only hides the window.
            return true;
        }
        if self.quit_prompt {
            // A second close request must not reset an in-flight disconnect.
            return false;
        }
        if quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.close_overlays();
            self.quit_prompt = true;
            self.quit_pending = None;
            self.quit_error = None;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn begin_disconnect_and_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = Some(QuitPending::new());
        self.quit_error = None;
        let should_quit = self.advance_quit(cx);
        cx.notify();
        if should_quit {
            cx.quit();
        }
    }

    fn quit_anyway(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = None;
        self.quit_prompt = false;
        self.allow_quit = true;
        cx.quit();
    }

    pub(super) fn stay(&mut self, cx: &mut Context<Self>) {
        self.quit_pending = None;
        self.quit_prompt = false;
        self.quit_error = None;
        cx.notify();
    }

    pub(super) fn advance_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.quit_pending.is_none() {
            return false;
        }
        if let Some(kind) = self.events.prompt.as_ref().map(|prompt| prompt.kind) {
            match kind {
                PromptKind::Sudo => {
                    // Disconnect needs credentials; let the sudo modal take over
                    // and ask the user to quit again afterwards.
                    self.quit_pending = None;
                    self.quit_prompt = false;
                    self.logs.update(cx, |store, cx| {
                        store.mutate(cx, |logs| {
                            logs.push_now("Disconnect needs sudo. Finish the prompt, then quit.");
                        });
                    });
                    cx.notify();
                    return false;
                }
                PromptKind::VpnPassword => {
                    // Cancel the sign-in like the modal's Cancel button so the
                    // typed password is dropped, then let the quit continue.
                    self.cancel_prompt(cx);
                    if let Some(pending) = self.quit_pending.as_mut() {
                        pending.cancel_sent = true;
                    }
                }
            }
        }

        let state = self.snapshot.state;
        let has_child = self.snapshot.has_child;
        if !state.is_active() && !has_child {
            self.quit_pending = None;
            self.allow_quit = true;
            return true;
        }

        let Some(pending) = self.quit_pending.as_ref() else {
            return false;
        };
        if pending.started.elapsed() >= QUIT_DISCONNECT_TIMEOUT {
            self.quit_pending = None;
            self.quit_error = Some(
                "The tunnel did not report Disconnected in time. Stay to keep trying, or quit anyway."
                    .to_string(),
            );
            cx.notify();
            return false;
        }

        let mut cancel = false;
        let mut disconnect = false;
        if let Some(pending) = self.quit_pending.as_mut() {
            if matches!(
                state,
                VpnState::WaitingBrowser | VpnState::WaitingSudo | VpnState::Connecting
            ) {
                if !pending.cancel_sent {
                    pending.cancel_sent = true;
                    cancel = true;
                }
            } else if (state == VpnState::Connected || has_child) && !pending.disconnect_sent {
                pending.disconnect_sent = true;
                disconnect = true;
            }
        }
        if cancel {
            self.worker.cancel_auth();
        }
        if disconnect {
            self.worker.disconnect();
        }
        false
    }

    // Sibling overlay so it wins over the sudo prompt.
    pub(super) fn quit_modal(&self, cx: &mut Context<Self>) -> Div {
        let pending = self.quit_pending.is_some();
        let state = self.state();
        let has_child = self.snapshot.has_child;
        let body = if pending {
            "Waiting for the worker to report Disconnected…".to_string()
        } else if has_child {
            format!(
                "The connection is {} and a tunnel process is still tracked. Quitting now will drop it.",
                state.label()
            )
        } else {
            format!(
                "The connection is {}. Quitting now will drop the tunnel.",
                state.label()
            )
        };

        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.72))
            .on_mouse_down(MouseButton::Left, |_, _, _| {})
            .child(
                div()
                    .w(px(312.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(11.0))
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
                                    .border_color(theme::warning().alpha(0.30))
                                    .bg(theme::warning_soft())
                                    .child(ui::icon("icons/power.svg", 15.0, theme::warning())),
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
                                            .child("Quit while connected?"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(theme::muted())
                                            .child("The tunnel is still active"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .text_color(theme::muted())
                            .child(body),
                    )
                    .when_some(self.quit_error.clone(), |this, error| {
                        this.child(
                            div()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(theme::error().alpha(0.30))
                                .bg(theme::error_soft())
                                .p(px(8.0))
                                .text_size(px(9.5))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .id("quit-disconnect")
                            .h(px(38.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(if pending {
                                theme::surface_raised()
                            } else {
                                theme::accent()
                            })
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if pending {
                                theme::muted().alpha(0.65)
                            } else {
                                theme::white()
                            })
                            .when(!pending, |this| {
                                this.cursor_pointer()
                                    .hover(|this| this.bg(theme::accent_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.begin_disconnect_and_quit(cx);
                                    }))
                            })
                            .child(if pending {
                                "Disconnecting…"
                            } else {
                                "Disconnect and quit"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("quit-anyway")
                                    .flex_1()
                                    .h(px(34.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::warning())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::warning_soft()))
                                    .on_click(cx.listener(|this, _, _, cx| this.quit_anyway(cx)))
                                    .child("Quit anyway"),
                            )
                            .child(
                                div()
                                    .id("quit-stay")
                                    .flex_1()
                                    .h(px(34.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::surface_raised())
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::border().alpha(0.55)))
                                    .on_click(cx.listener(|this, _, _, cx| this.stay(cx)))
                                    .child("Stay"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Disconnect waits for the tunnel to stop"),
                    ),
            )
    }
}
