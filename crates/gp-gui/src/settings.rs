//! Settings window: visual sidebar plus the real, read-only config page.
//!
//! Only Connection has real data in this wave. The other categories are
//! deliberately marked as planned rather than showing mock toggles or buttons.

use gpui::prelude::*;
use gpui::{div, px, BoxShadow, Context, Div, Render, Window};

use crate::config::ConfigView;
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
            Section::Connection => "Read-only view of the active server profile.",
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

pub struct SettingsView {
    section: Section,
    config: ConfigView,
}

impl SettingsView {
    pub fn new(config: ConfigView) -> Self {
        Self {
            section: Section::General,
            config,
        }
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
                    .child(ui::dot(5.0, theme::success()))
                    .child("Real config · read-only"),
            )
            .child(
                div()
                    .mt(px(7.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(format!("gp-tui {} · MIT", gp_tui::VERSION)),
            )
    }

    fn status_badge(&self) -> Div {
        match self.section {
            Section::Connection => div()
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
                .child(ui::icon("icons/lock-keyhole.svg", 11.0, theme::muted()))
                .child("Read-only config"),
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
            _ => ui::coming_pill("Next wave").mt(px(5.0)),
        }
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
            .child(self.status_badge())
    }

    fn footer(&self) -> Div {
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
                    .child("Read-only in this wave · no settings are written"),
            )
            .child(
                div()
                    .id("settings-close")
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
                    .child("Back to Home")
                    .on_click(|_, window, _| {
                        window.remove_window();
                    }),
            )
    }

