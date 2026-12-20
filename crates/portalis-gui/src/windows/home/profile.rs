use super::*;

impl HomeView {
    fn save_no_profile_as_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit_address(cx) {
            return;
        }
        let result = self.store.update(cx, |store, cx| {
            let name = store.config().suggested_profile_name();
            let result = store.save_manual_as_profile(&name);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.sync_address_from_store(cx);
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
            }
            Err(error) => self.profile_popover_error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn close_profile_popover(&mut self, cx: &mut Context<Self>) {
        self.profile_popover_open = false;
        self.profile_popover_error = None;
        cx.notify();
    }

    pub(super) fn open_profile_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() {
            return;
        }
        if self.profile_popover_open {
            self.close_profile_popover(cx);
            return;
        }
        if !self.commit_dirty_non_empty_address(window, cx) {
            return;
        }
        self.close_overlays();
        self.profile_popover_open = true;
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn select_home_profile(
        &mut self,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = name {
            let already_active = {
                let store = self.store.read(cx);
                !store.is_no_profile() && store.config().active == name
            };
            if already_active {
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
                return;
            }
        }

        let result = self.store.update(cx, |store, cx| {
            let result = match name {
                None => store.select_no_profile(),
                Some(name) => store.select_profile(name),
            };
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        match result {
            Ok(()) => {
                let store = self.store.clone();
                self.apply_config(&store, cx);
                self.sync_address_from_store(cx);
                self.address.error = None;
                self.profile_popover_open = false;
                self.profile_popover_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
            }
            Err(error) => {
                self.profile_popover_error = Some(error);
                cx.notify();
            }
        }
    }

    fn profile_option(
        &self,
        id: gpui::ElementId,
        title: String,
        summary: String,
        selected: bool,
        profile: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let title_color = if selected {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .w_full()
            .px(px(7.0))
            .py(px(5.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if selected {
                theme::accent_line()
            } else {
                theme::transparent()
            })
            .bg(if selected {
                theme::accent_soft()
            } else {
                theme::transparent()
            })
            .cursor_pointer()
            .when(!selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_home_profile(profile.as_deref(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(9.5))
                            .line_height(px(12.0))
                            .text_color(theme::muted())
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .size(px(13.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |this| {
                        this.child(ui::icon("icons/check.svg", 12.0, theme::accent()))
                    }),
            )
    }

    pub(super) fn profile_popover(
        &self,
        left: f32,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (no_profile, profiles) = {
            let store = self.store.read(cx);
            let config = store.config();
            let no_profile = store.is_no_profile();
            let active = config.active.clone();
            let profiles = config
                .profiles
                .iter()
                .map(|profile| {
                    let host = match profile.mode {
                        ConnectMode::Gateway if !profile.gateway.trim().is_empty() => {
                            profile.gateway.trim()
                        }
                        _ => profile.portal.trim(),
                    };
                    let host_summary = if host.is_empty() { "No server" } else { host };
                    let summary = format!("{} · {}", host_summary, ui::mode_label(profile.mode));
                    let selected = !no_profile && profile.name == active;
                    (profile.name.clone(), summary, selected)
                })
                .collect::<Vec<_>>();
            (no_profile, profiles)
        };
        let error = self.profile_popover_error.clone();

        let mut list = div()
            .id("home-profile-list")
            .flex()
            .flex_col()
            .gap(px(3.0))
            .max_h(px(PROFILE_LIST_MAX_HEIGHT))
            .overflow_y_scroll()
            .scrollbar_width(px(5.0))
            .child(self.profile_option(
                "home-profile-none".into(),
                "No profile".to_string(),
                "Use current address & mode".to_string(),
                no_profile,
                None,
                cx,
            ))
            .child(
                div()
                    .my(px(2.0))
                    .mx(px(4.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            );
        if profiles.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child("No saved profiles yet."),
            );
        } else {
            for (index, (name, summary, selected)) in profiles.into_iter().enumerate() {
                let option = self.profile_option(
                    gpui::ElementId::named_usize("home-profile-option", index),
                    name.clone(),
                    summary,
                    selected,
                    Some(name),
                    cx,
                );
                list = list.child(option);
            }
        }

        div()
            .id("home-profile-popover")
            .absolute()
            .bottom(px(PROFILE_POPOVER_BOTTOM))
            .left(px(left))
            .w(px(width))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(14.0), theme::shadow_soft()).blur_radius(px(28.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(list)
            .when(no_profile, |this| {
                this.child(
                    div()
                        .id("home-profile-save-as")
                        .h(px(26.0))
                        .px(px(7.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .rounded(px(6.0))
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::accent_soft()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_no_profile_as_profile(window, cx);
                        }))
                        .child(ui::icon("icons/check.svg", 11.0, theme::accent()))
                        .child("Save as profile"),
                )
            })
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .px(px(8.0))
                        .text_size(px(9.5))
                        .line_height(px(13.0))
                        .text_color(theme::error())
                        .line_clamp(3)
                        .child(error),
                )
            })
            .child(
                div()
                    .my(px(2.0))
                    .mx(px(4.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                div()
                    .id("home-profiles-manage")
                    .h(px(26.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(6.0))
                    .text_size(px(10.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        crate::open_settings_at(
                            cx,
                            this.store.clone(),
                            crate::SettingsSection::Servers,
                        );
                        cx.notify();
                    }))
                    .child(ui::icon(
                        "icons/sliders-horizontal.svg",
                        11.0,
                        theme::muted(),
                    ))
                    .child("Manage profiles…"),
            )
    }
}
