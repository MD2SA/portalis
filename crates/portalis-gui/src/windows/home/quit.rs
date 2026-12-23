use super::*;

impl HomeView {
    fn block_quit_for_update(&mut self, cx: &mut Context<Self>) -> bool {
        if !crate::desktop::block_quit_for_update(cx) {
            return false;
        }
        self.quit_prompt = false;
        cx.notify();
        true
    }

    pub(super) fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.close_overlays();
        if self.block_quit_for_update(cx) {
            return;
        }
        if quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.quit_prompt = true;
            self.quit_focus_pending = true;
            cx.notify();
            return;
        }
        cx.quit();
    }

    pub(crate) fn allow_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if crate::desktop::keep_in_tray(cx) {
            // Keep-in-tray: closing only hides the window.
            return true;
        }
        if self.block_quit_for_update(cx) {
            return false;
        }
        if self.quit_prompt {
            // A second close request must not reset an open quit prompt.
            return false;
        }
        if quit_needs_confirmation(self.state(), self.snapshot.has_child) {
            self.close_overlays();
            self.quit_prompt = true;
            self.quit_return_focus = window.focused(cx);
            window.focus(&self.quit_stay_focus, cx);
            self.quit_focus_pending = false;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn confirm_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_prompt = false;
        if self.block_quit_for_update(cx) {
            return;
        }
        self.stop_on_quit.stop();
        cx.quit();
    }

    pub(super) fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quit_prompt = false;
        self.quit_focus_pending = false;
        let return_focus = self.quit_return_focus.take();
        a11y::restore_focus(return_focus, &self.root_focus, window, cx);
        cx.notify();
    }

    // Sibling overlay so it wins over the sudo prompt.
    pub(super) fn quit_modal(&self, width: f32, max_height: f32, cx: &mut Context<Self>) -> Div {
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
                    .id("quit-modal-card")
                    .track_focus(&self.quit_focus)
                    .tab_group()
                    .role(Role::AlertDialog)
                    .aria_label("Quit while connected?")
                    .w(px(width))
                    .max_h(px(max_height))
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(9.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(ui::modal_shadow())
                    .child(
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
                                    .border_color(theme::warning().alpha(0.30))
                                    .bg(theme::warning_soft())
                                    .child(ui::icon("icons/power.svg", 14.0, theme::warning())),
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
                            .line_height(px(14.0))
                            .text_color(theme::muted())
                            .child("Quitting disconnects the VPN."),
                    )
                    .child(
                        div()
                            .id("quit-confirm")
                            .h(px(34.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(theme::accent())
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .cursor_pointer()
                            .a11y_button("Quit", true)
                            .hover(|this| this.bg(theme::accent_hover()))
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_quit(cx)))
                            .child("Quit"),
                    )
                    .child(
                        div()
                            .id("quit-stay")
                            .h(px(30.0))
                            .w_full()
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
                            .track_focus(&self.quit_stay_focus)
                            .a11y_button("Stay", true)
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::border().alpha(0.55)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.stay(window, cx);
                            }))
                            .child("Stay"),
                    ),
            )
    }
}
