//! Settings window: visual sidebar plus the real config page.
//!

use gpui::prelude::*;
use gpui::{
    div, px, App, BoxShadow, Context, CursorStyle, Div, Entity, Hsla, KeyDownEvent, MouseButton,
    Render, Stateful, Subscription, TextRun, Window,
};
use portalis_vpn::client::BackendPreference;
use portalis_vpn::config::{
    AuthBrowser, AuthMethod, ClientOs, ConnectMode, CscMode, KnownGateway, OptionField,
};

use crate::config::{ConfigStore, ConnectionDraft, ConnectionField, OptionsDraft};
use crate::text_field::*;
use crate::theme;
use crate::ui;

mod about;
mod chrome;
mod controls;
mod form;
mod pages;
mod session_card;
mod text_field;
use form::*;
use text_field::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsSection {
    General,
    Servers,
    Connection,
    Authentication,
    Hip,
    Tls,
    Privileges,
    About,
}

type Section = SettingsSection;

impl SettingsSection {
    #[allow(dead_code)]
    const ALL: [Section; 8] = [
        Section::General,
        Section::Servers,
        Section::Connection,
        Section::Authentication,
        Section::Hip,
        Section::Tls,
        Section::Privileges,
        Section::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Servers => "Servers",
            Section::Connection => "Connection",
            Section::Authentication => "Authentication",
            Section::Hip => "Host Profile (HIP)",
            Section::Tls => "SSL/TLS",
            Section::Privileges => "Privileges & diagnostics",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "icons/settings.svg",
            Section::Servers => "icons/server.svg",
            Section::Connection => "icons/sliders-horizontal.svg",
            Section::Authentication => "icons/key-round.svg",
            Section::Hip => "icons/shield-check.svg",
            Section::Tls => "icons/lock-keyhole.svg",
            Section::Privileges => "icons/activity.svg",
            Section::About => "icons/info.svg",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Appearance, launch behaviour and session recovery.",
            Section::Servers => "Saved server profiles and which one Home connects with.",
            Section::Connection => "Portal, gateway and tunnel options for this profile.",
            Section::Authentication => "Sign-in method and client identity for this profile.",
            Section::Hip => "Device posture reported to gateways that require it.",
            Section::Tls => "Certificate validation policy for this profile.",
            Section::Privileges => "Administrator access, logs and config file location.",
            Section::About => "Version, links and legal notices.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::General => "nav-general",
            Section::Servers => "nav-servers",
            Section::Connection => "nav-connection",
            Section::Authentication => "nav-authentication",
            Section::Hip => "nav-hip",
            Section::Tls => "nav-tls",
            Section::Privileges => "nav-privileges",
            Section::About => "nav-about",
        }
    }

    fn access(self) -> SectionAccess {
        match self {
            Section::Connection | Section::Authentication | Section::Hip | Section::Tls => {
                SectionAccess::Editable
            }
            Section::General | Section::Servers | Section::Privileges | Section::About => {
                SectionAccess::ReadOnly
            }
        }
    }
}

struct SidebarGroup {
    label: &'static str,
    profile_scoped: bool,
    sections: &'static [Section],
}

