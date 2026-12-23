use super::*;

impl HomeView {
    pub(super) fn close_mode_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode_modal_open = false;
        self.mode_modal_error = None;
        let trigger = self.mode_pill_focus.clone();
        self.restore_trigger_focus(&trigger, window, cx);
    }

    fn open_mode_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() || !self.commit_dirty_non_empty_address(window, cx) {
            return;
        }
        self.close_overlays();
        self.mode_modal_open = true;
        let mode = self.store.read(cx).connection().mode;
        let target = match mode {
            ConnectMode::Portal => &self.mode_portal_focus,
            ConnectMode::Gateway => &self.mode_gateway_focus,
        };
        window.focus(target, cx);
        cx.notify();
    }

    fn select_home_mode(&mut self, mode: ConnectMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.read(cx).connection().mode == mode {
            self.mode_modal_open = false;
            self.mode_modal_error = None;
            let trigger = self.mode_pill_focus.clone();
            self.restore_trigger_focus(&trigger, window, cx);
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.set_home_mode(mode);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.sync_address_from_store(cx);
                self.address.error = None;
                self.mode_modal_open = false;
                self.mode_modal_error = None;
                let trigger = self.mode_pill_focus.clone();
                self.restore_trigger_focus(&trigger, window, cx);
            }
            Err(error) => {
                self.mode_modal_error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn mode_pill(
        &self,
        mode: ConnectMode,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text_color = if editing {
            theme::text()
        } else {
            theme::muted().alpha(0.65)
        };
        let icon_color = if editing {
            theme::muted()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id("home-mode-pill")
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if editing {
                theme::border()
            } else {
                theme::border().alpha(0.6)
            })
            .bg(theme::surface())
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(text_color)
            .when(editing, |this| {
                this.track_focus(&self.mode_pill_focus)
                    .a11y_button(format!("Mode: {}", ui::mode_label(mode)), true)
                    .aria_expanded(self.mode_modal_open)
                    .cursor_pointer()
                    .hover(|this| {
                        this.border_color(theme::accent_line())
                            .bg(theme::surface_raised())
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_mode_modal(window, cx);
                    }))
            })
            .when(!editing, |this| {
                this.a11y_role_label(Role::Label, format!("Mode: {}", ui::mode_label(mode)))
            })
            .child(ui::icon(ui::mode_icon(mode), 10.0, icon_color))
            .child(ui::mode_label(mode))
            .child(ui::icon("icons/chevron-down.svg", 9.0, icon_color))
    }

    fn mode_option(
        &self,
        mode: ConnectMode,
        current: ConnectMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_selected = mode == current;
        let id = match mode {
            ConnectMode::Portal => "home-mode-portal",
            ConnectMode::Gateway => "home-mode-gateway",
        };
        let title = match mode {
            ConnectMode::Portal => "Portal Server",
            ConnectMode::Gateway => "Gateway Server",
        };
        let subtitle = match mode {
            ConnectMode::Portal => "Discover gateways automatically",
            ConnectMode::Gateway => "Connect directly to a gateway",
        };
        let glyph_color = if is_selected {
            theme::accent()
        } else {
            theme::muted()
        };
        let title_color = if is_selected {
            theme::accent()
        } else {
            theme::text()
        };

        let handle = match mode {
            ConnectMode::Portal => &self.mode_portal_focus,
            ConnectMode::Gateway => &self.mode_gateway_focus,
        };
        div()
            .id(id)
            .track_focus(handle)
            .a11y_toggle(Role::RadioButton, title, is_selected, true)
            .aria_description(subtitle)
            .w_full()
            .p(px(9.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if is_selected {
                theme::accent_line()
            } else {
                theme::border().alpha(0.55)
            })
            .bg(if is_selected {
                theme::accent_soft()
            } else {
                theme::bg()
            })
            .cursor_pointer()
            .when(!is_selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_home_mode(mode, window, cx);
            }))
            .child(
                div()
                    .size(px(28.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .when(is_selected, |this| this.bg(theme::accent_soft()))
                    .when(!is_selected, |this| this.bg(theme::surface_raised()))
                    .child(ui::icon(ui::mode_icon(mode), 14.0, glyph_color)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .line_height(px(13.0))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .size(px(14.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_selected, |this| {
                        this.child(ui::icon("icons/check.svg", 12.0, theme::accent()))
                    }),
            )
    }

    pub(super) fn mode_modal(
        &self,
        width: f32,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = self.store.read(cx).connection().mode;
        let error = self.mode_modal_error.clone();

        div()
            .id("mode-modal-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_mode_modal(window, cx);
            }))
            .child(
                div()
                    .id("mode-modal-card")
                    .track_focus(&self.mode_modal_focus)
                    .tab_group()
                    .role(Role::Dialog)
                    .aria_label("Connect as")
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
                    .overflow_y_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("Connect as"),
                            )
                            .child(ui::close_button(
                                "mode-modal-close",
                                cx,
                                |this, window, cx| {
                                    this.close_mode_modal(window, cx);
                                },
                            )),
                    )
                    .child(self.mode_option(ConnectMode::Portal, current, cx))
                    .child(self.mode_option(ConnectMode::Gateway, current, cx))
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .id("mode-modal-error")
                                .role(Role::Alert)
                                .aria_label(error.clone())
                                .a11y_live(accesskit::Live::Assertive)
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .line_clamp(3)
                                .child(error),
                        )
                    }),
            )
    }
}
