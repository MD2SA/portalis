use super::*;

impl HomeView {
    pub(super) fn status_orb(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.state();
        let action = self.primary_action();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let ring = if neutral {
            theme::muted().alpha(0.38)
        } else {
            tone.alpha(0.55)
        };
        let hover_ring = if neutral {
            theme::accent_line()
        } else {
            tone.alpha(0.75)
        };
        let glow = if neutral {
            theme::shadow_soft()
        } else {
            tone.alpha(0.18)
        };
        let icon_color = if !action.enabled {
            theme::muted().alpha(0.6)
        } else if neutral {
            theme::text().alpha(0.92)
        } else {
            tone
        };

        let vpn_password_prompt = self
            .events
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);
        let title =
            state_title_label_for(state, self.snapshot.auth_cancelling, vpn_password_prompt);
        let label = orb_label(title, action.enabled.then_some(action.label));

        div()
            .id("home-orb")
            .relative()
            .size(px(100.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(px(3.0))
            .border_color(ring)
            .bg(if neutral {
                theme::surface_raised()
            } else {
                tone.alpha(0.10)
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), glow).blur_radius(px(22.0)),
                BoxShadow::new(px(0.0), px(0.0), theme::bg().alpha(0.65))
                    .blur_radius(px(18.0))
                    .inset(),
            ])
            .when(action.enabled, |this| {
                this.a11y_button(label.clone(), true)
                    .cursor_pointer()
                    .hover(move |this| this.border_color(hover_ring))
                    .on_click(cx.listener(Self::on_primary_click))
            })
            .when(!action.enabled, |this| {
                this.a11y_role_label(Role::Status, label)
            })
            .child(ui::icon("icons/power.svg", 30.0, icon_color))
    }

    pub(super) fn state_title(&self) -> Stateful<Div> {
        let state = self.state();
        let color = if state.is_busy()
            || matches!(
                state,
                VpnState::Connected | VpnState::Error | VpnState::NoBackend
            ) {
            state_tone(state)
        } else {
            theme::text()
        };
        let vpn_password_prompt = self
            .events
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.kind == PromptKind::VpnPassword);

        let label =
            state_title_label_for(state, self.snapshot.auth_cancelling, vpn_password_prompt);
        div()
            .id("home-status-title")
            .role(Role::Status)
            .aria_label(status_live_label(label))
            .a11y_live(accesskit::Live::Polite)
            .mt(px(8.0))
            .text_size(px(20.0))
            .line_height(px(24.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(label)
    }

    pub(super) fn details_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-details")
            .role(Role::Button)
            .aria_label("Details")
            .track_focus(&self.details_button_focus)
            .a11y_focus_ring()
            .mt(px(2.0))
            .h(px(20.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .text_size(px(10.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .on_click(cx.listener(|this, _, window, cx| this.open_details(window, cx)))
            .child(ui::icon("icons/activity.svg", 10.0, theme::muted()))
            .child("Details")
    }
}

pub(super) fn orb_label(state_title: &str, action: Option<&str>) -> String {
    match action {
        Some(action) => format!("{state_title}. {action}"),
        None => state_title.to_string(),
    }
}

pub(super) fn status_live_label(state_title: &str) -> String {
    format!("VPN status: {state_title}")
}
