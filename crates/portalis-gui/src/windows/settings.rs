use gpui::prelude::*;
use gpui::{
    accesskit, div, px, App, BoxShadow, ClickEvent, Context, CursorStyle, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, MouseButton, Render, Role, ScrollHandle, Stateful, Subscription, Task,
    Window,
};
use portalis_core::backend_api::BackendPreference;
use portalis_core::config::{
    AuthBrowser, AuthMethod, ClientOs, ConnectMode, CscMode, KnownGateway, OptionField,
};

use crate::components::a11y::{self, A11yExt};
use crate::components::focus_scroll::follow_focus;
use crate::components::text_field::*;
use crate::components::theme;
use crate::components::ui;
use crate::config_store::{ConfigStore, ConnectionDraft, ConnectionField, OptionsDraft};

mod about;
mod auth_pages;
mod chrome;
mod controls;
mod desktop_card;
mod form;
mod lifecycle;
mod navigation;
mod pages;
mod privileges;
mod session_card;
mod sidebar;
use form::*;
#[cfg(test)]
use navigation::{can_open_add_dialog, navigation_guard, NavigationGuard};
use navigation::{
    toggle_help, ConfirmChoice, HelpContent, Navigation, PendingAction, Section, HELP_BACKEND_AUTO,
    HELP_CUSTOM_CA, HELP_ENCRYPTED_KEYS, SIDEBAR_GROUPS,
};
pub(crate) use navigation::{ServerTab, SettingsSection};

const PAGE_PAD_X: f32 = 40.0;
const SIDEBAR_WIDTH: f32 = 236.0;
const SCROLLBAR_WIDTH: f32 = 6.0;
const CONTENT_MAX_WIDTH: f32 = 760.0;

pub(crate) struct SettingsView {
    section: Section,
    detail: Option<String>,
    tab: ServerTab,
    store: Entity<ConfigStore>,
    servers: Entity<crate::windows::servers::ServersView>,
    form: ConnectionForm,
    baseline: ConnectionDraft,
    form_revision: u64,
    // So its own observer does not mistake the change for an external edit.
    syncing_store: bool,
    _store_subscription: Subscription,
    _servers_subscription: Subscription,
    feedback: Option<Feedback>,
    pending: Option<PendingAction>,
    field_error: Option<Field>,
    clear_confirm: bool,
    passwordless_status: Option<crate::desktop::passwordless::Status>,
    passwordless_checking: bool,
    passwordless_waiting: bool,
    backend_command_copied: bool,
    _home_subscription: Option<Subscription>,
    root_focus: FocusHandle,
    page_scroll: ScrollHandle,
    open_help: Option<&'static str>,
    help_focus: FocusHandle,
    help_return_focus: Option<FocusHandle>,
    session_clear_focus: FocusHandle,
    session_keep_focus: FocusHandle,
    server_back_focus: FocusHandle,
}

impl SettingsView {
    pub(crate) fn new(
        store: Entity<ConfigStore>,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) -> Self {
        let (baseline, form_revision) = {
            let store = store.read(cx);
            (store.connection(), store.revision())
        };
        let form = ConnectionForm::from_draft(baseline.clone());
        let store_subscription = cx.observe(&store, |this, store, cx| {
            this.on_store_change(&store, cx);
        });
        let settings = cx.weak_entity();
        let servers =
            cx.new(|cx| crate::windows::servers::ServersView::new(store.clone(), settings, cx));
        let root_focus = cx.focus_handle();
        let help_focus = cx.focus_handle();
        let session_clear_focus = cx.focus_handle().tab_stop(true);
        let session_keep_focus = cx.focus_handle().tab_stop(true);
        let server_back_focus = cx.focus_handle().tab_stop(true);
        let servers_subscription = cx.observe(&servers, |_, _, cx| cx.notify());
        let home = cx
            .try_global::<crate::HomeHandle>()
            .map(|handle| handle.0.clone());
        let home_subscription = home.map(|home| cx.observe(&home, |_, _, cx| cx.notify()));
        let mut view = Self {
            section,
            detail: None,
            tab: ServerTab::Connection,
            store,
            servers,
            form,
            baseline,
            form_revision,
            syncing_store: false,
            _store_subscription: store_subscription,
            _servers_subscription: servers_subscription,
            feedback: None,
            pending: None,
            field_error: None,
            clear_confirm: false,
            passwordless_status: None,
            passwordless_checking: false,
            passwordless_waiting: false,
            backend_command_copied: false,
            _home_subscription: home_subscription,
            root_focus,
            page_scroll: ScrollHandle::new(),
            open_help: None,
            help_focus,
            help_return_focus: None,
            session_clear_focus,
            session_keep_focus,
            server_back_focus,
        };
        view.refresh_passwordless(cx);
        view
    }

