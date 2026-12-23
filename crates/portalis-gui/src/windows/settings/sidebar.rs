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
                        .a11y_option(Role::Tab, section.label(), active, true)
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
            .w(px(SIDEBAR_WIDTH))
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
                    .child(format!("portalis {}", portalis_core::VERSION)),
            )
    }
}
