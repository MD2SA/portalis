//! Static Settings window: sidebar navigation plus grouped preference cards.

use gpui::prelude::*;
use gpui::{BoxShadow, Context, Div, Render, Stateful, Window, div, px};

use crate::theme;
use crate::ui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Connection,
    Hip,
    Authentication,
    Tls,
    License,
    About,
}

impl Section {
    const ALL: [Section; 7] = [
        Section::General,
        Section::Connection,
        Section::Hip,
        Section::Authentication,
        Section::Tls,
        Section::License,
        Section::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Connection => "Connection",
            Section::Hip => "Host Profile (HIP)",
            Section::Authentication => "Authentication",
            Section::Tls => "SSL/TLS",
            Section::License => "License",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "icons/settings.svg",
            Section::Connection => "icons/sliders-horizontal.svg",
            Section::Hip => "icons/shield-check.svg",
            Section::Authentication => "icons/key-round.svg",
            Section::Tls => "icons/lock-keyhole.svg",
            Section::License => "icons/scale.svg",
            Section::About => "icons/info.svg",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Appearance, launch behaviour and diagnostics.",
            Section::Connection => "How the tunnel is built and which gateway is used.",
            Section::Hip => "Device posture reported to gateways that require it.",
            Section::Authentication => "Sign-in, browser and client certificate preferences.",
            Section::Tls => "Certificate validation policy for this device.",
            Section::License => "Licensing and project affiliation.",
            Section::About => "Version, links and legal notices.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::General => "nav-general",
            Section::Connection => "nav-connection",
            Section::Hip => "nav-hip",
            Section::Authentication => "nav-authentication",
            Section::Tls => "nav-tls",
            Section::License => "nav-license",
            Section::About => "nav-about",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Routing {
    System,
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GatewayMode {
    Auto,
    Manual,
}

#[derive(Clone, Copy)]
enum Pref {
    Motion,
    AlwaysOnTop,
    StartInBackground,
    ConnectOnLaunch,
    ReconnectOnWake,
    Ipv4Only,
    ForceTcp,
    DisableXmlPost,
    HipEnabled,
    RememberCookies,
    SystemBrowser,
    IgnoreCertificateErrors,
}

pub struct SettingsView {
    section: Section,
    routing: Routing,
    gateway_mode: GatewayMode,
    motion: bool,
    always_on_top: bool,
    start_in_background: bool,
    connect_on_launch: bool,
    reconnect_on_wake: bool,
    ipv4_only: bool,
    force_tcp: bool,
    disable_xml_post: bool,
    hip_enabled: bool,
    remember_cookies: bool,
    system_browser: bool,
    ignore_certificate_errors: bool,
}

impl SettingsView {
    pub fn new() -> Self {
        Self {
            section: Section::General,
            routing: Routing::System,
            gateway_mode: GatewayMode::Auto,
            motion: true,
            always_on_top: false,
            start_in_background: false,
            connect_on_launch: false,
            reconnect_on_wake: true,
            ipv4_only: false,
            force_tcp: false,
            disable_xml_post: false,
            hip_enabled: true,
            remember_cookies: true,
            system_browser: true,
            ignore_certificate_errors: false,
        }
    }

    fn pref(&self, pref: Pref) -> bool {
        match pref {
            Pref::Motion => self.motion,
            Pref::AlwaysOnTop => self.always_on_top,
            Pref::StartInBackground => self.start_in_background,
            Pref::ConnectOnLaunch => self.connect_on_launch,
            Pref::ReconnectOnWake => self.reconnect_on_wake,
            Pref::Ipv4Only => self.ipv4_only,
            Pref::ForceTcp => self.force_tcp,
            Pref::DisableXmlPost => self.disable_xml_post,
            Pref::HipEnabled => self.hip_enabled,
            Pref::RememberCookies => self.remember_cookies,
            Pref::SystemBrowser => self.system_browser,
            Pref::IgnoreCertificateErrors => self.ignore_certificate_errors,
        }
    }

    fn pref_mut(&mut self, pref: Pref) -> &mut bool {
        match pref {
            Pref::Motion => &mut self.motion,
            Pref::AlwaysOnTop => &mut self.always_on_top,
            Pref::StartInBackground => &mut self.start_in_background,
            Pref::ConnectOnLaunch => &mut self.connect_on_launch,
            Pref::ReconnectOnWake => &mut self.reconnect_on_wake,
            Pref::Ipv4Only => &mut self.ipv4_only,
            Pref::ForceTcp => &mut self.force_tcp,
            Pref::DisableXmlPost => &mut self.disable_xml_post,
            Pref::HipEnabled => &mut self.hip_enabled,
            Pref::RememberCookies => &mut self.remember_cookies,
            Pref::SystemBrowser => &mut self.system_browser,
            Pref::IgnoreCertificateErrors => &mut self.ignore_certificate_errors,
        }
    }

    fn toggle_field(&self, id: &'static str, pref: Pref, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.pref(pref);
        ui::toggle(id, on).on_click(cx.listener(move |this, _, _, cx| {
            let value = this.pref_mut(pref);
            *value = !*value;
            cx.notify();
        }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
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
                                    .child("gp-tui"),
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
                    .child(ui::dot(5.0, theme::warning()))
                    .child("Static preview · mock data"),
            )
            .child(
                div()
                    .mt(px(7.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child("gp-tui 0.12.2 · MIT"),
            )
    }

    fn header(&self) -> Div {
        div()
            .px(px(40.0))
            .pt(px(26.0))
            .pb(px(18.0))
            .flex()
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_col()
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
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(self.section.subtitle()),
                    ),
            )
            .child(
                div()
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
                    .child("Auto-saved"),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(62.0))
            .px(px(40.0))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child("Mock settings · nothing is written to disk"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("settings-revert")
                            .h(px(32.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::surface_raised()))
                            .child("Revert")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let section = this.section;
                                *this = Self::new();
                                this.section = section;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("settings-done")
                            .h(px(32.0))
                            .px(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .bg(theme::accent())
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .cursor_pointer()
                            .shadow(vec![
                                BoxShadow::new(px(0.0), px(4.0), theme::accent().alpha(0.22))
                                    .blur_radius(px(14.0)),
                            ])
                            .hover(|this| this.bg(theme::accent_hover()))
                            .child("Done")
                            .on_click(cx.listener(|_, _, window, _| {
                                window.remove_window();
                            })),
                    ),
            )
    }

    fn general_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Appearance",
                        "Choose how the desktop app looks and feels.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Theme",
                            "The visual spike fixes the palette to Dark.",
                            ui::segmented([
                                ui::segment("theme-system", "System", false, false),
                                ui::segment("theme-light", "Light", false, false),
                                ui::segment("theme-dark", "Dark", true, false),
                            ]),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Status orb animation",
                            "Animate the status ring while connecting and connected.",
                            self.toggle_field("general-motion", Pref::Motion, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Always on top",
                            "Keep the main window above other desktop windows.",
                            self.toggle_field("general-always-on-top", Pref::AlwaysOnTop, cx),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Launch & Resume",
                        "Control what happens when the app starts or the machine wakes.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Start in background",
                            "Launch without opening the main window.",
                            self.toggle_field(
                                "general-start-background",
                                Pref::StartInBackground,
                                cx,
                            ),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Connect on launch",
                            "Connect to the last used portal when gp-tui starts.",
                            self.toggle_field("general-connect-launch", Pref::ConnectOnLaunch, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Reconnect on wake",
                            "Restore the tunnel after sleep or suspend.",
                            self.toggle_field("general-reconnect-wake", Pref::ReconnectOnWake, cx),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Diagnostics",
                        "Logs stay local and are never uploaded.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Log level",
                            "How much detail is written to the event log.",
                            ui::select_box("Automatic", 150.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Log file",
                            "Open the current session log in your editor.",
                            ui::ghost_button(
                                "general-view-logs",
                                "View logs",
                                Some("icons/file-text.svg"),
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
    }

    fn connection_page(&self, cx: &mut Context<Self>) -> Div {
        let routing_control = ui::segmented([
            ui::segment(
                "routing-system",
                "System VPN",
                self.routing == Routing::System,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.routing = Routing::System;
                cx.notify();
            })),
            ui::segment(
                "routing-local",
                "Local Proxy",
                self.routing == Routing::Local,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.routing = Routing::Local;
                cx.notify();
            })),
        ]);

        let gateway_control = ui::segmented([
            ui::segment(
                "gateway-auto",
                "Auto",
                self.gateway_mode == GatewayMode::Auto,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.gateway_mode = GatewayMode::Auto;
                cx.notify();
            })),
            ui::segment(
                "gateway-manual",
                "Manual",
                self.gateway_mode == GatewayMode::Manual,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.gateway_mode = GatewayMode::Manual;
                cx.notify();
            })),
        ]);

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Traffic Routing",
                        "Choose how application traffic reaches the tunnel.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Connection mode",
                            "Route all system traffic, or expose local proxy listeners.",
                            routing_control,
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Proxy listeners",
                            if self.routing == Routing::Local {
                                "Configure SOCKS5 and HTTP ports; listeners are local only."
                            } else {
                                "Available when Local Proxy is selected."
                            },
                            ui::ghost_button(
                                "connection-proxy-listeners",
                                "Configure",
                                Some("icons/sliders-horizontal.svg"),
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Gateway Selection",
                        "Pick a gateway automatically or pin a preferred one.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Gateway choice",
                            "Auto discovers gateways from the portal on every connect.",
                            gateway_control,
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Preferred gateway",
                            "Used when manual selection is enabled.",
                            ui::select_box("Auto select", 150.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Network Transport",
                        "Advanced options passed to the connection backend.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Gateway IP preference",
                            "How gateway host names are resolved.",
                            ui::select_box("Automatic", 150.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "IPv4-only tunnel",
                            "Skip IPv6 routes inside the tunnel.",
                            self.toggle_field("connection-ipv4-only", Pref::Ipv4Only, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Force TCP transport",
                            "Disable DTLS and carry the tunnel over TCP.",
                            self.toggle_field("connection-force-tcp", Pref::ForceTcp, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Disable XML POST",
                            "Use the legacy portal configuration transport.",
                            self.toggle_field(
                                "connection-disable-xml-post",
                                Pref::DisableXmlPost,
                                cx,
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "OpenConnect Options",
                        "Tunables for the underlying tunnel client.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Local hostname",
                            "Reported to the gateway as this device's name.",
                            ui::value_box("arch-linux", 132.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "MTU",
                            "Tunnel interface MTU. Empty uses the gateway default.",
                            ui::value_box("1420", 76.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Reconnect timeout",
                            "Seconds to wait before retrying a dropped tunnel.",
                            ui::select_box("30 s", 92.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Dead peer detection",
                            "Probe interval for a silent peer.",
                            ui::select_box("30 s", 92.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
    }

    fn hip_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Host Information Profile",
                        "Report device posture only to gateways that request it.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Submit host profile",
                            "Send a HIP report when the gateway asks for device posture.",
                            self.toggle_field("hip-enabled", Pref::HipEnabled, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Generation mode",
                            "Detect posture automatically or supply your own report.",
                            ui::select_box("Automatic detection", 176.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Custom report",
                            "Path to an XML template or executable, if configured.",
                            ui::ghost_button(
                                "hip-choose-report",
                                "Choose…",
                                Some("icons/file-text.svg"),
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/shield-check.svg", 16.0, theme::accent()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Stored per portal"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "HIP settings belong to the selected portal. Changing them while connected is blocked until you disconnect.",
                                    ),
                            ),
                    ),
            )
    }

    fn authentication_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Sign-In",
                        "The desktop app keeps the browser-based SSO flow.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Remember session cookies",
                            "Keep the portal session between launches. Passwords are never stored.",
                            self.toggle_field("auth-remember-cookies", Pref::RememberCookies, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Use system browser",
                            "Complete SSO in the default browser. No embedded webview is used.",
                            self.toggle_field("auth-system-browser", Pref::SystemBrowser, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Browser",
                            "Automatic follows the desktop default.",
                            ui::select_box("Automatic", 150.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Client Certificate",
                        "Optional mutual-TLS identity for gateways that require one.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Certificate",
                            "PKCS#12 bundle, or a PEM certificate with a separate key.",
                            ui::ghost_button(
                                "auth-choose-certificate",
                                "Choose…",
                                Some("icons/file-text.svg"),
                            ),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Private key",
                            "Required only when the certificate is a PEM file.",
                            ui::ghost_button(
                                "auth-choose-key",
                                "Choose…",
                                Some("icons/key-round.svg"),
                            ),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Certificate identity",
                            "Shown here after a certificate is configured.",
                            div()
                                .text_size(px(11.0))
                                .text_color(theme::muted())
                                .child("Not configured"),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
    }

    fn tls_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Certificate Validation",
                        "The default is to trust only valid gateway certificates.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Ignore certificate errors",
                            "Accept self-signed or otherwise invalid gateway certificates.",
                            self.toggle_field(
                                "tls-ignore-errors",
                                Pref::IgnoreCertificateErrors,
                                cx,
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::warning().alpha(0.30))
                    .bg(theme::warning_soft())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/shield-check.svg", 16.0, theme::warning()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Only disable validation for a gateway you trust"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "Ignoring errors exposes credentials and traffic to interception. Prefer installing the organisation's CA certificate.",
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Trust Store",
                        "Where the app looks for trusted certificate authorities.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "CA bundle",
                            "Use the system trust store unless a custom bundle is set.",
                            ui::select_box("System default", 150.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
    }

    fn license_page(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "License",
                        "gp-tui is a free, unofficial project. There is no commercial licensing.",
                    ))
                    .child(
                        ui::card(vec![
                            div()
                                .p(px(20.0))
                                .flex()
                                .items_start()
                                .gap(px(14.0))
                                .border_b_1()
                                .border_color(theme::divider())
                                .child(
                                    div()
                                        .size(px(40.0))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(10.0))
                                        .border_1()
                                        .border_color(theme::accent_line())
                                        .bg(theme::accent_soft())
                                        .child(ui::icon(
                                            "icons/scale.svg",
                                            20.0,
                                            theme::accent(),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .gap(px(5.0))
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child("Free software, MIT licensed"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .line_height(px(17.0))
                                                .text_color(theme::muted())
                                                .child(
                                                    "No licence key, trial, activation or device management. The desktop frontend is built from open-source code.",
                                                ),
                                        ),
                                )
                                .into_any_element(),
                            ui::setting_row(
                                "Licence",
                                "The source is available under the MIT licence.",
                                ui::ghost_button(
                                    "license-view",
                                    "View license",
                                    Some("icons/external-link.svg"),
                                ),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Affiliation",
                                "Unofficial project, not endorsed by Palo Alto Networks.",
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme::muted())
                                    .child("No affiliation"),
                                true,
                            )
                            .into_any_element(),
                        ]),
                    ),
            )
    }

    fn about_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Identity",
                        "Version and build information for this desktop frontend.",
                    ))
                    .child(
                        ui::card(vec![
                            div()
                                .p(px(20.0))
                                .flex()
                                .items_start()
                                .gap(px(14.0))
                                .border_b_1()
                                .border_color(theme::divider())
                                .child(
                                    div()
                                        .size(px(44.0))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(11.0))
                                        .border_1()
                                        .border_color(theme::accent_line())
                                        .bg(theme::accent_soft())
                                        .child(ui::icon(
                                            "icons/shield-check.svg",
                                            22.0,
                                            theme::accent(),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child("gp-tui"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(theme::muted())
                                                .child("v0.12.2 · GPUI 0.3 visual spike"),
                                        )
                                        .child(
                                            div()
                                                .mt(px(2.0))
                                                .text_size(px(11.0))
                                                .line_height(px(16.0))
                                                .text_color(theme::muted())
                                                .child(
                                                    "Unofficial GlobalProtect frontend for Arch Linux. Not affiliated with Palo Alto Networks.",
                                                ),
                                        ),
                                )
                                .into_any_element(),
                            ui::setting_row(
                                "Project",
                                "Source, releases and issue tracker on GitHub.",
                                ui::ghost_button(
                                    "about-project",
                                    "Open",
                                    Some("icons/external-link.svg"),
                                ),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Licence",
                                "MIT. GPUI is Apache-2.0 and Inter is SIL OFL.",
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme::muted())
                                    .child("View licence"),
                                true,
                            )
                            .into_any_element(),
                        ]),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Built with",
                        "Open-source components used by this visual prototype.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "GPUI 0.3",
                            "Zed's GPU-accelerated interface framework (Apache-2.0).",
                            div()
                                .text_size(px(11.0))
                                .text_color(theme::muted())
                                .child("Apache-2.0"),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Inter",
                            "Bundled UI typeface (SIL Open Font License).",
                            div()
                                .text_size(px(11.0))
                                .text_color(theme::muted())
                                .child("SIL OFL"),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Lucide",
                            "Line icons used by the prototype (ISC licence).",
                            div()
                                .text_size(px(11.0))
                                .text_color(theme::muted())
                                .child("ISC"),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .id("about-website")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme::accent())
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.open_url("https://github.com/MD2SA/gp-arch");
                    }))
                    .child("github.com/MD2SA/gp-arch")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
    }

    fn page(&self, cx: &mut Context<Self>) -> Div {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Connection => self.connection_page(cx),
            Section::Hip => self.hip_page(cx),
            Section::Authentication => self.authentication_page(cx),
            Section::Tls => self.tls_page(cx),
            Section::License => self.license_page(),
            Section::About => self.about_page(cx),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.header())
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .scrollbar_width(px(6.0))
                            .px(px(40.0))
                            .pt(px(22.0))
                            .pb(px(26.0))
                            .child(self.page(cx)),
                    )
                    .child(self.footer(cx)),
            )
    }
}
