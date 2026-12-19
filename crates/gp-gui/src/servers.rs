//! Server profiles: saved servers, activation and profile CRUD.
//!
//! Rendered inside Settings rather than in its own window.

// Edits are refused while connected (Home's established-tunnel state is observable
// through the shared Home entity); activation applies to the next connection.
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, BoxShadow, Context, CursorStyle, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Stateful, Subscription, TextRun, Window,
};
use portalis_vpn::config::{Config, ConnectMode};

use crate::config::{ConfigStore, LAST_PROFILE_ERROR};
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
    notice: Option<Notice>,
    dialog: Option<Dialog>,
    dialog_focus: FocusHandle,
    _store_subscription: Subscription,
    _home_subscription: Option<Subscription>,
}

impl ServersView {
    pub fn new(store: Entity<ConfigStore>, cx: &mut Context<Self>) -> Self {
        // The store and Home can change while Settings is open: Settings saves,
        // a profile is activated, or the tunnel connects.
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let home = cx
            .try_global::<crate::HomeHandle>()
            .map(|handle| handle.0.clone());
        let home_subscription = home.map(|home| cx.observe(&home, |_, _, cx| cx.notify()));
        let dialog_focus = cx.focus_handle();

        Self {
            store,
            notice: None,
            dialog: None,
            dialog_focus,
            _store_subscription: store_subscription,
            _home_subscription: home_subscription,
        }
    }

    pub(super) fn connected(&self, cx: &App) -> bool {
        cx.try_global::<crate::HomeHandle>()
            .is_some_and(|handle| handle.0.read(cx).is_connected())
    }

    pub(crate) fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if let Some(Dialog::Editor(form)) = self.dialog.as_mut() {
            form.ensure_focus(cx);
        }

        let entries = {
            let store = self.store.read(cx);
            ServerEntry::from_config(store.config())
        };
        let connected = self.connected(cx);
        let notice = self.notice.clone();
        let add = self.add_button("servers-add", connected, cx);

        let list: AnyElement = if entries.is_empty() {
            self.empty_state(connected, cx).into_any_element()
        } else {
            let rows: Vec<AnyElement> = entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| self.row(entry, index, cx).into_any_element())
                .collect();
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(rows)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(16.0))
                            .child(ui::section_heading(
                                "Saved servers",
                                "Select a profile to make it active for the next connection.",
                            ))
                            .child(add),
                    )
                    .when_some(notice, |this, notice| {
                        this.child(Self::notice_banner(&notice))
                    })
                    .child(list),
            )
            .child(self.status_line(connected))
    }

    pub(crate) fn overlay(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(Dialog::Editor(form)) = self.dialog.as_mut() {
            form.ensure_focus(cx);
        }
        self.dialog_overlay(window, cx)
    }
}

#[cfg(test)]
mod tests;
