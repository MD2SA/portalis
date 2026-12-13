//! Production Home window.
//!
//! The visual composition comes from the static prototype. All values now come
//! from the real `gp-tui` config, but the connection state and actions are not
//! wired in this wave: Connect stays a disabled ghost button and the window
//! never claims an active session.

use gpui::prelude::*;
use gpui::{div, px, BoxShadow, Context, Div, Render, Stateful, Window};

use crate::config::ConfigView;
use crate::theme;
use crate::ui;

pub struct HomeView {
    config: ConfigView,
    preview_connected: bool,
    menu_open: bool,
    help_open: bool,
}

impl HomeView {
    pub fn new(config: ConfigView, preview_connected: bool) -> Self {
        Self {
            config,
            preview_connected,
            menu_open: false,
            help_open: false,
        }
    }

    fn close_overlays(&mut self) {
        self.menu_open = false;
        self.help_open = false;
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let help_color = if self.config.notice.is_some() {
            theme::warning()
        } else {
            theme::muted()
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .child(ui::icon_button(
                "home-overflow",
                "icons/ellipsis.svg",
                self.menu_open,
                cx.listener(|this, _, _, cx| {
                    this.menu_open = !this.menu_open;
                    this.help_open = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("gp-tui"),
            )
            .child(
                div()
                    .id("home-help")
                    .size(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(self.help_open, |this| this.bg(theme::surface_raised()))
                    .hover(|this| this.bg(theme::surface_raised()))
                    .child(ui::icon(
                        "icons/circle-help.svg",
                        16.0,
                        if self.help_open {
                            theme::text()
                        } else {
                            help_color
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.help_open = !this.help_open;
                        this.menu_open = false;
                        cx.notify();
                    })),
            )
    }

    fn status_orb(&self) -> Div {
        let connected = self.preview_connected;
        let tone = if connected {
            theme::success()
        } else {
            theme::muted()
        };
        let ring = if connected {
            theme::success().alpha(0.32)
        } else {
            theme::border()
        };
        let middle_ring = if connected {
            theme::success().alpha(0.20)
        } else {
            theme::surface_raised()
        };
        let core_bg = if connected {
            theme::success().alpha(0.09)
        } else {
            theme::bg()
        };
        let glow = if connected {
            theme::success().alpha(0.16)
        } else {
            theme::shadow_soft()
        };

        div()
            .relative()
            .size(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(ring)
            .bg(if connected {
                theme::success().alpha(0.04)
            } else {
                theme::bg()
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(10.0), glow).blur_radius(px(26.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
            .child(
                div()
                    .size(px(110.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(middle_ring)
                    .bg(if connected {
                        theme::success().alpha(0.06)
                    } else {
                        theme::surface()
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
                    .bg(if connected {
                        theme::success()
                    } else {
                        theme::accent()
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(25.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if connected {
                        theme::success().alpha(0.5)
                    } else {
                        theme::border()
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(103.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if connected {
                        theme::success().alpha(0.5)
                    } else {
                        theme::border()
                    }),
            )
    }

    fn state_title(&self) -> Div {
        div()
            .mt(px(13.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(if self.preview_connected {
                "Connected (preview)"
            } else {
                "Not Connected"
            })
    }

    fn state_chip(&self) -> Div {
        let (label, color, background, border) = if self.preview_connected {
            (
                "Design preview · no VPN session",
                theme::warning(),
                theme::warning_soft(),
                theme::warning().alpha(0.30),
            )
        } else {
            (
                "Status not wired yet",
                theme::muted(),
                theme::surface(),
                theme::border(),
            )
        };

        div()
            .mt(px(7.0))
            .h(px(27.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(color)
            .child(ui::dot(5.0, color))
            .child(label)
    }

    fn server_type_badge(&self) -> Div {
        let glyph = if self.config.mode == "Gateway" {
            "icons/server.svg"
        } else {
            "icons/globe.svg"
        };

        div()
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(11.0))
            .text_color(theme::text())
            .child(ui::icon(glyph, 11.0, theme::muted()))
            .child(self.config.mode)
    }

    fn server_block(&self) -> Div {
        if self.preview_connected {
            return self.connected_server_card();
        }

        let configured = self.config.server_display() != "Not configured";

        div()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(24.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.server_type_badge()),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .child(ui::icon(
                        if self.config.mode == "Gateway" {
                            "icons/server.svg"
                        } else {
                            "icons/globe.svg"
                        },
                        15.0,
                        theme::muted(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if configured {
                                theme::text()
                            } else {
                                theme::muted()
                            })
                            .child(self.config.server_display().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child("read-only"),
                    ),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(self.detail_row("Profile", self.config.profile_display().to_string()))
                    .child(self.detail_row("Backend", self.config.backend_display())),
            )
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
                            .child(self.config.gateway_display().to_string()),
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
                            .child(self.config.server_display().to_string()),
                    ),
            )
    }

    fn detail_row(&self, label: &'static str, value: String) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .text_size(px(10.5))
            .child(div().text_color(theme::muted()).child(label))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_right()
                    .text_color(theme::text())
                    .child(value),
            )
    }

    fn primary_action(&self) -> Div {
        let (id, label) = if self.preview_connected {
            ("home-disconnect", "Disconnect")
        } else {
            ("home-connect", "Connect")
        };
        let (notice, notice_color) = if self.preview_connected {
            (
                "Design preview only — no VPN session is active.",
                theme::warning(),
            )
        } else {
            (
                "Connection actions arrive in the next GPUI wave.",
                theme::muted(),
            )
        };

        div()
            .mt(px(10.0))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .id(id)
                    .h(px(44.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child(ui::icon("icons/power.svg", 15.0, theme::muted()))
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(notice_color)
                    .text_center()
                    .child(notice),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .h(px(18.0))
            .child(
                div()
                    .id("home-about")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        this.help_open = true;
                        cx.notify();
                    }))
                    .child(ui::icon("icons/info.svg", 11.0, theme::muted()))
                    .child("About"),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(format!("v{}", gp_tui::VERSION)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(ui::icon("icons/lock-keyhole.svg", 10.0, theme::muted()))
                    .child("Read-only"),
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

    fn overflow_menu(&self, cx: &mut Context<Self>) -> Div {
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
            .child(Self::menu_row(
                "menu-details",
                "icons/activity.svg",
                "Connection details",
                Some("Next wave"),
                false,
            ))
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
                    crate::open_settings(cx, this.config.clone());
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row("menu-about", "icons/info.svg", "About gp-tui", None, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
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
                    .on_click(cx.listener(|_, _, _, cx| cx.quit())),
            )
    }

    fn help_card(&self, cx: &mut Context<Self>) -> Div {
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
                                    .child("gp-tui"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child(format!("v{} · GPUI shell", gp_tui::VERSION)),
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
                        "Read-only visual shell. It loads your real gp-tui config, but connection status and actions are not wired yet — no VPN session is running.",
                    ),
            )
            .when_some(self.config.notice.clone(), |this, notice| {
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
                        cx.open_url("https://github.com/MD2SA/gp-arch");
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

    fn overlay(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-dismiss")
            .absolute()
            .top(px(-14.0))
            .left(px(-20.0))
            .w(px(400.0))
            .h(px(530.0))
            .bg(theme::bg().alpha(0.22))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_overlays();
                cx.notify();
            }))
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let action = self.primary_action();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(12.0))
            .child(self.status_orb())
            .child(self.state_title())
            .child(self.state_chip())
            .child(div().flex_1())
            .child(self.server_block())
            .child(action)
            .child(self.footer(cx).mt(px(9.0)))
    }
}

impl Render for HomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlays_open = self.menu_open || self.help_open;

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .px(px(20.0))
            .pt(px(14.0))
            .pb(px(14.0))
            .child(self.header(cx))
            .child(self.body(cx))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.menu_open, |this| this.child(self.overflow_menu(cx)))
            .when(self.help_open, |this| this.child(self.help_card(cx)))
    }
}
