use super::*;

pub(super) const GITHUB_REPO_URL: &str = "https://github.com/MD2SA/portalis";

impl HomeView {
    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Div {
        let editing = self.editing_enabled();
        let open = self.profile_popover_open;
        let profile_text_color = if !editing {
            theme::muted().alpha(0.5)
        } else if open {
            theme::text()
        } else {
            theme::muted()
        };
        let profile_icon_color = if !editing {
            theme::muted().alpha(0.45)
        } else if open {
            theme::text()
        } else {
            theme::muted()
        };
        let backend_color = if self.snapshot.installed {
            theme::muted()
        } else {
            theme::warning()
        };

        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .h(px(22.0))
            .child(
                div()
                    .id("home-profile-pill")
                    .h(px(22.0))
                    .px(px(6.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .rounded(px(6.0))
                    .when(open && editing, |this| this.bg(theme::surface_raised()))
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(profile_text_color)
                    .when(editing, |this| {
                        this.cursor_pointer()
                            .hover(|this| {
                                this.bg(theme::surface_raised()).text_color(theme::text())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_profile_popover(window, cx);
                            }))
                    })
                    .child(ui::icon("icons/server.svg", 11.0, profile_icon_color))
                    .child(
                        div()
                            .max_w(px(120.0))
                            .truncate()
                            .child(self.profile_display()),
                    )
                    .child(ui::icon("icons/chevron-down.svg", 10.0, profile_icon_color)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(10.0))
                    .child(ui::dot(
                        4.0,
                        if self.snapshot.installed {
                            theme::success()
                        } else {
                            theme::warning()
                        },
                    ))
                    .child(
                        div()
                            .text_color(backend_color)
                            .child(self.compact_backend_label().to_string()),
                    )
                    .child(div().text_color(theme::muted().alpha(0.6)).child("·"))
                    .child(
                        div()
                            .text_color(theme::muted())
                            .child(format!("v{}", portalis_vpn::VERSION)),
                    ),
            )
    }

    fn menu_row(
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        trailing: Option<&'static str>,
        enabled: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(34.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .rounded(px(7.0))
            .text_size(px(11.5))
            .when(enabled, |this| {
                this.text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .when(!enabled, |this| this.text_color(theme::muted().alpha(0.5)))
            .child(ui::icon(
                glyph,
                14.0,
                if enabled {
                    theme::muted()
                } else {
                    theme::muted().alpha(0.45)
                },
            ))
            .child(div().flex_1().child(label))
            .when_some(trailing, |this, hint| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(theme::muted().alpha(0.65))
                        .child(hint),
                )
            })
    }

    pub(super) fn overflow_menu(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .left(px(20.0))
            .w(px(224.0))
            .p(px(6.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(
                Self::menu_row(
                    "menu-refresh",
                    "icons/rotate-ccw.svg",
                    "Refresh status",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_overlays();
                    this.worker.refresh();
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row(
                    "menu-details",
                    "icons/activity.svg",
                    "Connection details",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_details(cx))),
            )
            .child(
                Self::menu_row("menu-logs", "icons/file-text.svg", "Logs", None, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        crate::open_logs(cx, this.logs.clone());
                        cx.notify();
                    }),
                ),
            )
            .child(
                Self::menu_row("menu-servers", "icons/server.svg", "Servers", None, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        let home = cx.entity();
                        this.close_overlays();
                        crate::open_servers(cx, this.store.clone(), home);
                        cx.notify();
                    }),
                ),
            )
            .child(
                Self::menu_row(
                    "menu-settings",
                    "icons/settings.svg",
                    "Settings",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_overlays();
                    crate::open_settings(cx, this.store.clone());
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row("menu-about", "icons/info.svg", "About portalis", None, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        this.help_open = true;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .my(px(5.0))
                    .mx(px(9.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                Self::menu_row("menu-quit", "icons/x.svg", "Quit", None, true)
                    .on_click(cx.listener(|this, _, _, cx| this.request_quit(cx))),
            )
    }

    pub(super) fn help_card(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .right(px(20.0))
            .w(px(292.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(11.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme::accent_line())
                            .bg(theme::accent_soft())
                            .child(ui::icon("icons/shield-check.svg", 15.0, theme::accent())),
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
                                    .child("portalis"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child(format!("v{} · GPUI shell", portalis_vpn::VERSION)),
                            ),
                    )
                    .child(
                        div()
                            .id("help-close")
                            .size(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::surface_raised()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.help_open = false;
                                cx.notify();
                            }))
                            .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.5))
                    .text_color(theme::muted())
                    .child(
                        "Native GPUI shell. It loads your real portalis config and drives the same gpauth/gpclient backend as the TUI, including the sudo prompt.",
                    ),
            )
            .when_some(self.store.read(cx).notice().map(str::to_string), |this, notice| {
                this.child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::warning().alpha(0.30))
                        .bg(theme::warning_soft())
                        .p(px(9.0))
                        .text_size(px(10.0))
                        .line_height(px(15.0))
                        .text_color(theme::warning())
                        .child(notice),
                )
            })
            .child(div().h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .id("help-project")
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme::accent())
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(|_, _, cx| {
                        cx.open_url(GITHUB_REPO_URL);
                    })
                    .child("Project website")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child("MIT licensed · Not affiliated with Palo Alto Networks"),
            )
    }
}
