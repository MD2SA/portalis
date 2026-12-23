// Edits are refused while connected (Home's established-tunnel state is observable
// through the shared Home entity); activation applies to the next connection.
use gpui::prelude::*;
use gpui::{
    accesskit, div, px, AnyElement, App, BoxShadow, Context, CursorStyle, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, MouseButton, Role, Stateful, Subscription, Task, WeakEntity, Window,
};
use portalis_core::config::{Config, ConnectMode};

use crate::components::a11y::{self, A11yExt};
use crate::components::auto_dismiss::dismiss_later;
use crate::components::text_field::{
    caret_scroll, TextField, CARET_WIDTH, FIELD_PAD_X, FIELD_TEXT_SIZE,
};
use crate::components::theme;
use crate::components::ui;
use crate::config_store::ConfigStore;

mod actions;
mod dialogs;
mod form;
mod list;
mod model;
mod organisations;

use form::*;
use model::*;

const CONNECTED_EDIT_NOTICE: &str = "Disconnect before adding, renaming or deleting a server.";

const EDITOR_WIDTH: f32 = 424.0;
const EDITOR_FIELD_WIDTH: f32 = 380.0;

pub(crate) struct ServersView {
    store: Entity<ConfigStore>,
    settings: WeakEntity<crate::windows::settings::SettingsView>,
    notice: Option<Notice>,
    dialog: Option<Dialog>,
    dialog_focus: FocusHandle,
    dialog_return_focus: Option<FocusHandle>,
    dialog_cancel_focus: FocusHandle,
    dialog_primary_focus: FocusHandle,
    _store_subscription: Subscription,
    _home_subscription: Option<Subscription>,
}

impl ServersView {
    pub(crate) fn new(
        store: Entity<ConfigStore>,
        settings: WeakEntity<crate::windows::settings::SettingsView>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The store and Home can change while Settings is open: Settings saves,
        // a server is activated, or the tunnel connects.
        let store_subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let home = cx
            .try_global::<crate::HomeHandle>()
            .map(|handle| handle.0.clone());
        let home_subscription = home.map(|home| cx.observe(&home, |_, _, cx| cx.notify()));
        let dialog_focus = cx.focus_handle();
        let dialog_cancel_focus = cx.focus_handle().tab_stop(true);
        let dialog_primary_focus = cx.focus_handle().tab_stop(true);

        Self {
            store,
            settings,
            notice: None,
            dialog: None,
            dialog_focus,
            dialog_return_focus: None,
            dialog_cancel_focus,
            dialog_primary_focus,
            _store_subscription: store_subscription,
            _home_subscription: home_subscription,
        }
    }

    fn connected(&self, cx: &App) -> bool {
        cx.try_global::<crate::HomeHandle>()
            .is_some_and(|handle| handle.0.read(cx).is_connected())
    }

    pub(crate) fn body(&mut self, cx: &mut Context<Self>) -> Div {
        if let Some(Dialog::Editor(form)) = self.dialog.as_mut() {
            form.ensure_focus(cx);
        }

        let (entries, no_profile) = {
            let store = self.store.read(cx);
            (
                ServerEntry::from_config(store.config()),
                store.is_no_profile(),
            )
        };
        let connected = self.connected(cx);
        let notice = self.notice_banner(cx);
        let add = self.add_button("servers-add", connected, cx);
        let unsaved = no_profile.then(|| self.unsaved_connection_row(cx));

        let list: AnyElement = if entries.is_empty() {
            self.empty_state(connected, cx).into_any_element()
        } else {
            let rows: Vec<AnyElement> = entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| self.row(entry, index, cx).into_any_element())
                .collect();
            div()
                .id("servers-list")
                .role(Role::List)
                .aria_label("Saved servers")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(rows)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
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
                                "Select a server to view and edit its settings. Home uses the active server for the next connection.",
                            ).flex_1().min_w(px(0.0)))
                            .child(add),
                    )
                    .when_some(unsaved, |this, unsaved| this.child(unsaved))
                    .when_some(notice, |this, notice| {
                        this.child(notice)
                    })
                    .child(list),
            )
            .child(self.status_line(connected))
    }

    pub(crate) fn schedule_notice_dismissal(&mut self, cx: &mut Context<Self>) {
        if let Some(notice) = self.notice.as_mut() {
            if notice.tone != NoticeTone::Error && notice.dismissal.is_none() {
                notice.dismissal = Some(dismiss_later(cx, |this: &mut Self| this.notice = None));
            }
        }
    }

    pub(crate) fn clear_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice.take().is_some() {
            cx.notify();
        }
    }

    fn unsaved_connection_row(&self, cx: &mut Context<Self>) -> Div {
        let button = div()
            .id("servers-save-manual")
            .h(px(26.0))
            .px(px(10.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::accent_line())
            .bg(theme::accent_soft())
            .text_size(px(10.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::accent())
            .cursor_pointer()
            .a11y_button("Save current connection as a server", true)
            .hover(|this| this.bg(theme::accent().alpha(0.18)))
            .child("Save as server")
            .on_click(cx.listener(|this, _, window, cx| this.save_manual_as_server(window, cx)));

        div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::warning().alpha(0.30))
            .bg(theme::surface())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w(px(170.0))
                    .child(ui::icon("icons/info.svg", 13.0, theme::warning()))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(15.0))
                            .text_color(theme::text())
                            .child("Current connection isn't saved"),
                    ),
            )
            .child(button)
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
