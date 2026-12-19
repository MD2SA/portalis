use gpui::AnyElement;

use super::*;

impl SettingsView {
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let mut groups: Vec<AnyElement> = Vec::new();
        for group in &SIDEBAR_GROUPS {
            let label = group.label.to_string();
            let mut items: Vec<AnyElement> = Vec::new();
            for &section in group.sections {
                let active = section == self.section;
                let listener = cx.listener(move |this, _, _, cx| {
                    this.show_section(section, cx);
                });
                items.push(
                    div()
                        .id(section.id())
                        .relative()
                        .h(px(34.0))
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
                                .min_w(px(0.0))
                                .truncate()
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
                                    .top(px(7.0))
                                    .h(px(20.0))
                                    .w(px(2.0))
                                    .rounded_full()
                                    .bg(theme::accent()),
                            )
                        })
                        .on_click(listener)
                        .into_any_element(),
                );
            }
            let mut block = div().flex().flex_col().gap(px(2.0));
            if label.is_empty() {
                block = block.pt(px(14.0));
            } else {
                block = block.child(
                    div()
                        .mt(px(14.0))
                        .mb(px(4.0))
                        .px(px(8.0))
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(9.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::muted())
                        .child(label),
                );
            }
            groups.push(block.children(items).into_any_element());
        }

        div()
            .w(px(236.0))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(14.0))
            .pt(px(18.0))
            .pb(px(14.0))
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
                    .mt(px(18.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(div().flex().flex_col().children(groups))
            .child(div().flex_1())
            .child(div().mx(px(6.0)).h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .mt(px(12.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(format!("portalis {}", portalis_vpn::VERSION)),
            )
    }

    pub(super) fn header(&self, cx: &mut Context<Self>) -> Div {
        if let Some(name) = self.detail.as_ref() {
            return self.server_header(name.clone(), cx);
        }
        div()
            .flex_none()
            .px(px(40.0))
            .pt(px(24.0))
            .pb(px(16.0))
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .w_full()
                    .max_w(px(760.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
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
    }

    fn server_header(&self, name: String, cx: &mut Context<Self>) -> Div {
        let active = {
            let store = self.store.read(cx);
            !store.is_no_profile() && store.config().active == name
        };
        let activate_name = name.clone();
        let rename_name = name.clone();
        let delete_name = name.clone();

        div()
            .flex_none()
            .px(px(40.0))
            .pt(px(18.0))
            .pb(px(14.0))
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .w_full()
                    .max_w(px(760.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .id("server-detail-back")
                                    .h(px(26.0))
                                    .px(px(6.0))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.0))
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::muted())
                                    .cursor_pointer()
                                    .hover(|this| {
                                        this.bg(theme::surface()).text_color(theme::text())
                                    })
                                    .child("‹ Servers")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.request_navigation(Navigation::List, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(Self::header_action(
                                        "server-detail-rename",
                                        "Rename",
                                        false,
                                        cx,
                                        move |this, window, cx| {
                                            let servers = this.servers.clone();
                                            let name = rename_name.clone();
                                            servers.update(cx, |servers, cx| {
                                                servers.open_rename(&name, window, cx);
                                            });
                                        },
                                    ))
                                    .child(Self::header_action(
                                        "server-detail-delete",
                                        "Delete",
                                        true,
                                        cx,
                                        move |this, window, cx| {
                                            let servers = this.servers.clone();
                                            let name = delete_name.clone();
                                            servers.update(cx, |servers, cx| {
                                                servers.open_delete(&name, window, cx);
                                            });
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(22.0))
                                    .line_height(px(28.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(name),
                            )
                            .when(active, |this| this.child(active_badge()))
                            .when(!active, |this| {
                                this.child(
                                    div()
                                        .id("server-detail-activate")
                                        .h(px(28.0))
                                        .flex_none()
                                        .px(px(10.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(7.0))
                                        .border_1()
                                        .border_color(theme::accent_line())
                                        .bg(theme::accent_soft())
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::accent())
                                        .cursor_pointer()
                                        .hover(|this| this.bg(theme::accent().alpha(0.18)))
                                        .child("Use this server")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let servers = this.servers.clone();
                                            let name = activate_name.clone();
                                            servers.update(cx, |servers, cx| {
                                                servers.activate(&name, cx);
                                            });
                                            this.feedback = None;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
    }

    fn header_action(
        id: &'static str,
        label: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .h(px(26.0))
            .px(px(8.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                action(this, window, cx);
            }));

        if danger {
            button = button.hover(|this| this.bg(theme::error_soft()).text_color(theme::error()));
        } else {
            button =
                button.hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()));
        }
        button
    }

    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(action) = self.pending.clone() {
            return Some(self.confirm_footer(action, cx));
        }
        if self.detail.is_none() || !self.is_dirty() {
            return None;
        }

        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(self.discard_button(cx))
            .child(self.save_button(cx));

        Some(
            div()
                .flex_none()
                .h(px(62.0))
                .px(px(40.0))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme::divider())
                .bg(theme::bg())
                .child(
                    div()
                        .w_full()
                        .max_w(px(760.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(24.0))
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
                                        .text_size(px(11.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::warning())
                                        .whitespace_nowrap()
                                        .child("Unsaved changes"),
                                ),
                        )
                        .child(actions),
                ),
        )
    }

    fn confirm_footer(&self, action: PendingAction, cx: &mut Context<Self>) -> Div {
        let message = match action {
            PendingAction::Close => {
                "Unsaved connection changes. Save or discard them before closing Settings."
            }
            PendingAction::Reload => {
                "Unsaved connection changes. Save or discard them before discarding the draft."
            }
            PendingAction::Navigate(_) => {
                "Unsaved connection changes. Save or discard them before leaving this server."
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
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .w_full()
                    .max_w(px(760.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.0))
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
                                    .text_size(px(10.5))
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
                    ),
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

    fn discard_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-discard-draft")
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
            .child("Discard")
            .on_click(cx.listener(|this, _, _, cx| this.request_reload(cx)))
    }
}

fn active_badge() -> Div {
    div()
        .h(px(20.0))
        .px(px(7.0))
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme::success().alpha(0.35))
        .bg(theme::success_soft())
        .text_size(px(9.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::success())
        .child("Active")
}
