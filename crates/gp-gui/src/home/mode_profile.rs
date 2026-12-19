use super::*;

pub(super) fn mode_label(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    }
}

pub(super) fn mode_icon(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "icons/globe.svg",
        ConnectMode::Gateway => "icons/server.svg",
    }
}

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

    pub(super) fn close_mode_modal(&mut self, cx: &mut Context<Self>) {
        self.mode_modal_open = false;
        self.mode_modal_error = None;
        cx.notify();
    }

    pub(super) fn close_profile_popover(&mut self, cx: &mut Context<Self>) {
        self.profile_popover_open = false;
        self.profile_popover_error = None;
        cx.notify();
    }

    fn open_mode_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_enabled() || !self.commit_dirty_non_empty_address(window, cx) {
            return;
        }
        self.close_overlays();
        self.mode_modal_open = true;
        window.focus(&self.root_focus, cx);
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

    fn select_home_mode(&mut self, mode: ConnectMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.read(cx).connection().mode == mode {
            self.mode_modal_open = false;
            self.mode_modal_error = None;
            window.focus(&self.root_focus, cx);
            cx.notify();
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.set_home_mode(mode);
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
                self.mode_modal_open = false;
                self.mode_modal_error = None;
                window.focus(&self.root_focus, cx);
                cx.notify();
            }
            Err(error) => {
                self.mode_modal_error = Some(error);
                cx.notify();
            }
        }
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

    pub(super) fn mode_pill(
        &self,
        mode: ConnectMode,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text_color = if editing {
            theme::text()
        } else {
            theme::muted().alpha(0.65)
        };
        let icon_color = if editing {
            theme::muted()
        } else {
            theme::muted().alpha(0.5)
        };

        div()
            .id("home-mode-pill")
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if editing {
                theme::border()
            } else {
                theme::border().alpha(0.6)
            })
            .bg(theme::surface())
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(text_color)
            .when(editing, |this| {
                this.cursor_pointer()
                    .hover(|this| {
                        this.border_color(theme::accent_line())
                            .bg(theme::surface_raised())
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_mode_modal(window, cx);
                    }))
            })
            .child(ui::icon(mode_icon(mode), 11.0, icon_color))
            .child(mode_label(mode))
            .child(ui::icon("icons/chevron-down.svg", 10.0, icon_color))
    }

    fn mode_option(
        &self,
        mode: ConnectMode,
        current: ConnectMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_selected = mode == current;
        let id = match mode {
            ConnectMode::Portal => "home-mode-portal",
            ConnectMode::Gateway => "home-mode-gateway",
        };
        let title = match mode {
            ConnectMode::Portal => "Portal Server",
            ConnectMode::Gateway => "Gateway Server",
        };
        let subtitle = match mode {
            ConnectMode::Portal => "Discover gateways automatically",
            ConnectMode::Gateway => "Connect directly to a gateway",
        };
        let glyph_color = if is_selected {
            theme::accent()
        } else {
            theme::muted()
        };
        let title_color = if is_selected {
            theme::accent()
        } else {
            theme::text()
        };

        div()
            .id(id)
            .w_full()
            .p(px(10.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(if is_selected {
                theme::accent_line()
            } else {
                theme::border().alpha(0.55)
            })
            .bg(if is_selected {
                theme::accent_soft()
            } else {
                theme::bg()
            })
            .cursor_pointer()
            .when(!is_selected, |this| {
                this.hover(|this| this.bg(theme::surface_raised()))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_home_mode(mode, window, cx);
            }))
            .child(
                div()
                    .size(px(30.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .when(is_selected, |this| this.bg(theme::accent_soft()))
                    .when(!is_selected, |this| this.bg(theme::surface_raised()))
                    .child(ui::icon(mode_icon(mode), 15.0, glyph_color)),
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
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(14.0))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .size(px(16.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_selected, |this| {
                        this.child(ui::icon("icons/check.svg", 14.0, theme::accent()))
                    }),
            )
    }

    pub(super) fn mode_modal(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.store.read(cx).connection().mode;
        let error = self.mode_modal_error.clone();

        div()
            .id("mode-modal-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.66))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_mode_modal(cx);
            }))
            .child(
                div()
                    .id("mode-modal-card")
                    .w(px(304.0))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .shadow(vec![
                        BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft())
                            .blur_radius(px(36.0)),
                        BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
                    ])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("Connect as"),
                            )
                            .child(
                                div()
                                    .id("mode-modal-close")
                                    .size(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_mode_modal(cx);
                                    }))
                                    .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                            ),
                    )
                    .child(self.mode_option(ConnectMode::Portal, current, cx))
                    .child(self.mode_option(ConnectMode::Gateway, current, cx))
                    .when_some(error, |this, error| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .line_height(px(14.0))
                                .text_color(theme::error())
                                .child(error),
                        )
                    }),
            )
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
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(7.0))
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
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(title_color)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(9.5))
                            .line_height(px(13.0))
                            .text_color(theme::muted())
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .size(px(14.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |this| {
                        this.child(ui::icon("icons/check.svg", 13.0, theme::accent()))
                    }),
            )
    }

    pub(super) fn profile_popover(&self, cx: &mut Context<Self>) -> Stateful<Div> {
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
                    let summary = format!("{} · {}", host_summary, mode_label(profile.mode));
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
            .max_h(px(210.0))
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
            .bottom(px(40.0))
            .left(px(20.0))
            .w(px(236.0))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(list)
            .when(no_profile, |this| {
                this.child(
                    div()
                        .id("home-profile-save-as")
                        .h(px(28.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .rounded(px(7.0))
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::accent())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::accent_soft()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_no_profile_as_profile(window, cx);
                        }))
                        .child(ui::icon("icons/check.svg", 12.0, theme::accent()))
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
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(7.0))
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let home = cx.entity();
                        this.close_overlays();
                        crate::open_servers(cx, this.store.clone(), home);
                        cx.notify();
                    }))
                    .child(ui::icon(
                        "icons/sliders-horizontal.svg",
                        12.0,
                        theme::muted(),
                    ))
                    .child("Manage profiles…"),
            )
            .child(
                div()
                    .id("home-servers-manage")
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(7.0))
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_overlays();
                        crate::open_settings(cx, this.store.clone());
                        cx.notify();
                    }))
                    .child(ui::icon("icons/server.svg", 12.0, theme::muted()))
                    .child("Manage servers…"),
            )
    }
}
