use super::*;

impl SettingsView {
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let access = self.section.access();
        div()
            .w(px(236.0))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(14.0))
            .pt(px(20.0))
            .pb(px(16.0))
            .border_r_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(6.0))
                    .child(
                        div()
                            .size(px(34.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.0))
                            .border_1()
                            .border_color(theme::accent_line())
                            .bg(theme::accent_soft())
                            .child(ui::icon("icons/shield-check.svg", 18.0, theme::accent())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("portalis"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child("Settings"),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(px(20.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .mb(px(6.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child("PREFERENCES"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(Section::ALL.into_iter().map(|section| {
                        let active = section == self.section;
                        div()
                            .id(section.id())
                            .relative()
                            .h(px(36.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if active {
                                theme::border()
                            } else {
                                theme::transparent()
                            })
                            .bg(if active {
                                theme::surface_raised()
                            } else {
                                theme::transparent()
                            })
                            .cursor_pointer()
                            .when(!active, |this| this.hover(|this| this.bg(theme::surface())))
                            .child(ui::icon(
                                section.icon(),
                                15.0,
                                if active {
                                    theme::accent()
                                } else {
                                    theme::muted()
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.0))
                                    .font_weight(if active {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        theme::text()
                                    } else {
                                        theme::muted()
                                    })
                                    .child(section.label()),
                            )
                            .when(active, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(8.0))
                                        .h(px(20.0))
                                        .w(px(2.0))
                                        .rounded_full()
                                        .bg(theme::accent()),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.section = section;
                                this.pending = None;
                                this.feedback = None;
                                this.field_error = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    })),
            )
            .child(div().flex_1())
            .child(div().mx(px(6.0)).h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .mt(px(12.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(ui::dot(5.0, access.tone()))
                    .child(access.sidebar_label()),
            )
            .child(
                div()
                    .mt(px(7.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(format!("portalis {} · MIT", portalis_vpn::VERSION)),
            )
    }

    fn status_badge(&self) -> Div {
        match self.section {
            Section::Connection | Section::Hip | Section::Authentication | Section::Tls => div()
                .mt(px(5.0))
                .h(px(25.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(theme::accent_line())
                .bg(theme::accent_soft())
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::accent())
                .child(ui::icon(
                    "icons/sliders-horizontal.svg",
                    11.0,
                    theme::accent(),
                ))
                .child("Editable config"),
            Section::About => div()
                .mt(px(5.0))
                .h(px(25.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(theme::success().alpha(0.28))
                .bg(theme::success_soft())
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::success())
                .child(ui::icon("icons/check.svg", 11.0, theme::success()))
                .child("MIT licensed"),
            Section::General | Section::License => div()
                .mt(px(5.0))
                .h(px(25.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(theme::border())
                .bg(theme::surface())
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(ui::icon("icons/info.svg", 11.0, theme::muted()))
                .child("Read-only"),
        }
    }

    pub(super) fn header(&self) -> Div {
        div()
            .flex_none()
            .px(px(40.0))
            .pt(px(26.0))
            .pb(px(18.0))
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(22.0))
                            .line_height(px(28.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(self.section.label()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(self.section.subtitle()),
                    ),
            )
            .child(div().flex_none().child(self.status_badge()))
    }

    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Div {
        if let Some(action) = self.pending {
            return self.confirm_footer(action, cx);
        }

        let (tone, message) = self.footer_status(cx);
        let mut actions = div().flex().flex_none().items_center().gap(px(8.0));

        let editable = self.section.access() == SectionAccess::Editable;
        if editable {
            actions = actions
                .child(self.reload_button(cx))
                .child(self.save_button(cx));
        }
        actions = actions.child(self.back_button(!editable, cx));

        div()
            .flex_none()
            .h(px(62.0))
            .px(px(40.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::dot(5.0, tone))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .line_clamp(2)
                            .text_color(tone)
                            .child(message),
                    ),
            )
            .child(actions)
    }

    fn confirm_footer(&self, action: PendingAction, cx: &mut Context<Self>) -> Div {
        let message = match action {
            PendingAction::Close => {
                "Unsaved connection changes. Save or discard them before closing Settings."
            }
            PendingAction::Reload => {
                "Unsaved connection changes. Save or discard them before reloading from disk."
            }
        };

        let stay = self
            .confirm_button("settings-stay", "Stay", ConfirmChoice::Stay, cx)
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_color(theme::text())
            .hover(|this| this.bg(theme::surface_raised()));

        let discard = self
            .confirm_button("settings-discard", "Discard", ConfirmChoice::Discard, cx)
            .border_1()
            .border_color(theme::error().alpha(0.55))
            .bg(theme::error_soft())
            .text_color(theme::error())
            .hover(|this| this.bg(theme::error().alpha(0.16)));

        let save = self
            .confirm_button(
                "settings-save-confirm",
                "Save changes",
                ConfirmChoice::Save,
                cx,
            )
            .border_1()
            .border_color(theme::accent())
            .bg(theme::accent())
            .text_color(theme::white())
            .hover(|this| this.bg(theme::accent_hover()));

        div()
            .flex_none()
            .h(px(62.0))
            .px(px(40.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::dot(5.0, theme::warning()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .line_clamp(2)
                            .text_color(theme::warning())
                            .child(message),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .child(stay)
                    .child(discard)
                    .child(save),
            )
    }

    fn confirm_button(
        &self,
        id: &'static str,
        label: &'static str,
        choice: ConfirmChoice,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(28.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.resolve_confirmation(choice, window, cx);
            }))
    }

    fn footer_status(&self, cx: &Context<Self>) -> (Hsla, String) {
        if let Some(feedback) = &self.feedback {
            return (feedback.tone(), feedback.message.clone());
        }

        if self.section.access() == SectionAccess::Editable {
            if self.is_stale(cx) {
                return (
                    theme::error(),
                    "Config changed in another window · Reload before saving".to_string(),
                );
            }
            if self.is_dirty() {
                return (
                    theme::warning(),
                    "Unsaved changes · Save to write them or Reload to discard".to_string(),
                );
            }

            let store = self.store.read(cx);
            if let Some(notice) = store.notice() {
                return (theme::warning(), format!("Loaded with a warning: {notice}"));
            }
            let message = if store.is_no_profile() {
                "No saved profile active; fields save to the ad-hoc connection"
            } else {
                "Profile fields save to the portalis config file"
            };
            return (theme::muted(), message.to_string());
        }

        (
            theme::muted(),
            self.section.access().footer_message().to_string(),
        )
    }

    fn save_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-save")
            .h(px(32.0))
            .px(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .bg(theme::accent())
            .text_size(px(11.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::white())
            .cursor_pointer()
            .shadow(vec![BoxShadow::new(
                px(0.0),
                px(4.0),
                theme::accent().alpha(0.22),
            )
            .blur_radius(px(14.0))])
            .hover(|this| this.bg(theme::accent_hover()))
            .child("Save changes")
            .on_click(cx.listener(|this, _, window, cx| {
                this.save(window, cx);
            }))
    }

    fn reload_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-reload")
            .h(px(32.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(10.5))
            .text_color(theme::muted())
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .child(ui::icon("icons/rotate-ccw.svg", 12.0, theme::muted()))
            .child("Reload")
            .on_click(cx.listener(|this, _, _, cx| this.request_reload(cx)))
    }

    fn back_button(&self, primary: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-close")
            .h(px(32.0))
            .px(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .text_size(px(11.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .cursor_pointer()
            .when(primary, |this| {
                this.border_color(theme::transparent())
                    .bg(theme::accent())
                    .text_color(theme::white())
                    .shadow(vec![BoxShadow::new(
                        px(0.0),
                        px(4.0),
                        theme::accent().alpha(0.22),
                    )
                    .blur_radius(px(14.0))])
                    .hover(|this| this.bg(theme::accent_hover()))
            })
            .when(!primary, |this| {
                this.border_color(theme::border())
                    .bg(theme::surface())
                    .text_color(theme::text())
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .child("Back to Home")
            .on_click(cx.listener(|this, _, window, cx| {
                this.request_close(window, cx);
            }))
    }
}
