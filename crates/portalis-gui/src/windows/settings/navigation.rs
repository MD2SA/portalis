use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SettingsSection {
    General,
    Servers,
    Privileges,
    About,
}

pub(super) type Section = SettingsSection;

impl SettingsSection {
    pub(super) fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Servers => "Servers",
            Section::Privileges => "Privileges & diagnostics",
            Section::About => "About",
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Section::General => "icons/settings.svg",
            Section::Servers => "icons/server.svg",
            Section::Privileges => "icons/activity.svg",
            Section::About => "icons/info.svg",
        }
    }

    pub(super) fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Appearance, launch behaviour and session recovery.",
            Section::Servers => "Your saved servers. Open one to edit it.",
            Section::Privileges => "Backend, administrator access, logs and config location.",
            Section::About => "Version, links, legal notices and support.",
        }
    }

    pub(super) fn id(self) -> &'static str {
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

pub(super) struct SidebarGroup {
    pub(super) label: &'static str,
    pub(super) sections: &'static [Section],
}

pub(super) const SIDEBAR_GROUPS: [SidebarGroup; 3] = [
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
pub(super) enum Navigation {
    List,
    Section(Section),
    Server { name: String, tab: ServerTab },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum PendingAction {
    Close,
    Reload,
    Navigate(Navigation),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfirmChoice {
    Stay,
    Discard,
    Save,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NavigationGuard {
    Proceed,
    Confirm,
}

pub(super) fn navigation_guard(detail_open: bool, dirty: bool) -> NavigationGuard {
    if detail_open && dirty {
        NavigationGuard::Confirm
    } else {
        NavigationGuard::Proceed
    }
}

pub(super) fn can_open_add_dialog(navigation_pending: bool) -> bool {
    !navigation_pending
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct HelpContent {
    pub(super) id: &'static str,
    pub(super) title: &'static str,
    pub(super) body: &'static str,
}

pub(super) const HELP_BACKEND_AUTO: HelpContent = HelpContent {
    id: "help-backend-auto",
    title: "Applies to the gpclient backend only",
    body: "Auto prefers the official GlobalProtect CLI when installed. That CLI ignores these options and Home logs a warning.",
};

pub(super) const HELP_ENCRYPTED_KEYS: HelpContent = HelpContent {
    id: "help-encrypted-keys",
    title: "Password-protected keys are not supported",
    body: "gpclient only takes a key password on its command line, where other users could read it. Use a key without a password, readable only by you (chmod 600).",
};

pub(super) const HELP_CUSTOM_CA: HelpContent = HelpContent {
    id: "help-custom-ca",
    title: "Custom CA bundle",
    body: "gpclient has no option for a custom CA. Add your organization's CA to the system trust store, for example with trust anchor or update-ca-certificates.",
};

pub(super) fn toggle_help(current: Option<&'static str>, id: &'static str) -> Option<&'static str> {
    if current == Some(id) {
        None
    } else {
        Some(id)
    }
}

impl SettingsView {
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
        servers.update(cx, |servers, cx| {
            servers.open_add_with_organisations(window, cx)
        });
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

    pub(super) fn request_navigation(&mut self, target: Navigation, cx: &mut Context<Self>) {
        if navigation_guard(self.detail.is_some(), self.form_dirty()) == NavigationGuard::Confirm {
            self.pending = Some(PendingAction::Navigate(target));
            self.feedback = None;
            cx.notify();
            return;
        }
        self.feedback = None;
        self.apply_navigation(target, cx);
    }

    pub(super) fn apply_navigation(&mut self, target: Navigation, cx: &mut Context<Self>) {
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

    pub(super) fn load_detail_form(&mut self, name: &str, cx: &App) {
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

    pub(super) fn select_tab(&mut self, tab: ServerTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.field_error = None;
        self.feedback = None;
        self.open_help = None;
        cx.notify();
    }
}
