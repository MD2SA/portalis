use super::*;

impl ServersView {
    pub(super) fn header(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        let count = self.store.read(cx).config().profiles.len();
        let subtitle = match count {
            0 => "No saved server profiles".to_string(),
            1 => "1 saved server profile".to_string(),
            count => format!("{count} saved server profiles"),
        };

        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(38.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .child(ui::icon("icons/server.svg", 19.0, theme::accent())),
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
                            .text_size(px(17.0))
                            .line_height(px(22.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Servers"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(self.add_button("servers-add", connected, cx))
            .child(ui::icon_button(
                "servers-close",
                "icons/x.svg",
                false,
                |_, window, _| window.remove_window(),
            ))
    }

    fn add_button(
        &self,
        id: &'static str,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .h(px(28.0))
            .px(px(10.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .text_size(px(10.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .child("+ Add server")
            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)));

        if connected {
            button = button
                .border_color(theme::border())
                .bg(theme::surface())
                .text_color(theme::muted())
                .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()));
        } else {
            button = button
                .border_color(theme::accent_line())
                .bg(theme::accent_soft())
                .text_color(theme::accent())
                .hover(|this| this.bg(theme::accent().alpha(0.18)));
        }
        button
    }

    pub(super) fn notice_banner(notice: &Notice) -> Div {
        let tone = notice.tone.color();
        div()
            .mt(px(12.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(tone.alpha(0.30))
            .bg(tone.alpha(0.08))
            .text_size(px(10.5))
            .line_height(px(15.0))
            .text_color(tone)
            .child(ui::icon("icons/info.svg", 11.0, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(3)
                    .child(notice.text.clone()),
            )
    }

    pub(super) fn row(
        &self,
        entry: ServerEntry,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let activate_name = entry.name.clone();
        let rename_name = entry.name.clone();
        let delete_name = entry.name.clone();
        let active = entry.active;
        let portal = entry
            .portal
            .clone()
            .unwrap_or_else(|| "No portal".to_string());
        let portal_configured = entry.portal.is_some();

        div()
            .id(("server-row", index))
            .w_full()
            .p(px(13.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(if active {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(if active {
                theme::surface_raised()
            } else {
                theme::surface()
            })
            .cursor_pointer()
            .hover(|this| {
                this.bg(theme::surface_raised())
                    .border_color(theme::accent_line())
            })
            .on_click(cx.listener(move |this, _, _, cx| this.activate(&activate_name, cx)))
            .child(active_marker(active))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(entry.name.clone()),
                            )
                            .when(active, |this| this.child(active_chip())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .min_w(px(0.0))
                            .text_size(px(10.5))
                            .text_color(if portal_configured {
                                theme::muted()
                            } else {
                                theme::muted().alpha(0.65)
                            })
                            .child(ui::icon("icons/globe.svg", 11.0, theme::muted().alpha(0.8)))
                            .child(div().truncate().child(portal)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(5.0))
                    .child(mode_pill(entry.mode))
                    .child(backend_pill(&entry.backend))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(Self::row_action(
                                ("server-rename", index),
                                "Rename",
                                false,
                                cx,
                                move |this, window, cx| {
                                    this.open_rename(&rename_name, window, cx);
                                },
                            ))
                            .child(Self::row_action(
                                ("server-delete", index),
                                "Delete",
                                true,
                                cx,
                                move |this, window, cx| {
                                    this.open_delete(&delete_name, window, cx);
                                },
                            )),
                    ),
            )
    }

    fn row_action(
        id: (&'static str, usize),
        label: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut ServersView, &mut Window, &mut Context<ServersView>) + 'static,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .h(px(20.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .text_size(px(9.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                // The row underneath activates on click; an action must not
                // also switch the active profile.
                cx.stop_propagation();
                action(this, window, cx);
            }));

        button = if danger {
            button.hover(|this| this.bg(theme::error_soft()).text_color(theme::error()))
        } else {
            button.hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
        };
        button
    }

    pub(super) fn empty_state(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(9.0))
            .px(px(46.0))
            .text_center()
            .child(
                div()
                    .size(px(52.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .child(ui::icon("icons/server.svg", 24.0, theme::muted())),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("No saved servers yet."),
            )
            .child(
                div()
                    .max_w(px(330.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(theme::muted())
                    .child(
                        "Add a server profile to save it for later, or connect directly \
                         from Home using No profile. New servers become active and are \
                         saved to the same config file as the TUI.",
                    ),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .child(self.add_button("servers-empty-add", connected, cx)),
            )
    }

    pub(super) fn footer(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        let tone = if connected {
            theme::success()
        } else {
            theme::muted()
        };

        div()
            .mt(px(12.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme::divider())
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(ui::dot(5.0, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(tone)
                    .child(footer_message(connected)),
            )
            .child(
                div()
                    .id("servers-back")
                    .h(px(30.0))
                    .px(px(12.0))
                    .flex_none()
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
                    .hover(|this| this.bg(theme::surface_raised()))
                    .on_click(cx.listener(|_, _, window, _| window.remove_window()))
                    .child("Back to Home"),
            )
    }
}

fn active_marker(active: bool) -> Div {
    let marker = div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full();

    if active {
        marker
            .border_1()
            .border_color(theme::success().alpha(0.45))
            .bg(theme::success_soft())
            .child(ui::icon("icons/check.svg", 12.0, theme::success()))
    } else {
        marker
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .child(ui::dot(5.0, theme::muted().alpha(0.6)))
    }
}

fn active_chip() -> Div {
    div()
        .h(px(18.0))
        .px(px(6.0))
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme::success().alpha(0.35))
        .bg(theme::success_soft())
        .text_size(px(9.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::success())
        .child("Active")
}

fn mode_pill(mode: ConnectMode) -> Div {
    div()
        .h(px(21.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .gap(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .text_size(px(9.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .child(ui::icon(mode_icon(mode), 10.0, theme::muted()))
        .child(mode_label(mode))
}

fn backend_pill(backend: &str) -> Div {
    div()
        .h(px(19.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(px(5.0))
        .text_size(px(9.0))
        .text_color(theme::muted())
        .child(format!("backend · {backend}"))
}
