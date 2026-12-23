use super::*;

impl LogsView {
    pub(super) fn toolbar_button(
        id: &'static str,
        glyph: &'static str,
        label: String,
        enabled: bool,
        active: bool,
    ) -> Stateful<Div> {
        let tone = if !enabled {
            theme::muted().alpha(0.5)
        } else if active {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .h(px(28.0))
            .px(px(9.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if active {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(if active {
                theme::accent_soft()
            } else {
                theme::surface()
            })
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(tone)
            .a11y_button(label.clone(), enabled)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .child(ui::icon(
                glyph,
                12.0,
                if enabled {
                    theme::muted()
                } else {
                    theme::muted().alpha(0.45)
                },
            ))
            .child(label)
    }

    pub(super) fn header(shown: usize, total: usize, following: bool, filtered: bool) -> Div {
        let state = if following {
            "following new lines"
        } else {
            "paused · scroll position held"
        };
        let subtitle = if total == 0 {
            format!("No lines buffered · {state}")
        } else if filtered {
            format!("{shown} of {total} lines match · {state}")
        } else {
            format!("{total} lines buffered · {state}")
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
                    .child(ui::icon("icons/file-text.svg", 19.0, theme::accent())),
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
                            .child("Logs"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(ui::icon_button(
                "logs-close",
                "icons/x.svg",
                "Close Logs",
                false,
                |_, window, _| window.remove_window(),
            ))
    }

    pub(super) fn toolbar(
        &self,
        has_rows: bool,
        following: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let source = self.filter.source;
        let level = self.filter.min_level;
        div()
            .mt(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.search_box(window, cx))
                    .child(
                        Self::toolbar_button(
                            "logs-source",
                            "icons/server.svg",
                            source.label().to_string(),
                            true,
                            source != SourceFilter::All,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.source = this.filter.source.next();
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-level",
                            "icons/sliders-horizontal.svg",
                            level_filter_label(level).to_string(),
                            true,
                            level.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.min_level = next_level_filter(this.filter.min_level);
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Self::toolbar_button(
                            "logs-follow",
                            "icons/clock.svg",
                            if following { "Pause" } else { "Resume" }.to_string(),
                            true,
                            !following,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_follow(cx))),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-clear",
                            "icons/x.svg",
                            "Clear view".to_string(),
                            true,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Self::toolbar_button(
                            "logs-copy",
                            "icons/copy.svg",
                            "Copy all".to_string(),
                            has_rows,
                            false,
                        )
                        .when(has_rows, |this| {
                            this.on_click(cx.listener(|this, _, _, cx| this.copy_all(cx)))
                        }),
                    )
                    .child(
                        Self::toolbar_button(
                            "logs-export",
                            "icons/arrow-up-right.svg",
                            if self.exporting {
                                "Exporting…"
                            } else {
                                "Export…"
                            }
                            .to_string(),
                            !self.exporting,
                            false,
                        )
                        .when(!self.exporting, |this| {
                            this.on_click(cx.listener(|this, _, _, cx| this.export(cx)))
                        }),
                    ),
            )
    }

    pub(super) fn feedback_banner(feedback: &Feedback) -> Stateful<Div> {
        let tone = feedback.tone.color();
        let live = match feedback.tone {
            FeedbackTone::Warning => accesskit::Live::Assertive,
            FeedbackTone::Info | FeedbackTone::Success => accesskit::Live::Polite,
        };
        div()
            .id("logs-feedback")
            .role(Role::Status)
            .aria_label(feedback.text.clone())
            .a11y_live(live)
            .mt(px(9.0))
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
                    .line_clamp(2)
                    .child(feedback.text.clone()),
            )
    }

    pub(super) fn footer(following: bool, sources: &[TailSource]) -> Div {
        let tone = if following {
            theme::success()
        } else {
            theme::warning()
        };
        let state = if following {
            "Auto-scroll on"
        } else {
            "Paused"
        };
        let files = if sources.is_empty() {
            "No backend log files known".to_string()
        } else {
            sources
                .iter()
                .map(|source| {
                    let status = match &source.status {
                        TailStatus::Waiting => "starting".to_string(),
                        TailStatus::Following => "live".to_string(),
                        TailStatus::Missing => "not created yet".to_string(),
                        TailStatus::Error(error) => format!("error: {error}"),
                    };
                    format!("{} ({status})", tilde(&source.path))
                })
                .collect::<Vec<_>>()
                .join(" · ")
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
                    .flex_none()
                    .text_size(px(9.5))
                    .text_color(tone)
                    .child(state),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(files),
            )
            .child(
                div()
                    .id("logs-back")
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
                    .a11y_button("Back to Home", true)
                    .hover(|this| this.bg(theme::surface_raised()))
                    .on_click(|_, window, _| window.remove_window())
                    .child("Back to Home"),
            )
    }
}
