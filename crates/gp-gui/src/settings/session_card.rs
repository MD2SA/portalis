//! Settings > General "Session" card: opt-in reconnect preferences
//! (`[session]` in the config) and a confirmed "Clear credentials" action.

use gpui::prelude::*;
use gpui::{div, px, Context, Div, Stateful};
use portalis_vpn::backend::BackendSet;
use portalis_vpn::session::SessionSettings;

use super::{Feedback, SettingsView};
use crate::theme;
use crate::ui;

impl SettingsView {
    pub(super) fn session_card(&self, cx: &mut Context<Self>) -> Div {
        let settings = self.store.read(cx).config().session;
        let gpclient = BackendSet::system().gpclient().clone();
        let locations = gpclient.credential_locations();
        let description = if self.clear_confirm {
            "Deletes gpauth/gpclient cached sign-in data for this user. Your browser's SSO session is not touched."
        } else {
            "Remove cached gpauth/gpclient sign-in data so the next connect asks again."
        };

        let clear: Div = if self.clear_confirm {
            div()
                .flex()
                .gap(px(6.0))
                .child(Self::session_button(
                    "session-clear-confirm",
                    "Delete",
                    cx,
                    |this, cx| {
                        this.clear_confirm = false;
                        this.store
                            .update(cx, |store, _| store.request_credential_clear());
                        this.feedback = Some(match gpclient_clear() {
                            Ok(summary) => Feedback::success(format!("Credentials: {summary}")),
                            Err(error) => Feedback::error(format!("Clear credentials: {error}")),
                        });
                        cx.notify();
                    },
                ))
                .child(Self::session_button(
                    "session-clear-cancel",
                    "Keep",
                    cx,
                    |this, cx| {
                        this.clear_confirm = false;
                        cx.notify();
                    },
                ))
        } else {
            div().child(Self::session_button(
                "session-clear",
                "Clear credentials",
                cx,
                |this, cx| {
                    this.clear_confirm = true;
                    cx.notify();
                },
            ))
        };

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "Session",
                "Recovery after drops. Both reconnect options are off by default.",
            ))
            .child(ui::card(vec![
                ui::setting_row(
                    "Auto-reconnect",
                    "Reconnect with backoff (5s to 60s, 5 attempts) after an unexpected drop. Never after you disconnect or cancel.",
                    self.session_toggle("session-auto", settings.auto_reconnect, cx, |s, on| {
                        s.auto_reconnect = on
                    }),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Reconnect on network change / resume",
                    "Reconnect a dropped session when the network returns or the machine wakes (needs gdbus).",
                    self.session_toggle(
                        "session-network",
                        settings.reconnect_on_network_change,
                        cx,
                        |s, on| s.reconnect_on_network_change = on,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row("Clear credentials", description, clear, true)
                    .into_any_element(),
            ]))
            .when(self.clear_confirm, |this| {
                this.child(
                    div()
                        .mt(px(8.0))
                        .text_size(px(10.5))
                        .text_color(theme::muted())
                        .children(locations.into_iter().map(|location| {
                            div().child(format!(
                                "{} — {}",
                                location.path.display(),
                                location.description
                            ))
                        })),
                )
            })
    }

    fn session_toggle(
        &self,
        id: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        apply: fn(&mut SessionSettings, bool),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(24.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(if on { theme::accent() } else { theme::border() })
            .bg(if on {
                theme::accent_soft()
            } else {
                theme::bg()
            })
            .text_size(px(10.5))
            .text_color(if on { theme::accent() } else { theme::muted() })
            .cursor_pointer()
            .child(if on { "On" } else { "Off" })
            .on_click(cx.listener(move |this, _, _, cx| {
                let mut next = this.store.read(cx).config().session;
                apply(&mut next, !on);
                let result = this.store.update(cx, |store, cx| {
                    let result = store.save_session(next);
                    cx.notify();
                    result
                });
                this.feedback = Some(match result {
                    Ok(()) => Feedback::success("Session preference saved"),
                    Err(error) => Feedback::error(error),
                });
                cx.notify();
            }))
    }

    fn session_button(
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        action: fn(&mut SettingsView, &mut Context<SettingsView>),
    ) -> Stateful<Div> {
        div()
            .id(id)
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
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
    }
}

fn gpclient_clear() -> Result<String, String> {
    BackendSet::system()
        .gpclient()
        .clear_credentials()
        .map(|report| report.summary())
        .map_err(|error| error.to_string())
}
