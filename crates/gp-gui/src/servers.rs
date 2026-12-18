//! Servers window: the saved server profiles, activation and profile CRUD.
//!

// Edits are refused while connected (only Home's established-tunnel flag is observable);
// activation applies to the next connection.
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, BoxShadow, Context, CursorStyle, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Render, Stateful, Subscription, TextRun, Window,
};
use portalis_vpn::config::{Config, ConnectMode};

use crate::config::{ConfigStore, LAST_PROFILE_ERROR};
use crate::home::HomeView;
use crate::text_field::{scroll_offset_for_caret, TextField, CARET_WIDTH};
use crate::theme;
use crate::ui;

mod actions;
mod dialogs;
mod form;
mod list;
mod model;

use form::*;
use model::*;

const CONNECTED_EDIT_NOTICE: &str = "Disconnect before adding, renaming or deleting a server.";

const FIELD_TEXT_SIZE: f32 = 11.5;
const FIELD_PAD_X: f32 = 10.0;
const EDITOR_WIDTH: f32 = 424.0;
const EDITOR_FIELD_WIDTH: f32 = 380.0;

pub struct ServersView {
    store: Entity<ConfigStore>,
    home: Entity<HomeView>,
    notice: Option<Notice>,
    dialog: Option<Dialog>,
    dialog_focus: FocusHandle,
    _store_subscription: Subscription,
    _home_subscription: Subscription,
}

impl ServersView {
    pub fn new(store: Entity<ConfigStore>, home: Entity<HomeView>, cx: &mut Context<Self>) -> Self {
        // Both entities can change while this window is open: Settings saves,
        // another Servers window activates a profile, or the tunnel connects.
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let home_subscription = cx.observe(&home, |_, _, cx| cx.notify());
        let dialog_focus = cx.focus_handle();

        Self {
            store,
            home,
            notice: None,
            dialog: None,
            dialog_focus,
            _store_subscription: store_subscription,
            _home_subscription: home_subscription,
        }
    }
}

impl Render for ServersView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(Dialog::Editor(form)) = self.dialog.as_mut() {
            form.ensure_focus(cx);
        }

        let entries = {
            let store = self.store.read(cx);
            ServerEntry::from_config(store.config())
        };
        let connected = self.home.read(cx).is_connected();
        let notice = self.notice.clone();

        let body: AnyElement = if entries.is_empty() {
            self.empty_state(connected, cx).into_any_element()
        } else {
            let rows: Vec<AnyElement> = entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| self.row(entry, index, cx).into_any_element())
                .collect();

            div()
                .id("servers-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .scrollbar_width(px(6.0))
                .pt(px(14.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .pb(px(4.0))
                        .children(rows),
                )
                .into_any_element()
        };

        let overlay = self.dialog_overlay(window, cx);

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .px(px(20.0))
                    .pt(px(16.0))
                    .pb(px(14.0))
                    .child(self.header(connected, cx))
                    .when_some(notice, |this, notice| {
                        this.child(Self::notice_banner(&notice))
                    })
                    .child(body)
                    .child(self.footer(connected, cx)),
            )
            .when_some(overlay, |this, overlay| this.child(overlay))
    }
}

#[cfg(test)]
mod tests;
