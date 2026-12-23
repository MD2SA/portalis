use super::*;

impl HomeView {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(HEADER_HEIGHT))
            // Match the right-hand 60px group so the title stays centred.
            .child(
                div()
                    .w(px(60.0))
                    .flex()
                    .items_center()
                    .child(ui::icon_button(
                        "home-settings",
                        "icons/settings.svg",
                        "Open Settings",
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
                        .a11y_link("Open the Portalis GitHub repository")
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child(ui::icon("icons/star.svg", 15.0, theme::muted().alpha(0.6)))
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.open_url(GITHUB_REPO_URL);
                        })),
                ),
            )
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
            .gap(px(4.0))
            .child(
                div()
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.mode_pill(mode, editing, cx)),
            )
            .child(self.address_card(mode, editing, window, cx))
            .when(
                choose_organisation_visible(
                    self.state(),
                    self.snapshot.has_child,
                    self.address.value(),
                ),
                |this| {
                    this.child(
                        div()
                            .id("home-choose-organisation")
                            .h(px(14.0))
                            .flex()
                            .items_center()
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::accent())
                            .cursor_pointer()
                            .a11y_link("Choose your organisation")
                            .hover(|this| this.text_color(theme::accent_hover()))
                            .child("Choose your organisation")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_overlays();
                                crate::open_settings_servers_add(cx, this.store.clone());
                                cx.notify();
                            })),
                    )
                },
            )
            .when_some(self.address.error.clone(), |this, error| {
                this.child(
                    div()
                        .id("home-address-error")
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .a11y_live(accesskit::Live::Assertive)
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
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
            .rounded(px(9.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_raised())
            .child(
                div()
                    .h(px(38.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .w(px(56.0))
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child("Gateway"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.live_gateway()),
                    ),
            )
            .child(
                div()
                    .h(px(38.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w(px(56.0))
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child("Server"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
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

        div().mt(px(8.0)).w_full().child(
            div()
                .id("home-primary")
                .h(px(38.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .rounded(px(9.0))
                .border_1()
                .border_color(border_color)
                .bg(background)
                .text_size(px(12.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(text_color)
                .a11y_button(action.label, action.enabled)
                .when(action.enabled, |this| {
                    this.cursor_pointer()
                        .hover(move |this| this.bg(hover_background))
                        .on_click(cx.listener(Self::on_primary_click))
                })
                .child(ui::icon(glyph, 13.0, text_color))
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
            .a11y_role_label(Role::Button, "Close dialog")
            .on_click(cx.listener(|this, _, window, cx| {
                if this.profile_popover_open {
                    this.close_profile_popover(window, cx);
                } else if this.details_open {
                    this.close_details(window, cx);
                } else {
                    this.close_overlays();
                    cx.notify();
                }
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
            .min_h(px(0.0))
            .w_full()
            .items_center()
            .pt(px(BODY_PADDING_TOP))
            .when_some(self.update_notice(cx), |this, notice| this.child(notice))
            .child(
                follow_focus(div(), &self.backend_scroll)
                    .id("home-backend-scroll")
                    .track_scroll(&self.backend_scroll)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .overflow_y_scroll()
                    .scrollbar_width(px(5.0))
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(card),
                    ),
            )
            .child(self.footer(cx).mt(px(FOOTER_GAP)))
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if !self.snapshot.installed {
            return self.no_backend_body(cx);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .items_center()
            .pt(px(BODY_PADDING_TOP))
            .when_some(self.update_notice(cx), |this, notice| this.child(notice))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .items_center()
                    .child(self.status_orb(cx))
                    .child(self.state_title())
                    .when(details_button_visible(self.state()), |this| {
                        this.child(self.details_button(cx))
                    })
                    .child(div().flex_1())
                    .child(self.server_block(window, cx))
                    .child(self.primary_button(cx)),
            )
            .child(self.footer(cx).mt(px(FOOTER_GAP)))
    }
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let window_width: f32 = viewport.width.into();
        let window_height: f32 = viewport.height.into();
        let content_left = content_left(window_width);
        let modal_width = modal_width(window_width);
        let modal_max_height = modal_max_height(window_height);
        let details_width = details_width(window_width);
        let details_height = details_height(window_height);
        let popover_width = profile_popover_width();

        let overlays_open = self.details_open || self.profile_popover_open;
        let sudo_open = self.events.prompt.is_some();
        let sudo_modal = self.sudo_modal(window, modal_width, modal_max_height, cx);
        let notification = self.notification(cx, notification_top(window_height), content_left);
        let quit_open = self.quit_prompt;

        div()
            .id("home-root")
            .role(Role::Application)
            .aria_label("Portalis")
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
                    .relative()
                    .size_full()
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb(px(ROOT_PADDING_Y))
                    .child(
                        div()
                            .relative()
                            .w(px(CONTENT_WIDTH))
                            .h(px(CONTENT_HEIGHT))
                            .flex()
                            .flex_col()
                            .child(self.header(cx))
                            .child(self.body(window, cx)),
                    ),
            )
            .when_some(notification, |this, notification| this.child(notification))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.profile_popover_open, |this| {
                this.child(self.profile_popover(content_left, popover_width, cx))
            })
            .when(self.details_open, |this| {
                this.child(self.details_sheet(details_width, details_height, cx))
            })
            .when(self.mode_modal_open, |this| {
                this.child(self.mode_modal(modal_width, modal_max_height, cx))
            })
            .when(sudo_open, |this| this.child(sudo_modal))
            .when(quit_open, |this| {
                this.child(self.quit_modal(modal_width, modal_max_height, cx))
            })
    }
}
