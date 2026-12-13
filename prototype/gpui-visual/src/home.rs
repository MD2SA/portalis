//! Static Home window, with a click-to-preview connected state.

use gpui::prelude::*;
use gpui::{BoxShadow, Context, Div, Render, Stateful, Window, div, px};

use crate::theme;
use crate::ui;

pub struct HomeView {
    connected: bool,
    menu_open: bool,
    help_open: bool,
}

impl HomeView {
    pub fn new(connected: bool) -> Self {
        Self {
            connected,
            menu_open: false,
            help_open: false,
        }
    }

    fn close_overlays(&mut self) {
        self.menu_open = false;
        self.help_open = false;
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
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
            .child(ui::icon_button(
                "home-help",
                "icons/circle-help.svg",
                self.help_open,
                cx.listener(|this, _, _, cx| {
                    this.help_open = !this.help_open;
                    this.menu_open = false;
                    cx.notify();
                }),
            ))
    }

    fn status_orb(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tone = if self.connected {
            theme::success()
        } else {
            theme::muted()
        };
        let ring = if self.connected {
            theme::success().alpha(0.32)
        } else {
            theme::border()
        };
        let middle_ring = if self.connected {
            theme::success().alpha(0.20)
        } else {
            theme::surface_raised()
        };
        let core_bg = if self.connected {
            theme::success().alpha(0.09)
        } else {
            theme::bg()
        };
        let glow = if self.connected {
            theme::success().alpha(0.16)
        } else {
            theme::shadow_soft()
        };

        div()
            .id("status-orb")
            .relative()
            .size(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(ring)
            .bg(if self.connected {
                theme::success().alpha(0.04)
            } else {
                theme::bg()
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(10.0), glow).blur_radius(px(26.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.connected = !this.connected;
                this.close_overlays();
                cx.notify();
            }))
            .child(
                div()
                    .size(px(110.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(middle_ring)
                    .bg(if self.connected {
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
                    .bg(if self.connected {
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
                    .bg(if self.connected {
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
                    .bg(if self.connected {
                        theme::success().alpha(0.5)
                    } else {
                        theme::border()
                    }),
            )
    }

    fn state_title(&self) -> Div {
        div()
            .mt(px(15.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::text())
            .child(if self.connected {
                "Connected"
            } else {
                "Disconnected"
            })
    }

    fn state_chip(&self) -> Div {
        if self.connected {
            div()
                .mt(px(8.0))
                .h(px(27.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .rounded_full()
                .border_1()
                .border_color(theme::success().alpha(0.32))
                .bg(theme::success_soft())
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::success())
                .child(ui::dot(5.0, theme::success()))
                .child("Active for 00:04:20")
                .child(ui::icon(
                    "icons/chevron-down.svg",
                    12.0,
                    theme::success().alpha(0.8),
                ))
        } else {
            div()
                .mt(px(8.0))
                .h(px(27.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .rounded_full()
                .border_1()
                .border_color(theme::border())
                .bg(theme::surface())
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(ui::icon("icons/globe.svg", 12.0, theme::muted()))
                .child("Auto select")
                .child(ui::icon("icons/chevron-down.svg", 12.0, theme::muted()))
        }
    }

    fn server_block(&self) -> Div {
        if self.connected {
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
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("Default"),
                        )
                        .child(ui::icon("icons/chevron-down.svg", 13.0, theme::muted())),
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
                        .child(div().flex_1().text_size(px(12.5)).child("vpn.iscte-iul.pt"))
                        .child(
                            div()
                                .id("copy-server")
                                .size(px(24.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .hover(|this| this.bg(theme::border()))
                                .child(ui::icon("icons/copy.svg", 13.0, theme::muted())),
                        ),
                )
        } else {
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
                        .child(
                            div()
                                .id("server-type")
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
                                .child(ui::icon("icons/globe.svg", 11.0, theme::muted()))
                                .child("Portal")
                                .child(ui::icon("icons/chevron-down.svg", 11.0, theme::muted())),
                        ),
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
                        .child(ui::icon("icons/globe.svg", 15.0, theme::muted()))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child("vpn.iscte-iul.pt"),
                        )
                        .child(ui::icon("icons/chevron-down.svg", 13.0, theme::muted())),
                )
        }
    }

    fn primary_action(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.connected {
            div()
                .id("home-disconnect")
                .mt(px(12.0))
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
                .text_color(theme::text())
                .cursor_pointer()
                .hover(|this| this.bg(theme::border()))
                .child(ui::icon("icons/power.svg", 15.0, theme::muted()))
                .child("Disconnect")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connected = false;
                    this.close_overlays();
                    cx.notify();
                }))
        } else {
            div()
                .id("home-connect")
                .mt(px(12.0))
                .h(px(44.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(theme::accent())
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::white())
                .cursor_pointer()
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(5.0), theme::accent().alpha(0.28))
                        .blur_radius(px(18.0)),
                ])
                .hover(|this| this.bg(theme::accent_hover()))
                .child(ui::icon("icons/power.svg", 15.0, theme::white()))
                .child("Connect")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connected = true;
                    this.close_overlays();
                    cx.notify();
                }))
        }
    }

    fn footer(&self) -> Div {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .h(px(18.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .child(ui::icon("icons/info.svg", 11.0, theme::muted()))
                    .child("About"),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child("v0.12.2"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .child("Logs")
                    .child(ui::icon("icons/file-text.svg", 11.0, theme::muted())),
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
                Some(if self.connected { "Open" } else { "Offline" }),
                self.connected,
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
                    crate::open_settings(cx);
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
                                    .child("Visual prototype"),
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
                        "Unofficial GlobalProtect frontend for Arch Linux. This window uses mock data: no config is loaded and no VPN calls are made.",
                    ),
            )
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
        let action = self.primary_action(cx);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(12.0))
            .child(self.status_orb(cx))
            .child(self.state_title())
            .child(self.state_chip())
            .child(div().flex_1())
            .child(self.server_block())
            .child(action)
            .child(self.footer().mt(px(9.0)))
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
