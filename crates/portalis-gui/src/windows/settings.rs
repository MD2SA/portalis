use gpui::prelude::*;
use gpui::{
    accesskit, div, px, App, BoxShadow, ClickEvent, Context, CursorStyle, Div, Entity, FocusHandle,
    Hsla, KeyDownEvent, MouseButton, Render, Role, ScrollHandle, Stateful, Subscription, Window,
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
mod chrome;
mod controls;
mod desktop_card;
mod form;
mod pages;
mod session_card;
use form::*;

const PAGE_PAD_X: f32 = 40.0;
const CONTENT_MAX_WIDTH: f32 = 760.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SettingsSection {
    General,
    Servers,
    Privileges,
    About,
}

type Section = SettingsSection;

impl SettingsSection {
    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Servers => "Servers",
            Section::Privileges => "Privileges & diagnostics",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "icons/settings.svg",
            Section::Servers => "icons/server.svg",
            Section::Privileges => "icons/activity.svg",
            Section::About => "icons/info.svg",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Appearance, launch behaviour and session recovery.",
            Section::Servers => "Your saved servers. Open one to edit it.",
            Section::Privileges => "Backend, administrator access, logs and config location.",
            Section::About => "Version, links and legal notices.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::General => "nav-general",
            Section::Servers => "nav-servers",
            Section::Privileges => "nav-privileges",
            Section::About => "nav-about",
        }
    }

    fn navigation(self) -> Navigation {
        match self {
            Section::Servers => Navigation::List,
            other => Navigation::Section(other),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ServerTab {
    Connection,
    Authentication,
    Hip,
    Tls,
}

impl ServerTab {
    pub(crate) const ALL: [ServerTab; 4] = [
        ServerTab::Connection,
        ServerTab::Authentication,
        ServerTab::Hip,
        ServerTab::Tls,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            ServerTab::Connection => "Connection",
            ServerTab::Authentication => "Authentication",
            ServerTab::Hip => "Host Profile (HIP)",
            ServerTab::Tls => "SSL/TLS",
        }
    }
}

struct SidebarGroup {
    label: &'static str,
    sections: &'static [Section],
}

const SIDEBAR_GROUPS: [SidebarGroup; 3] = [
    SidebarGroup {
        label: "APP",
        sections: &[Section::General, Section::Servers],
    },
    SidebarGroup {
        label: "SYSTEM",
        sections: &[Section::Privileges],
    },
    SidebarGroup {
        label: "",
        sections: &[Section::About],
    },
];

#[derive(Clone, PartialEq, Eq, Debug)]
enum Navigation {
    List,
    Section(Section),
    Server { name: String, tab: ServerTab },
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum PendingAction {
    Close,
    Reload,
    Navigate(Navigation),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmChoice {
    Stay,
    Discard,
    Save,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NavigationGuard {
    Proceed,
    Confirm,
}

fn navigation_guard(detail_open: bool, dirty: bool) -> NavigationGuard {
    if detail_open && dirty {
        NavigationGuard::Confirm
    } else {
        NavigationGuard::Proceed
    }
}

fn can_open_add_dialog(navigation_pending: bool) -> bool {
    !navigation_pending
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct HelpContent {
    id: &'static str,
    title: &'static str,
    body: &'static str,
}

const HELP_BACKEND_AUTO: HelpContent = HelpContent {
    id: "help-backend-auto",
    title: "Applies to the gpclient backend only",
    body: "Auto prefers the official GlobalProtect CLI when installed. That CLI ignores these options and Home logs a warning.",
};

const HELP_ENCRYPTED_KEYS: HelpContent = HelpContent {
    id: "help-encrypted-keys",
    title: "Password-protected keys are not supported",
    body: "gpclient only takes a key password on its command line, where other users could read it. Use a key without a password, readable only by you (chmod 600).",
};

const HELP_CUSTOM_CA: HelpContent = HelpContent {
    id: "help-custom-ca",
    title: "Custom CA bundle",
    body: "gpclient has no option for a custom CA. Add your organization's CA to the system trust store, for example with trust anchor or update-ca-certificates.",
};

fn toggle_help(current: Option<&'static str>, id: &'static str) -> Option<&'static str> {
    if current == Some(id) {
        None
    } else {
        Some(id)
    }
}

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

    pub(crate) fn show_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let target = section.navigation();
        if self.is_current_navigation(&target) {
            return;
        }
        self.request_navigation(target, cx);
    }

    pub(crate) fn open_add_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_navigation(Navigation::List, cx);
        if !can_open_add_dialog(self.pending.is_some()) {
            return;
        }
        let servers = self.servers.clone();
        servers.update(cx, |servers, cx| servers.open_add(window, cx));
    }

    fn is_current_navigation(&self, target: &Navigation) -> bool {
        match target {
            Navigation::List => self.section == Section::Servers && self.detail.is_none(),
            Navigation::Section(section) => self.section == *section && self.detail.is_none(),
            Navigation::Server { name, tab } => {
                self.section == Section::Servers
                    && self.detail.as_deref() == Some(name.as_str())
                    && self.tab == *tab
            }
        }
    }

    pub(crate) fn open_server_detail(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_navigation(
            Navigation::Server {
                name: name.clone(),
                tab: ServerTab::Connection,
            },
            cx,
        );
        if self.detail.as_deref() == Some(name.as_str()) {
            window.focus(&self.server_back_focus, cx);
        }
    }

    pub(super) fn focus_after_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail.is_some() {
            window.focus(&self.server_back_focus, cx);
        } else {
            window.focus(&self.root_focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn server_renamed(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        if self.detail.as_deref() == Some(old) {
            self.detail = Some(new.to_string());
        }
        cx.notify();
    }

    pub(crate) fn server_deleted(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.detail.as_deref() == Some(name) {
            self.feedback = None;
            self.apply_navigation(Navigation::List, cx);
        } else {
            cx.notify();
        }
    }

    fn request_navigation(&mut self, target: Navigation, cx: &mut Context<Self>) {
        if navigation_guard(self.detail.is_some(), self.form_dirty()) == NavigationGuard::Confirm {
            self.pending = Some(PendingAction::Navigate(target));
            self.feedback = None;
            cx.notify();
            return;
        }
        self.feedback = None;
        self.apply_navigation(target, cx);
    }

    fn apply_navigation(&mut self, target: Navigation, cx: &mut Context<Self>) {
        self.pending = None;
        self.field_error = None;
        self.open_help = None;
        match target {
            Navigation::List | Navigation::Section(Section::Servers) => {
                self.section = Section::Servers;
                self.detail = None;
            }
            Navigation::Section(section) => {
                self.section = section;
                self.detail = None;
            }
            Navigation::Server { name, tab } => {
                self.section = Section::Servers;
                self.detail = Some(name.clone());
                self.tab = tab;
                self.load_detail_form(&name, cx);
            }
        }
        cx.notify();
    }

    fn load_detail_form(&mut self, name: &str, cx: &App) {
        let loaded = {
            let store = self.store.read(cx);
            store
                .connection_for(name)
                .map(|draft| (draft, store.revision()))
        };
        let Some((draft, revision)) = loaded else {
            self.section = Section::Servers;
            self.detail = None;
            self.pending = None;
            self.field_error = None;
            return;
        };
        self.form.apply_draft(draft.clone());
        self.baseline = draft;
        self.form_revision = revision;
    }

    fn select_tab(&mut self, tab: ServerTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.field_error = None;
        self.feedback = None;
        self.open_help = None;
        cx.notify();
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

    fn is_stale(&self, cx: &App) -> bool {
        let Some(name) = self.detail.as_deref() else {
            return false;
        };
        let store = self.store.read(cx);
        if store.revision() == self.form_revision {
            return false;
        }
        store
            .connection_for(name)
            .is_none_or(|current| current != self.baseline)
    }

    fn form_dirty(&self) -> bool {
        draft_is_dirty(&self.form, &self.baseline)
    }

    fn is_dirty(&self) -> bool {
        self.detail.is_some() && self.form_dirty()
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
        let mut moved_focus = false;
        match choice {
            ConfirmChoice::Stay => {
                self.focus_after_navigation(window, cx);
                moved_focus = true;
            }
            ConfirmChoice::Discard => match pending {
                Some(PendingAction::Close) => {
                    // Drop the draft before closing so a second close request
                    // (for example from the platform) sees a clean form.
                    self.form.apply_draft(self.baseline.clone());
                    window.remove_window();
                }
                Some(PendingAction::Reload) => {
                    self.reload(cx);
                    self.focus_after_navigation(window, cx);
                    moved_focus = true;
                }
                Some(PendingAction::Navigate(target)) => {
                    self.feedback = None;
                    self.apply_navigation(target, cx);
                    self.focus_after_navigation(window, cx);
                    moved_focus = true;
                }
                None => {}
            },
            ConfirmChoice::Save => {
                if self.save(window, cx) {
                    match pending {
                        Some(PendingAction::Close) => window.remove_window(),
                        Some(PendingAction::Reload) => {
                            self.reload(cx);
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                        Some(PendingAction::Navigate(target)) => {
                            self.apply_navigation(target, cx);
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                        None => {
                            self.focus_after_navigation(window, cx);
                            moved_focus = true;
                        }
                    }
                }
            }
        }
        if !moved_focus {
            cx.notify();
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(name) = self.detail.clone() else {
            return false;
        };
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
            // Show the tab that holds the field so the highlight is visible.
            self.tab = field.tab();
            self.open_help = None;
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
            let result = store.save_connection_for(&name, &draft);
            if result.is_ok() {
                cx.notify();
            }
            result
        });
        self.syncing_store = false;
        match result {
            Ok(()) => {
                self.load_detail_form(&name, cx);
                let (no_profile, active) = {
                    let store = self.store.read(cx);
                    (store.is_no_profile(), store.config().active.clone())
                };
                self.field_error = None;
                self.pending = None;
                let message = if no_profile {
                    format!("Saved '{name}'. Home still uses No profile.")
                } else if active == name {
                    format!("Saved '{name}'. Home is using it.")
                } else {
                    format!("Saved '{name}'. Home still uses '{active}'.")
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
        if let Some(name) = self.detail.clone() {
            self.load_detail_form(&name, cx);
        }
        self.pending = None;
        self.field_error = None;
        self.feedback = Some(Feedback::info("Reloaded the config from disk."));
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

    pub(crate) fn root_focus(&self) -> FocusHandle {
        self.root_focus.clone()
    }

    pub(super) fn focus_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    pub(super) fn close_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_help.take().is_some() {
            let return_focus = self.help_return_focus.take();
            a11y::restore_focus(return_focus, &self.root_focus, window, cx);
            cx.notify();
        }
    }

    fn on_settings_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.servers.read(cx).has_dialog() {
            self.servers.update(cx, |servers, cx| {
                servers.handle_dialog_key(event, window, cx);
            });
            return;
        }
        let trap = self.open_help.map(|_| &self.help_focus);
        if a11y::handle_tab_key(event, trap, window, cx) {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        if self.open_help.is_some() {
            self.close_help(window, cx);
            cx.stop_propagation();
        } else if self.pending.is_some() {
            self.resolve_confirmation(ConfirmChoice::Stay, window, cx);
            cx.stop_propagation();
        }
    }

    fn detail_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let options = ServerTab::ALL.map(|tab| (tab, tab.label()));
        let tabs =
            ui::segmented_tabs_full("server-tab", &options, self.tab, cx, |this, tab, cx| {
                this.select_tab(tab, cx);
            });
        let notice = self.servers.read(cx).current_notice_banner();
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
        let overlay = servers.update(cx, |servers, cx| servers.overlay(window, cx));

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
                            .scrollbar_width(px(6.0))
                            .px(px(PAGE_PAD_X))
                            .pt(px(22.0))
                            .pb(px(26.0))
                            .child(
                                follow_focus(div(), &self.page_scroll)
                                    .w_full()
                                    .max_w(px(CONTENT_MAX_WIDTH))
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
