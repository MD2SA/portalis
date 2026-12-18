use super::*;

impl SettingsView {
    pub(super) fn license_page(&self) -> Div {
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
                        "Licensing and project affiliation.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "MIT licence",
                            "portalis source is available under the MIT license.",
                            ui::read_only_value("MIT", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Third-party notices",
                            "GPUI (Apache-2.0), Inter (SIL OFL) and Lucide (ISC).",
                            ui::read_only_value("Included", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Affiliation",
                            "Unofficial community project; no commercial activation.",
                            ui::read_only_value("Community project", 140.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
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
                    .child(ui::icon("icons/scale.svg", 16.0, theme::muted()))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(
                                "There is no licence key, trial or device activation in portalis. The About page carries the legal summary.",
                            ),
                    ),
            )
    }

    pub(super) fn about_page(&self, cx: &mut Context<Self>) -> Div {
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
                                                .child("portalis"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(theme::muted())
                                                .child(format!(
                                                    "v{} · GPUI 0.3 desktop shell",
                                                    portalis_vpn::VERSION
                                                )),
                                        )
                                        .child(
                                            div()
                                                .mt(px(2.0))
                                                .text_size(px(11.0))
                                                .line_height(px(16.0))
                                                .text_color(theme::muted())
                                                .child(
                                                    "Unofficial GlobalProtect desktop frontend for Linux. Not affiliated with Palo Alto Networks.",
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
                                            "https://github.com/MD2SA/portalis/blob/main/LICENSE",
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
                                        cx.open_url("https://github.com/MD2SA/portalis");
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
                                "Star on GitHub",
                                "If portalis is useful, star the repository on GitHub.",
                                div()
                                    .id("about-star-github")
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
                                        cx.open_url("https://github.com/MD2SA/portalis");
                                    }))
                                    .child(ui::icon("icons/star.svg", 12.0, theme::muted()))
                                    .child("Star on GitHub"),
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
                        cx.open_url("https://github.com/MD2SA/portalis");
                    }))
                    .child("github.com/MD2SA/portalis")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
    }
}
