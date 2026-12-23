use gpui::prelude::*;
use gpui::{div, px, Context, Div, FocusHandle, Stateful, Window};
use portalis_core::backend::BackendSet;

use super::{Feedback, SettingsView};
use crate::components::a11y::A11yExt;
use crate::components::theme;
use crate::components::ui;

impl SettingsView {
    pub(super) fn session_card(&self, cx: &mut Context<Self>) -> Div {
        let settings = self.store.read(cx).config().session;
        let gpclient = BackendSet::system().gpclient().clone();
        let locations = gpclient.credential_locations();
        let description = if self.clear_confirm {
            "Deletes cached gpauth and gpclient sign-in data. Your browser's SSO session stays."
        } else {
            "Forget cached sign-in so the next connect asks again."
        };

        let clear: Div = if self.clear_confirm {
            div()
                .flex()
                .gap(px(6.0))
                .child(Self::session_button(
                    "session-clear-confirm",
                    "Delete",
                    None,
                    cx,
                    |this, window, cx| {
                        this.clear_confirm = false;
                        this.store
                            .update(cx, |store, _| store.request_credential_clear());
                        this.feedback = Some(match gpclient_clear() {
                            Ok(summary) => Feedback::success(format!("Credentials: {summary}")),
                            Err(error) => Feedback::error(format!("Clear credentials: {error}")),
                        });
                        window.focus(&this.session_clear_focus, cx);
                        cx.notify();
                    },
                ))
                .child(Self::session_button(
                    "session-clear-cancel",
                    "Keep",
                    Some(&self.session_keep_focus),
                    cx,
                    |this, window, cx| {
                        this.clear_confirm = false;
                        window.focus(&this.session_clear_focus, cx);
                        cx.notify();
                    },
                ))
        } else {
            div().child(Self::session_button(
                "session-clear",
                "Clear credentials",
                Some(&self.session_clear_focus),
                cx,
                |this, window, cx| {
                    this.clear_confirm = true;
                    window.focus(&this.session_keep_focus, cx);
                    cx.notify();
                },
            ))
        };

        ui::section(
            "Session",
            "Recover automatically after an unexpected drop.",
            vec![
                ui::setting_row(
                    "Auto-reconnect",
                    "Retry after an unexpected drop, never after you disconnect.",
                    self.on_off(
                        "session-auto",
                        settings.auto_reconnect,
                        cx,
                        |this, on, cx| this.save_session_setting(cx, |s| s.auto_reconnect = on),
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Reconnect on network change or resume",
                    "Reconnect when the network returns or the machine wakes.",
                    self.on_off(
                        "session-network",
                        settings.reconnect_on_network_change,
                        cx,
                        |this, on, cx| {
                            this.save_session_setting(cx, |s| s.reconnect_on_network_change = on)
                        },
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row("Clear credentials", description, clear, true).into_any_element(),
            ],
        )
        .when(self.clear_confirm, |this| {
            this.child(
                div()
                    .mt(px(8.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .children(locations.into_iter().map(|location| {
                        div().child(format!(
                            "{}: {}",
                            location.path.display(),
                            location.description
                        ))
                    })),
            )
        })
    }

    fn save_session_setting(
        &mut self,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut portalis_core::session::SessionSettings),
    ) {
        let mut next = self.store.read(cx).config().session;
        apply(&mut next);
        let result = self.store.update(cx, |store, cx| {
            let result = store.save_session(next);
            cx.notify();
            result
        });
        self.feedback = Some(match result {
            Ok(()) => Feedback::success("Session preference saved"),
            Err(error) => Feedback::error(error),
        });
    }

    fn session_button(
        id: &'static str,
        label: &'static str,
        focus: Option<&FocusHandle>,
        cx: &mut Context<Self>,
        action: fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>),
    ) -> Stateful<Div> {
        let button = div()
            .id(id)
            .when_some(focus.cloned(), |this, focus| this.track_focus(&focus))
            .a11y_button(label, true)
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(10.5))
            .text_color(theme::text())
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()))
            .child(label);
        button.on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
    }
}

fn gpclient_clear() -> Result<String, String> {
    BackendSet::system()
        .gpclient()
        .clear_credentials()
        .map(|report| report.summary())
        .map_err(|error| error.to_string())
}