    fn general_page(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Desktop preferences",
                        "The shell is ready; these controls arrive with their backing features.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Appearance",
                            "The GPUI shell currently uses the fixed dark palette.",
                            ui::read_only_value("Dark", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Launch & Resume",
                            "Start in background, connect on launch and reconnect on wake.",
                            ui::coming_pill("Next wave"),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Diagnostics",
                            "Log level, log viewer and export live with the Logs page.",
                            ui::coming_pill("Next wave"),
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
                    .child(ui::icon("icons/info.svg", 16.0, theme::accent()))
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
                                    .child("No general settings are written yet"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "The TUI remains the source of truth. This page avoids mock toggles until the global settings layer exists.",
                                    ),
                            ),
                    ),
            )
    }

    fn connection_page(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Active profile",
                        "Loaded from the same config file as the TUI. Values cannot be edited here.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Profile",
                            "The active gp-tui server profile.",
                            ui::read_only_value(self.config.profile_display().to_string(), 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Portal",
                            "Portal host used in Portal mode.",
                            ui::read_only_value(self.config.portal_display().to_string(), 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "User",
                            "Optional username passed to the selected backend.",
                            ui::read_only_value(self.config.username_display().to_string(), 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Mode",
                            "Portal discovers gateways; Gateway connects directly.",
                            ui::read_only_value(self.config.mode, 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Gateway",
                            "Direct-mode gateway. Empty means the portal host is used.",
                            ui::read_only_value(self.config.gateway_display().to_string(), 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Client OS",
                            "Operating system reported to the gateway.",
                            ui::read_only_value(self.config.client_os, 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Backend",
                            "Backend preference from the profile plus its TUI label.",
                            ui::read_only_value(self.config.backend_display(), 360.0),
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
                    .child(ui::icon("icons/info.svg", 16.0, theme::accent()))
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
                                    .child("Editing arrives with real connection actions"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "This wave only reads config. Validation, saving and the server selector land in the next GPUI wave.",
                                    ),
                            ),
                    ),
            )
    }

    fn coming_page(
        &self,
        glyph: &'static str,
        title: &'static str,
        description: &'static str,
        planned: &[(&'static str, &'static str)],
        note: &'static str,
    ) -> Div {
        let last = planned.len().saturating_sub(1);
        let rows: Vec<gpui::AnyElement> = planned
            .iter()
            .enumerate()
            .map(|(index, (row_title, row_description))| {
                ui::setting_row(
                    row_title,
                    row_description,
                    ui::coming_pill("Planned"),
                    index == last,
                )
                .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(title, description))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .child(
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
                                            .child(ui::icon(glyph, 22.0, theme::accent())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(px(15.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child("Coming in the next GPUI wave"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .line_height(px(17.0))
                                                    .text_color(theme::muted())
                                                    .child(note),
                                            ),
                                    ),
                            )
                            .children(rows),
                    ),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/clock.svg", 16.0, theme::muted()))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(
                                "Until then, use the existing TUI for this category. No mock controls are shown here.",
                            ),
                    ),
            )
    }

    fn hip_page(&self) -> Div {
        self.coming_page(
            "icons/shield-check.svg",
            "Host Profile (HIP)",
            "Device posture reporting.",
            &[
                (
                    "Host Information Profile",
                    "Submit a HIP report when the gateway asks for device posture.",
                ),
                (
                    "Generation mode",
                    "Automatic detection, XML template or a custom script.",
                ),
                (
                    "Report preview",
                    "Inspect the last report acknowledged by the gateway.",
                ),
            ],
            "HIP belongs to the selected server profile. The editor and approval workflow are not wired into the GPUI shell yet.",
        )
    }

    fn authentication_page(&self) -> Div {
        self.coming_page(
            "icons/key-round.svg",
            "Authentication",
            "Sign-in and client identity.",
            &[
                (
                    "Sign-In",
                    "Remember session cookies and choose the system browser.",
                ),
                (
                    "Client certificate",
                    "PKCS#12 bundle or a PEM certificate with a separate key.",
                ),
                (
                    "Certificate identity",
                    "Inspect and remove the configured certificate identity.",
                ),
            ],
            "gp-tui keeps the external-browser SSO flow. Certificate settings will arrive with the per-server settings editor.",
        )
    }

    fn tls_page(&self) -> Div {
        self.coming_page(
            "icons/lock-keyhole.svg",
            "SSL/TLS",
            "Certificate validation policy.",
            &[
                (
                    "Certificate validation",
                    "Trust only valid gateway certificates by default.",
                ),
                (
                    "Trust store",
                    "Use the system store unless a custom CA bundle is set.",
                ),
                (
                    "Recovery",
                    "Explain and recover from an untrusted certificate.",
                ),
            ],
            "The GPUI shell will not offer a pretend security toggle. Validation stays with the existing backend until this page is wired.",
        )
    }

    fn license_page(&self) -> Div {
        self.coming_page(
            "icons/scale.svg",
            "License",
            "Licensing and project affiliation.",
            &[
                (
                    "MIT licence",
                    "gp-tui source is available under the MIT license.",
                ),
                (
                    "Third-party notices",
                    "GPUI (Apache-2.0), Inter (SIL OFL) and Lucide (ISC).",
                ),
                (
                    "Affiliation",
                    "Unofficial community project; no commercial activation.",
                ),
            ],
            "There is no licence key, trial or device activation in gp-tui. The About page carries the legal summary in this wave.",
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
                                                .child(format!(
                                                    "v{} · GPUI 0.3 desktop shell",
                                                    gp_tui::VERSION
                                                )),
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
                                "License",
                                "The source is available under the MIT license.",
                                div()
                                    .id("about-license")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_size(px(11.5))
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url(
                                            "https://github.com/MD2SA/gp-arch/blob/main/LICENSE",
                                        );
                                    }))
                                    .child(ui::icon(
                                        "icons/external-link.svg",
                                        12.0,
                                        theme::muted(),
                                    ))
                                    .child("MIT License"),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Repository",
                                "Source, releases and the issue tracker.",
                                div()
                                    .id("about-repository")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_size(px(11.5))
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url("https://github.com/MD2SA/gp-arch");
                                    }))
                                    .child(ui::icon(
                                        "icons/external-link.svg",
                                        12.0,
                                        theme::muted(),
                                    ))
                                    .child("Open GitHub"),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Affiliation",
                                "Unofficial project, not endorsed by Palo Alto Networks.",
                                ui::read_only_value("Community project", 140.0),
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
                        "Open-source components used by the GPUI shell.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "GPUI 0.3",
                            "GPU-accelerated interface framework (Apache-2.0).",
                            ui::read_only_value("Apache-2.0", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Inter",
                            "Bundled UI typeface (SIL Open Font License 1.1).",
                            ui::read_only_value("SIL OFL", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Lucide",
                            "Line icons (ISC licence).",
                            ui::read_only_value("ISC", 120.0),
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
            Section::General => self.general_page(),
            Section::Connection => self.connection_page(),
            Section::Hip => self.hip_page(),
            Section::Authentication => self.authentication_page(),
            Section::Tls => self.tls_page(),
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
                    .child(self.footer()),
            )
    }
}