const SIDEBAR_GROUPS: [SidebarGroup; 4] = [
    SidebarGroup {
        label: "APP",
        profile_scoped: false,
        sections: &[Section::General, Section::Servers],
    },
    SidebarGroup {
        label: "PROFILE",
        profile_scoped: true,
        sections: &[
            Section::Connection,
            Section::Authentication,
            Section::Hip,
            Section::Tls,
        ],
    },
    SidebarGroup {
        label: "SYSTEM",
        profile_scoped: false,
        sections: &[Section::Privileges],
    },
    SidebarGroup {
        label: "",
        profile_scoped: false,
        sections: &[Section::About],
    },
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SectionAccess {
    Editable,
    ReadOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    Close,
    Reload,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmChoice {
    Stay,
    Discard,
    Save,
}

pub struct SettingsView {
    section: Section,
    store: Entity<ConfigStore>,
    servers: Entity<crate::servers::ServersView>,
    form: ConnectionForm,
    baseline: ConnectionDraft,
    form_revision: u64,
    loaded_profile: String,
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
}

fn profile_identity(store: &ConfigStore) -> String {
    if store.is_no_profile() {
        "no-profile".to_string()
    } else {
        format!("profile:{}", store.profile_display())
    }
}

impl SettingsView {
    pub fn new(
        store: Entity<ConfigStore>,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) -> Self {
        let (baseline, form_revision, loaded_profile) = {
            let store = store.read(cx);
            (
                store.connection(),
                store.revision(),
                profile_identity(store),
            )
        };
        let form = ConnectionForm::from_draft(baseline.clone());
        let store_subscription = cx.observe(&store, |this, store, cx| {
            this.on_store_change(&store, cx);
        });
        let servers = cx.new(|cx| crate::servers::ServersView::new(store.clone(), cx));
        let servers_subscription = cx.observe(&servers, |_, _, cx| cx.notify());
        let mut view = Self {
            section,
            store,
            servers,
            form,
            baseline,
            form_revision,
            loaded_profile,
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
        };
        view.refresh_passwordless(cx);
        view
    }

    pub(crate) fn show_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.pending = None;
        self.feedback = None;
        self.field_error = None;
        cx.notify();
    }

    fn load_form_from_store(&mut self, cx: &App) {
        let (draft, revision, profile) = {
            let store = self.store.read(cx);
            (
                store.connection(),
                store.revision(),
                profile_identity(store),
            )
        };
        self.form.apply_draft(draft.clone());
        self.baseline = draft;
        self.form_revision = revision;
        self.loaded_profile = profile;
    }

    // A dirty form keeps the draft but blocks Save until Reload. Switching
    // profiles in Servers replaces the draft with the newly active profile.
    fn on_store_change(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        if self.syncing_store {
            return;
        }
        let (revision, profile) = {
            let store = store.read(cx);
            (store.revision(), profile_identity(store))
        };
        if profile != self.loaded_profile {
            self.load_form_from_store(cx);
            self.pending = None;
            self.field_error = None;
            self.feedback = None;
            cx.notify();
            return;
        }
        if revision == self.form_revision {
            return;
        }
        if self.is_dirty() {
            self.pending = None;
            self.feedback = Some(Feedback::error(
                "Config changed in another window. Discard before saving.",
            ));
        } else {
            let previous = self.baseline.clone();
            self.load_form_from_store(cx);
            self.pending = None;
            self.field_error = None;
            if self.baseline != previous {
                self.feedback = Some(Feedback::info(
                    "Config changed in another window; the form was refreshed",
                ));
            }
        }
        cx.notify();
    }

    fn is_stale(&self, cx: &App) -> bool {
        self.store.read(cx).revision() != self.form_revision
    }

    fn is_dirty(&self) -> bool {
        self.form.draft() != self.baseline
    }

    pub(crate) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_dirty() {
            self.pending = Some(PendingAction::Close);
            self.feedback = None;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn request_reload(&mut self, cx: &mut Context<Self>) {
        if self.is_dirty() {
            self.pending = Some(PendingAction::Reload);
            self.feedback = None;
            cx.notify();
        } else {
            self.reload(cx);
        }
    }

    fn resolve_confirmation(
        &mut self,
        choice: ConfirmChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.pending.take();
        match choice {
            ConfirmChoice::Stay => {}
            ConfirmChoice::Discard => match pending {
                Some(PendingAction::Close) => {
                    // Drop the draft before closing so a second close request
                    // (for example from the platform) sees a clean form.
                    self.load_form_from_store(cx);
                    window.remove_window();
                }
                Some(PendingAction::Reload) => self.reload(cx),
                None => {}
            },
            ConfirmChoice::Save => {
                if self.save(window, cx) {
                    match pending {
                        Some(PendingAction::Close) => window.remove_window(),
                        Some(PendingAction::Reload) => self.reload(cx),
                        None => {}
                    }
                }
            }
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_stale(cx) {
            self.pending = None;
            self.field_error = None;
            self.feedback = Some(Feedback::error(
                "Config changed in another window. Reload before saving.",
            ));
            cx.notify();
            return false;
        }

        let draft = self.form.draft();
        if let Err(error) = draft.validate_with_files() {
            let field = Field::from_connection_field(error.field);
            // Show the page that holds the field so the highlight is visible.
            self.section = field.section();
            // Keep the typed values, highlight the field and put the caret in it
            // so the blocked save is actionable rather than only a footer line.
            self.field_error = Some(field);
            self.feedback = Some(Feedback::error(error.message));
            self.pending = None;
            let handle = self.form.field(field).focus_handle();
            window.focus(&handle, cx);
            window.play_system_bell();
            cx.notify();
            return false;
        }

        self.syncing_store = true;
        let result = self.store.update(cx, |store, cx| {
            let result = store.save_connection(&draft);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        self.syncing_store = false;
        match result {
            Ok(()) => {
                self.load_form_from_store(cx);
                let (profile, no_profile) = {
                    let store = self.store.read(cx);
                    (store.profile_display().to_string(), store.is_no_profile())
                };
                self.field_error = None;
                self.pending = None;
                let message = if no_profile {
                    "Saved the ad-hoc connection to the portalis config; Home reloaded it"
                        .to_string()
                } else {
                    format!("Saved profile '{profile}' to the portalis config; Home reloaded it")
                };
                self.feedback = Some(Feedback::success(message));
                cx.notify();
                true
            }
            Err(message) => {
                // Keep the window and the typed values so the user can fix the
                // field or retry after a transient write failure.
                self.field_error = None;
                self.pending = None;
                self.feedback = Some(Feedback::error(message));
                cx.notify();
                false
            }
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.syncing_store = true;
        self.store.update(cx, |store, cx| {
            store.reload();
            cx.notify();
        });
        self.syncing_store = false;
        self.load_form_from_store(cx);
        self.pending = None;
        self.field_error = None;
        self.feedback = Some(Feedback::info(
            "Reloaded the config from disk; Home updated",
        ));
        cx.notify();
    }

    fn handle_field_key(
        &mut self,
        field: Field,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.form.field_mut(field).insert(&text);
                    self.feedback = None;
                    self.field_error = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }

        if keystroke.modifiers.alt {
            return;
        }

        let handled = match keystroke.key.as_str() {
            "backspace" => {
                self.form.field_mut(field).backspace();
                true
            }
            "delete" => {
                self.form.field_mut(field).delete();
                true
            }
            "left" => {
                self.form.field_mut(field).move_left();
                true
            }
            "right" => {
                self.form.field_mut(field).move_right();
                true
            }
            "home" => {
                self.form.field_mut(field).cursor = 0;
                true
            }
            "end" => {
                let end = self.form.field_mut(field).value.len();
                self.form.field_mut(field).cursor = end;
                true
            }
            "enter" => {
                self.save(window, cx);
                true
            }
            _ => match keystroke.key_char.as_deref() {
                Some(text) if !text.is_empty() => {
                    self.form.field_mut(field).insert(text);
                    true
                }
                _ => false,
            },
        };

        if handled {
            if keystroke.key != "enter" {
                self.feedback = None;
                self.field_error = None;
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Servers => {
                let servers = self.servers.clone();
                servers.update(cx, |servers, cx| servers.body(cx))
            }
            Section::Connection => self.connection_page(window, cx),
            Section::Authentication => self.authentication_page(window, cx),
            Section::Hip => self.hip_page(window, cx),
            Section::Tls => self.tls_page(cx),
            Section::Privileges => self.privileges_page(cx),
            Section::About => self.about_page(cx),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.form.ensure_focus(cx);
        let servers = self.servers.clone();
        let overlay = servers.update(cx, |servers, cx| servers.overlay(window, cx));

        div()
            .relative()
            .flex()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .child(self.header())
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_y_scroll()
                            .scrollbar_width(px(6.0))
                            .px(px(40.0))
                            .pt(px(22.0))
                            .pb(px(26.0))
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(760.0))
                                    .flex()
                                    .flex_col()
                                    .when_some(self.feedback_banner(), |this, banner| {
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