    // A dirty form keeps the draft but blocks Save until Reload. Changes that
    // only affect another profile, or the active selection, leave the draft.
    fn on_store_change(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        if self.syncing_store {
            return;
        }
        let Some(name) = self.detail.clone() else {
            return;
        };
        let (revision, current) = {
            let store = store.read(cx);
            (store.revision(), store.connection_for(&name))
        };
        let Some(current) = current else {
            self.apply_navigation(Navigation::List, cx);
            self.feedback = Some(Feedback::info(format!(
                "Server '{name}' is no longer in the config"
            )));
            cx.notify();
            return;
        };
        if current == self.baseline {
            if self.form_revision != revision {
                self.form_revision = revision;
                cx.notify();
            }
            return;
        }
        if self.form_dirty() {
            self.pending = None;
            self.feedback = Some(Feedback::error(
                "Config changed in another window. Discard before saving.",
            ));
        } else {
            let previous = self.baseline.clone();
            self.form.apply_draft(current.clone());
            self.baseline = current;
            self.form_revision = revision;
            self.pending = None;
            self.field_error = None;
            if self.baseline != previous {
                self.feedback = Some(Feedback::info(
                    "Config changed in another window. The form was refreshed.",
                ));
            }
        }
        cx.notify();
    }

    fn detail_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let options = ServerTab::ALL.map(|tab| (tab, tab.label()));
        let tabs =
            ui::segmented_tabs_full("server-tab", &options, self.tab, cx, |this, tab, cx| {
                this.select_tab(tab, cx);
            });
        let servers = self.servers.clone();
        let notice = servers.update(cx, |servers, cx| servers.notice_banner(cx));
        let content = match self.tab {
            ServerTab::Connection => self.connection_page(window, cx),
            ServerTab::Authentication => self.authentication_page(window, cx),
            ServerTab::Hip => self.hip_page(window, cx),
            ServerTab::Tls => self.tls_page(cx),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .child(tabs)
            .when_some(notice, |this, notice| this.child(notice))
            .child(content)
    }

    fn page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Servers => {
                if self.detail.is_some() {
                    self.detail_page(window, cx)
                } else {
                    let servers = self.servers.clone();
                    servers.update(cx, |servers, cx| servers.body(cx))
                }
            }
            Section::Privileges => self.privileges_page(cx),
            Section::About => self.about_page(cx),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.form.ensure_focus(cx);
        let servers = self.servers.clone();
        let overlay = servers.update(cx, |servers, cx| {
            servers.schedule_notice_dismissal(cx);
            servers.overlay(window, cx)
        });
        self.schedule_feedback_dismissal(cx);

        div()
            .id("settings-root")
            .role(Role::Application)
            .aria_label("Portalis Settings")
            .relative()
            .flex()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_settings_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.open_help.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .child(self.header(cx))
                    .child(
                        div()
                            .id("settings-scroll")
                            .track_scroll(&self.page_scroll)
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .scrollbar_width(px(SCROLLBAR_WIDTH))
                            .px(px(PAGE_PAD_X))
                            .pt(px(22.0))
                            .pb(px(26.0))
                            .child(
                                follow_focus(div(), &self.page_scroll)
                                    .w_full()
                                    .max_w(px(CONTENT_MAX_WIDTH))
                                    .flex()
                                    .flex_col()
                                    .when_some(self.feedback_banner(cx), |this, banner| {
                                        this.child(banner)
                                    })
                                    .child(self.page(window, cx)),
                            ),
                    )
                    .when_some(self.footer(cx), |this, footer| this.child(footer)),
            )
            .when_some(overlay, |this, overlay| this.child(overlay))
    }
}

fn passwordless_feedback(result: Result<(), String>) -> Feedback {
    match result {
        Ok(()) => Feedback::success("Old sudo rule removed"),
        Err(error) => Feedback::error(format!("Remove old sudo rule: {error}")),
    }
}

#[cfg(test)]
mod tests;
