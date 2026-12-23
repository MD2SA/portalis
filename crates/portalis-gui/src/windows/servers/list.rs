use super::*;

impl ServersView {
    pub(super) fn add_button(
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
            .a11y_button("Add server", true)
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

    pub(crate) fn notice_banner(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let notice = self.notice.as_ref()?;
        let tone = notice.tone.color();
        let live = match notice.tone {
            NoticeTone::Error => accesskit::Live::Assertive,
            NoticeTone::Success | NoticeTone::Info => accesskit::Live::Polite,
        };
        let role = match notice.tone {
            NoticeTone::Error => Role::Alert,
            NoticeTone::Success | NoticeTone::Info => Role::Status,
        };
        Some(
            div()
                .id("servers-notice")
                .role(role)
                .aria_label(notice.text.clone())
                .a11y_live(live)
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
                .child(ui::close_button(
                    "servers-notice-close",
                    cx,
                    |this, window, cx| {
                        this.clear_notice(cx);
                        this.focus_settings_root(window, cx);
                    },
                )),
        )
    }

    pub(super) fn row(
        &self,
        entry: ServerEntry,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let detail_name = entry.name.clone();
        let settings = self.settings.clone();
        let active = entry.active;
        let address = match (entry.portal.as_deref(), entry.gateway.as_deref()) {
            (Some(portal), Some(gateway)) => format!("{portal} · {gateway}"),
            (Some(portal), None) => portal.to_string(),
            (None, Some(gateway)) => gateway.to_string(),
            (None, None) => "No portal".to_string(),
        };
        let has_address = entry.portal.is_some() || entry.gateway.is_some();
        let label = server_row_label(&entry, &address);

        div()
            .id(("server-row", index))
            .a11y_option(Role::ListItem, label, active, true)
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
            .on_click(cx.listener(move |_, _, window, cx| {
                let name = detail_name.clone();
                let _ = settings.update(cx, |settings, cx| {
                    settings.open_server_detail(name, window, cx);
                });
            }))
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
                            .min_w(px(0.0))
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
                            .text_color(if has_address {
                                theme::muted()
                            } else {
                                theme::muted().alpha(0.65)
                            })
                            .child(ui::icon(
                                ui::mode_icon(entry.mode),
                                11.0,
                                theme::muted().alpha(0.8),
                            ))
                            .child(div().truncate().child(address)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(5.0))
                            .child(mode_pill(entry.mode))
                            .child(backend_pill(&entry.backend)),
                    )
                    .child(ui::icon("icons/chevron-right.svg", 14.0, theme::muted())),
            )
    }

    pub(super) fn empty_state(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(9.0))
            .px(px(46.0))
            .py(px(28.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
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
                         saved to the Portalis config file.",
                    ),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .child(self.add_button("servers-empty-add", connected, cx)),
            )
    }

    pub(super) fn status_line(&self, connected: bool) -> Div {
        let tone = if connected {
            theme::success()
        } else {
            theme::muted()
        };

        div()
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
        .child(ui::icon(ui::mode_icon(mode), 10.0, theme::muted()))
        .child(ui::mode_label(mode))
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

pub(super) fn server_row_label(entry: &ServerEntry, address: &str) -> String {
    let active = if entry.active { "Active. " } else { "" };
    format!(
        "{active}{}. {} mode. {address}. Backend {}. Open to edit.",
        entry.name,
        ui::mode_label(entry.mode),
        entry.backend
    )
}
