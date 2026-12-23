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

        let profile = self.profile_display();
        let profile_label = format!("Profile: {profile}");
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .h(px(FOOTER_HEIGHT))
            .child(
                div()
                    .id("home-profile-pill")
                    .h(px(20.0))
                    .px(px(5.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .rounded(px(6.0))
                    .when(open && editing, |this| this.bg(theme::surface_raised()))
                    .text_size(px(10.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(profile_text_color)
                    .when(editing, |this| {
                        this.track_focus(&self.profile_pill_focus)
                            .a11y_button(profile_label.clone(), true)
                            .aria_expanded(open)
                            .cursor_pointer()
                            .hover(|this| {
                                this.bg(theme::surface_raised()).text_color(theme::text())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_profile_popover(window, cx);
                            }))
                    })
                    .when(!editing, |this| {
                        this.a11y_role_label(Role::Label, profile_label.clone())
                    })
                    .child(ui::icon("icons/server.svg", 10.0, profile_icon_color))
                    .child(
                        div()
                            .max_w(px(FOOTER_PROFILE_MAX_WIDTH))
                            .truncate()
                            .child(profile),
                    )
                    .child(ui::icon("icons/chevron-down.svg", 9.0, profile_icon_color)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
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
                            .child(format!("v{}", portalis_core::VERSION)),
                    ),
            )
    }
}
