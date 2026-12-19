use super::*;

impl HomeView {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            // Match the right-hand 60px group so the title stays centred.
            .child(
                div()
                    .w(px(60.0))
                    .flex()
                    .items_center()
                    .child(ui::icon_button(
                        "home-settings",
                        "icons/settings.svg",
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.close_overlays();
                            crate::open_settings(cx, this.store.clone());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("portalis"),
            )
            .child(
                div().w(px(60.0)).flex().items_center().justify_end().child(
                    div()
                        .id("home-star-github")
                        .size(px(30.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child(ui::icon("icons/star.svg", 15.0, theme::muted().alpha(0.6)))
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.open_url(GITHUB_REPO_URL);
                        })),
                ),
            )
    }

    fn status_orb(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.state();
        let action = self.primary_action();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let ring = if neutral {
            theme::border()
        } else {
            tone.alpha(0.32)
        };
        let hover_ring = if neutral {
            theme::accent_line()
        } else {
            tone.alpha(0.55)
        };
        let middle_ring = if neutral {
            theme::surface_raised()
        } else {
            tone.alpha(0.20)
        };
        let core_bg = if neutral {
            theme::bg()
        } else {
            tone.alpha(0.09)
        };
        let glow = if neutral {
            theme::shadow_soft()
        } else {
            tone.alpha(0.16)
        };

        div()
            .id("home-orb")
            .relative()
            .size(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(ring)
            .bg(if neutral {
                theme::bg()
            } else {
                tone.alpha(0.04)
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(10.0), glow).blur_radius(px(26.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
            .when(action.enabled, |this| {
                this.cursor_pointer()
                    .hover(move |this| this.border_color(hover_ring))
                    .on_click(cx.listener(Self::on_primary_click))
            })
            .child(
                div()
                    .size(px(110.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(middle_ring)
                    .bg(if neutral {
                        theme::surface()
                    } else {
                        tone.alpha(0.06)
                    })
                    .child(
                        div()
                            .size(px(78.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(ring)
                            .bg(core_bg)
                            .child(ui::icon("icons/power.svg", 27.0, tone)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(64.0))
                    .top(px(8.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral { theme::accent() } else { tone }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(25.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(103.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
    }

    fn state_title(&self) -> Div {
        let state = self.state();
        let color = if state.is_busy()
            || matches!(
                state,
                VpnState::Connected | VpnState::Error | VpnState::NoBackend
            ) {
            state_tone(state)
        } else {
            theme::text()
        };
        let vpn_password_prompt = self
            .events
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);

        div()
            .mt(px(14.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(state_title_label_for(
                state,
                self.snapshot.auth_cancelling,
                vpn_password_prompt,
            ))
    }

    fn details_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-details")
            .mt(px(4.0))
            .h(px(22.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .on_click(cx.listener(|this, _, _, cx| this.open_details(cx)))
            .child(ui::icon("icons/activity.svg", 11.0, theme::muted()))
            .child("Details")
    }

    fn server_block(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if self.state() == VpnState::Connected {
            return self.connected_server_card();
        }

        let editing = self.editing_enabled();
        let mode = self.store.read(cx).connection().mode;

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.mode_pill(mode, editing, cx)),
            )
            .child(self.address_card(mode, editing, window, cx))
            .when_some(self.address.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .line_height(px(13.0))
                        .text_color(theme::error())
                        .child(error),
                )
            })
    }

    fn connected_server_card(&self) -> Div {
        div()
            .w_full()
            .overflow_hidden()
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .child(
                div()
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .w(px(64.0))
                            .text_size(px(11.0))
                            .text_color(theme::muted())
                            .child("Gateway"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.live_gateway()),
                    ),
            )
            .child(
                div()
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(64.0))
                            .text_size(px(11.0))
                            .text_color(theme::muted())
                            .child("Server"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .child(server_label_for(&self.snapshot)),
                    ),
            )
    }

    pub(super) fn gateway_label(&self) -> String {
        gateway_label_for(&self.snapshot)
    }

    fn live_gateway(&self) -> String {
        if self.snapshot.details.gateway.trim().is_empty() {
            self.gateway_label()
        } else {
            self.snapshot.details.gateway.clone()
        }
    }

    pub(super) fn portal_display(&self) -> String {
        display_or(&self.snapshot.portal, "Not configured")
    }

    pub(super) fn profile_display(&self) -> String {
        display_or(&self.snapshot.active_profile, "No profile")
    }

    pub(super) fn backend_summary(&self) -> String {
        format!(
            "{} · {}",
            self.snapshot.backend_label,
            self.snapshot.preference.label()
        )
    }

    pub(super) fn compact_backend_label(&self) -> &str {
        compact_backend_label_for(self.snapshot.installed, self.snapshot.backend_label)
    }

    fn primary_button(&self, cx: &mut Context<Self>) -> Div {
        let action = self.primary_action();
        let glyph = if matches!(action.command, Some(PrimaryCommand::CancelAuth))
            || (self.state() == VpnState::WaitingBrowser && self.snapshot.auth_cancelling)
        {
            "icons/x.svg"
        } else {
            "icons/power.svg"
        };
        let accent = action.enabled && matches!(action.command, Some(PrimaryCommand::Connect));
        let text_color = if !action.enabled {
            theme::muted().alpha(0.65)
        } else if accent {
            theme::white()
        } else {
            theme::text()
        };
        let background = if !action.enabled {
            theme::surface_raised()
        } else if accent {
            theme::accent()
        } else {
            theme::surface_raised()
        };
        let border_color = if !action.enabled {
            theme::border().alpha(0.6)
        } else if accent {
            theme::accent()
        } else {
            theme::border()
        };
        let hover_background = if accent {
            theme::accent_hover()
        } else {
            theme::border().alpha(0.55)
        };

        div().mt(px(10.0)).w_full().child(
            div()
                .id("home-primary")
                .h(px(44.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(border_color)
                .bg(background)
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(text_color)
                .when(action.enabled, |this| {
                    this.cursor_pointer()
                        .hover(move |this| this.bg(hover_background))
                        .on_click(cx.listener(Self::on_primary_click))
                })
                .child(ui::icon(glyph, 15.0, text_color))
                .child(action.label),
        )
    }

    fn overlay(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-dismiss")
            .absolute()
            .inset_0()
            .occlude()
            .bg(theme::bg().alpha(0.22))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_overlays();
                cx.notify();
            }))
    }

    fn copy_backend_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = crate::components::backend_help::install_guide().command else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
        self.backend_command_copied = true;
        cx.notify();
    }

    fn no_backend_body(&self, cx: &mut Context<Self>) -> Div {
        let guide = crate::components::backend_help::install_guide();
        let card = crate::components::backend_help::missing_card(
            "home-backend",
            guide,
            self.backend_command_copied,
            cx,
            |this, _, cx| this.copy_backend_command(cx),
            |this, _, cx| this.check_backend_again(cx),
        );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .items_center()
            .pt(px(14.0))
            .when_some(self.update_notice(cx), |this, notice| this.child(notice))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(card),
            )
            .child(self.footer(cx).mt(px(5.0)))
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if !self.snapshot.installed {
            return self.no_backend_body(cx);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(14.0))
            .child(self.status_orb(cx))
            .child(self.state_title())
            .when(details_button_visible(self.state()), |this| {
                this.child(self.details_button(cx))
            })
            .when_some(self.update_notice(cx), |this, notice| this.child(notice))
            .child(div().flex_1())
            .child(self.server_block(window, cx))
            .child(self.primary_button(cx))
            .child(self.footer(cx).mt(px(5.0)))
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlays_open = self.details_open || self.profile_popover_open;
        let sudo_open = self.events.prompt.is_some();
        let sudo_modal = self.sudo_modal(window, cx);
        let notification = self.notification(cx);
        let quit_open = self.quit_prompt;

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_home_key))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .px(px(20.0))
                    .pt(px(14.0))
                    .pb(px(14.0))
                    .child(self.header(cx))
                    .child(self.body(window, cx)),
            )
            .when_some(notification, |this, notification| this.child(notification))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.profile_popover_open, |this| {
                this.child(self.profile_popover(cx))
            })
            .when(self.details_open, |this| this.child(self.details_sheet(cx)))
            .when(self.mode_modal_open, |this| this.child(self.mode_modal(cx)))
            .when(sudo_open, |this| this.child(sudo_modal))
            .when(quit_open, |this| this.child(self.quit_modal(cx)))
    }
}
