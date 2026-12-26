use super::*;
use crate::desktop::update_check::{CheckResult, ReleaseInfo};
use crate::desktop::update_install::State as UpdateState;

const ISSUES_URL: &str = "https://github.com/MD2SA/portalis/issues/new/choose";
const PRIVACY_URL: &str = "https://github.com/MD2SA/portalis/blob/develop/PRIVACY.md";
const SECURITY_ADVISORY_URL: &str = "https://github.com/MD2SA/portalis/security/advisories/new";

fn update_install_button(
    id: &'static str,
    label: String,
    release: ReleaseInfo,
    cx: &mut Context<SettingsView>,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::accent())
        .bg(theme::accent())
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::white())
        .cursor_pointer()
        .a11y_button(label.clone(), true)
        .hover(|this| this.bg(theme::accent_hover()))
        .on_click(cx.listener(move |_, _, _, cx| {
            crate::desktop::start_update(cx, release.clone());
        }))
        .child(label)
}

fn release_link_button(id: &'static str, release: &ReleaseInfo) -> Stateful<Div> {
    let url = release.url.clone();
    ui::link_button(
        id,
        "icons/external-link.svg",
        "Release notes",
        move |_, _, cx| {
            cx.open_url(&url);
        },
    )
}

fn update_actions(release: &ReleaseInfo, label: String, cx: &mut Context<SettingsView>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(release_link_button("about-update-release", release))
        .child(update_install_button(
            "about-update-install",
            label,
            release.clone(),
            cx,
        ))
}

fn update_control(cx: &mut Context<SettingsView>) -> gpui::AnyElement {
    match crate::desktop::update_install_state(cx) {
        UpdateState::Running { stage, .. } => {
            return update_status(stage.label(), theme::accent()).into_any_element();
        }
        UpdateState::Installed { version } => {
            return div()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(2.0))
                .child(update_status("Restart to finish", theme::success()))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme::muted())
                        .child(format!("v{version} is installed")),
                )
                .into_any_element();
        }
        UpdateState::Failed { version, message } => {
            let snapshot = crate::desktop::update_snapshot(cx);
            let release = match snapshot.result {
                Some(CheckResult::Available(release)) => Some(release),
                _ => None,
            };
            let error_text = format!("Update to {version} failed: {message}");
            let mut body = div().flex().flex_col().items_end().gap(px(6.0)).child(
                div()
                    .id("about-update-error")
                    .role(Role::Alert)
                    .aria_label(error_text.clone())
                    .a11y_live(accesskit::Live::Assertive)
                    .max_w(px(320.0))
                    .text_size(px(10.5))
                    .line_height(px(14.0))
                    .text_color(theme::error())
                    .child(error_text),
            );
            if let Some(release) = release {
                body = body.child(update_actions(&release, "Retry".to_string(), cx));
            }
            return body.into_any_element();
        }
        UpdateState::Idle => {}
    }
    if !crate::desktop::prefs(cx).check_for_updates {
        return ui::read_only_value("Update checks are off", 220.0).into_any_element();
    }
    let snapshot = crate::desktop::update_snapshot(cx);
    match snapshot.result {
        Some(CheckResult::Available(release)) => {
            update_actions(&release, format!("Update to {}", release.version), cx)
                .into_any_element()
        }
        Some(CheckResult::UpToDate { .. }) => {
            update_status("Up to date", theme::success()).into_any_element()
        }
        None if snapshot.checking => update_status("Checking…", theme::muted()).into_any_element(),
        None => ui::read_only_value("Not checked yet", 160.0).into_any_element(),
    }
}

fn update_status(label: impl Into<gpui::SharedString>, color: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .child(ui::dot(5.0, color))
        .child(label.into())
}

impl SettingsView {
    pub(super) fn about_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .child(identity_section(cx))
            .child(report_section(cx))
            .child(built_with_section())
    }
}

fn identity_section(cx: &mut Context<SettingsView>) -> Div {
    ui::section(
        "Identity",
        "Version and build information.",
        vec![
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
                        .min_w(px(0.0))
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
                                    portalis_core::VERSION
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
                "Source code under the MIT license.",
                ui::link_button(
                    "about-license",
                    "icons/external-link.svg",
                    "MIT License",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url("https://github.com/MD2SA/portalis/blob/main/LICENSE");
                    }),
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Privacy",
                "What Portalis stores locally and what it sends to GitHub.",
                ui::link_button(
                    "about-privacy",
                    "icons/external-link.svg",
                    "Privacy policy",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url(PRIVACY_URL);
                    }),
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Repository",
                "Source, releases and the issue tracker.",
                ui::link_button(
                    "about-repository",
                    "icons/external-link.svg",
                    "Open GitHub",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url("https://github.com/MD2SA/portalis");
                    }),
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Star on GitHub",
                "Like portalis? Star it on GitHub.",
                ui::link_button(
                    "about-star-github",
                    "icons/star.svg",
                    "Star on GitHub",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url("https://github.com/MD2SA/portalis");
                    }),
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Updates",
                "Checked quietly once a day on GitHub. New versions install from here.",
                update_control(cx),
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
        ],
    )
}

fn report_section(cx: &mut Context<SettingsView>) -> Div {
    ui::section(
        "Report a problem",
        "If an error occurs, report it through GitHub.",
        vec![
            ui::setting_row(
                "Bugs and errors",
                "Open a GitHub issue with the error from Connection details. Include your distribution, desktop and backend. Keep passwords, cookies and private portal details out.",
                ui::link_button(
                    "about-report-issue",
                    "icons/external-link.svg",
                    "New issue",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url(ISSUES_URL);
                    }),
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Security issue",
                "Report vulnerabilities privately through GitHub Security Advisories. Do not open a public issue.",
                ui::link_button(
                    "about-report-security",
                    "icons/external-link.svg",
                    "Report privately",
                    cx.listener(|_, _, _, cx| {
                        cx.open_url(SECURITY_ADVISORY_URL);
                    }),
                ),
                true,
            )
            .into_any_element(),
        ],
    )
}

fn built_with_section() -> Div {
    ui::section(
        "Built with",
        "Open-source components.",
        vec![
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
        ],
    )
}
