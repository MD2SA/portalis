//! Settings window: visual sidebar plus the real config page.
//!
//! Connection, HIP, Authentication and SSL/TLS edit the active gp-tui profile
//! (or the ad-hoc connection) through the shared [`ConfigStore`]; they share
//! one draft and one Save. Home observes the same store and reloads its worker
//! after a successful save. The other categories are deliberately marked as
//! planned rather than showing mock toggles or buttons.

use gp_tui::client::BackendPreference;
use gp_tui::config::{ClientOs, ConnectMode, KnownGateway, OptionField};
use gpui::prelude::*;
use gpui::{
    div, px, App, BoxShadow, Context, CursorStyle, Div, Entity, FocusHandle, Hsla, KeyDownEvent,
    MouseButton, Render, Stateful, Subscription, TextRun, Window,
};

use crate::config::{ConfigStore, ConnectionDraft, ConnectionField, OptionsDraft};
use crate::theme;
use crate::ui;

mod session_card;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Connection,
    Hip,
    Authentication,
    Tls,
    License,
    About,
}

impl Section {
    const ALL: [Section; 7] = [
        Section::General,
        Section::Connection,
        Section::Hip,
        Section::Authentication,
        Section::Tls,
        Section::License,
        Section::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Connection => "Connection",
            Section::Hip => "Host Profile (HIP)",
            Section::Authentication => "Authentication",
            Section::Tls => "SSL/TLS",
            Section::License => "License",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "icons/settings.svg",
            Section::Connection => "icons/sliders-horizontal.svg",
            Section::Hip => "icons/shield-check.svg",
            Section::Authentication => "icons/key-round.svg",
            Section::Tls => "icons/lock-keyhole.svg",
            Section::License => "icons/scale.svg",
            Section::About => "icons/info.svg",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Section::General => "Appearance, launch behaviour and diagnostics.",
            Section::Connection => {
                "Edit the current connection. Saves go to the same file as the TUI."
            }
            Section::Hip => "Device posture reported to gateways that require it (per profile).",
            Section::Authentication => {
                "Client certificate and reported client version (per profile)."
            }
            Section::Tls => "Certificate validation policy for this profile.",
            Section::License => "Licensing and project affiliation.",
            Section::About => "Version, links and legal notices.",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Section::General => "nav-general",
            Section::Connection => "nav-connection",
            Section::Hip => "nav-hip",
            Section::Authentication => "nav-authentication",
            Section::Tls => "nav-tls",
            Section::License => "nav-license",
            Section::About => "nav-about",
        }
    }

    /// What the persistent sidebar/footer may claim about this category.
    fn access(self) -> SectionAccess {
        match self {
            Section::Connection | Section::Hip | Section::Authentication | Section::Tls => {
                SectionAccess::Editable
            }
            Section::About => SectionAccess::ReadOnly,
            Section::General | Section::License => SectionAccess::Planned,
        }
    }
}

/// Truthful state label for a Settings category. Only the per-profile pages own
/// a real config editor; the planned pages must not look writable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SectionAccess {
    Editable,
    ReadOnly,
    Planned,
}

impl SectionAccess {
    fn sidebar_label(self) -> &'static str {
        match self {
            SectionAccess::Editable => "Real config · editable",
            SectionAccess::ReadOnly => "Read-only in this wave",
            SectionAccess::Planned => "Planned for a later wave",
        }
    }

    fn footer_message(self) -> &'static str {
        match self {
            SectionAccess::Editable => "Profile fields save to the gp-tui config file",
            SectionAccess::ReadOnly => "Read-only in this wave",
            SectionAccess::Planned => {
                "Planned for a later wave · use the TUI until this category is wired"
            }
        }
    }

    fn tone(self) -> Hsla {
        match self {
            SectionAccess::Editable => theme::success(),
            SectionAccess::ReadOnly => theme::muted(),
            SectionAccess::Planned => theme::warning(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Portal,
    Username,
    Gateway,
    HipScript,
    Certificate,
    SslKey,
    ClientVersion,
    Mtu,
    DpdInterval,
    ReconnectTimeout,
    ExtraArgs,
}

impl Field {
    const ALL: [Field; 11] = [
        Field::Portal,
        Field::Username,
        Field::Gateway,
        Field::HipScript,
        Field::Certificate,
        Field::SslKey,
        Field::ClientVersion,
        Field::Mtu,
        Field::DpdInterval,
        Field::ReconnectTimeout,
        Field::ExtraArgs,
    ];

    fn id(self) -> &'static str {
        match self {
            Field::Portal => "connection-portal",
            Field::Username => "connection-user",
            Field::Gateway => "connection-gateway",
            Field::HipScript => "hip-script",
            Field::Certificate => "auth-certificate",
            Field::SslKey => "auth-ssl-key",
            Field::ClientVersion => "auth-client-version",
            Field::Mtu => "openconnect-mtu",
            Field::DpdInterval => "openconnect-dpd",
            Field::ReconnectTimeout => "openconnect-reconnect",
            Field::ExtraArgs => "openconnect-extra-args",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Field::Portal => "vpn.example.com",
            Field::Username => "Optional username",
            Field::Gateway => "Empty uses the portal host",
            Field::HipScript => "Empty uses gpclient's built-in report",
            Field::Certificate => "/path/to/client.p12 or client.pem",
            Field::SslKey => "Only for a PEM certificate",
            Field::ClientVersion => "Backend default, e.g. 6.2.4-49",
            Field::Mtu => "Default",
            Field::DpdInterval => "Server default",
            Field::ReconnectTimeout => "300",
            Field::ExtraArgs => "--disable-ipv6 --local-hostname=host",
        }
    }

    /// Settings page that shows this field, so a validation error can switch
    /// to the page where it is highlighted.
    fn section(self) -> Section {
        match self {
            Field::Portal
            | Field::Username
            | Field::Gateway
            | Field::Mtu
            | Field::DpdInterval
            | Field::ReconnectTimeout
            | Field::ExtraArgs => Section::Connection,
            Field::HipScript => Section::Hip,
            Field::Certificate | Field::SslKey | Field::ClientVersion => Section::Authentication,
        }
    }

    fn from_connection_field(field: ConnectionField) -> Self {
        match field {
            ConnectionField::Portal => Field::Portal,
            ConnectionField::Gateway => Field::Gateway,
            ConnectionField::Option(field) => match field {
                OptionField::HipScript => Field::HipScript,
                OptionField::Certificate => Field::Certificate,
                OptionField::SslKey => Field::SslKey,
                OptionField::ClientVersion => Field::ClientVersion,
                OptionField::Mtu => Field::Mtu,
                OptionField::DpdInterval => Field::DpdInterval,
                OptionField::ReconnectTimeout => Field::ReconnectTimeout,
                OptionField::ExtraArgs => Field::ExtraArgs,
            },
        }
    }
}

const FIELD_TEXT_SIZE: f32 = 11.5;
const FIELD_PAD_X: f32 = 10.0;
const CARET_WIDTH: f32 = 1.5;
const SCROLL_PAD: f32 = 2.0;

/// Horizontal pixel offset for a single-line field so the caret stays visible.
///
/// The offset is positive (text shifts left). When the value fits there is no
/// scroll; otherwise the caret is roughly centred, clamped to the text edges.
fn scroll_offset_for_caret(caret_x: f32, text_width: f32, viewport_width: f32) -> f32 {
    let viewport = viewport_width.max(1.0);
    if text_width + CARET_WIDTH <= viewport {
        return 0.0;
    }

    let max_offset = (text_width + CARET_WIDTH + SCROLL_PAD - viewport).max(0.0);
    let centred = caret_x + CARET_WIDTH * 0.5 - viewport * 0.5;
    centred.clamp(0.0, max_offset)
}

/// Minimal single-line text field built from GPUI 0.3 primitives.
///
/// GPUI ships no widget crate at this version, so the field tracks a focus
/// handle, a byte cursor and the typed value. It supports typing, pasting,
/// backspace/delete and the usual cursor movement keys.
struct TextField {
    value: String,
    cursor: usize,
    focus: Option<FocusHandle>,
}

impl TextField {
    fn new(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
            focus: None,
        }
    }

    fn set(&mut self, value: String) {
        self.cursor = value.len();
        self.value = value;
    }

    fn ensure_focus(&mut self, cx: &App) {
        if self.focus.is_none() {
            self.focus = Some(cx.focus_handle());
        }
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus
            .clone()
            .expect("text field focus handles are created before rendering")
    }

    fn is_focused(&self, window: &Window) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
    }

    fn insert(&mut self, text: &str) {
        let text: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        if text.is_empty() {
            return;
        }

        let cursor = self.cursor.min(self.value.len());
        self.value.insert_str(cursor, &text);
        self.cursor = cursor + text.len();
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let start = self.previous_boundary(self.cursor);
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    fn delete(&mut self) {
        let end = self.next_boundary(self.cursor);
        if end == self.cursor {
            return;
        }
        self.value.replace_range(self.cursor..end, "");
    }

    fn move_left(&mut self) {
        self.cursor = self.previous_boundary(self.cursor);
    }

    fn move_right(&mut self) {
        self.cursor = self.next_boundary(self.cursor);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[..offset]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.value.len());
        self.value[offset..]
            .chars()
            .next()
            .map(|ch| offset + ch.len_utf8())
            .unwrap_or(self.value.len())
    }
}

struct ConnectionForm {
    portal: TextField,
    username: TextField,
    gateway: TextField,
    mode: ConnectMode,
    client_os: ClientOs,
    backend: BackendPreference,
    hip: bool,
    hip_script: TextField,
    certificate: TextField,
    ssl_key: TextField,
    ignore_tls_errors: bool,
    client_version: TextField,
    mtu: TextField,
    dpd_interval: TextField,
    reconnect_timeout: TextField,
    no_dtls: bool,
    extra_args: TextField,
    selected_gateway: String,
}

impl ConnectionForm {
    fn from_draft(draft: ConnectionDraft) -> Self {
        let options = draft.options;
        Self {
            portal: TextField::new(draft.portal),
            username: TextField::new(draft.username),
            gateway: TextField::new(draft.gateway),
            mode: draft.mode,
            client_os: draft.client_os,
            backend: draft.backend,
            hip: options.hip,
            hip_script: TextField::new(options.hip_script),
            certificate: TextField::new(options.certificate),
            ssl_key: TextField::new(options.ssl_key),
            ignore_tls_errors: options.ignore_tls_errors,
            client_version: TextField::new(options.client_version),
            mtu: TextField::new(options.mtu),
            dpd_interval: TextField::new(options.dpd_interval),
            reconnect_timeout: TextField::new(options.reconnect_timeout),
            no_dtls: options.no_dtls,
            extra_args: TextField::new(options.extra_args),
            selected_gateway: options.selected_gateway,
        }
    }

    fn apply_draft(&mut self, draft: ConnectionDraft) {
        let options = draft.options;
        self.portal.set(draft.portal);
        self.username.set(draft.username);
        self.gateway.set(draft.gateway);
        self.mode = draft.mode;
        self.client_os = draft.client_os;
        self.backend = draft.backend;
        self.hip = options.hip;
        self.hip_script.set(options.hip_script);
        self.certificate.set(options.certificate);
        self.ssl_key.set(options.ssl_key);
        self.ignore_tls_errors = options.ignore_tls_errors;
        self.client_version.set(options.client_version);
        self.mtu.set(options.mtu);
        self.dpd_interval.set(options.dpd_interval);
        self.reconnect_timeout.set(options.reconnect_timeout);
        self.no_dtls = options.no_dtls;
        self.extra_args.set(options.extra_args);
        self.selected_gateway = options.selected_gateway;
    }

    fn ensure_focus(&mut self, cx: &App) {
        for field in Field::ALL {
            self.field_mut(field).ensure_focus(cx);
        }
    }

    fn field(&self, field: Field) -> &TextField {
        match field {
            Field::Portal => &self.portal,
            Field::Username => &self.username,
            Field::Gateway => &self.gateway,
            Field::HipScript => &self.hip_script,
            Field::Certificate => &self.certificate,
            Field::SslKey => &self.ssl_key,
            Field::ClientVersion => &self.client_version,
            Field::Mtu => &self.mtu,
            Field::DpdInterval => &self.dpd_interval,
            Field::ReconnectTimeout => &self.reconnect_timeout,
            Field::ExtraArgs => &self.extra_args,
        }
    }

    fn field_mut(&mut self, field: Field) -> &mut TextField {
        match field {
            Field::Portal => &mut self.portal,
            Field::Username => &mut self.username,
            Field::Gateway => &mut self.gateway,
            Field::HipScript => &mut self.hip_script,
            Field::Certificate => &mut self.certificate,
            Field::SslKey => &mut self.ssl_key,
            Field::ClientVersion => &mut self.client_version,
            Field::Mtu => &mut self.mtu,
            Field::DpdInterval => &mut self.dpd_interval,
            Field::ReconnectTimeout => &mut self.reconnect_timeout,
            Field::ExtraArgs => &mut self.extra_args,
        }
    }

    fn draft(&self) -> ConnectionDraft {
        ConnectionDraft {
            portal: self.portal.value.clone(),
            username: self.username.value.clone(),
            gateway: self.gateway.value.clone(),
            mode: self.mode,
            client_os: self.client_os,
            backend: self.backend,
            options: OptionsDraft {
                hip: self.hip,
                hip_script: self.hip_script.value.clone(),
                certificate: self.certificate.value.clone(),
                ssl_key: self.ssl_key.value.clone(),
                ignore_tls_errors: self.ignore_tls_errors,
                client_version: self.client_version.value.clone(),
                mtu: self.mtu.value.clone(),
                dpd_interval: self.dpd_interval.value.clone(),
                reconnect_timeout: self.reconnect_timeout.value.clone(),
                no_dtls: self.no_dtls,
                extra_args: self.extra_args.value.clone(),
                selected_gateway: self.selected_gateway.clone(),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedbackKind {
    Info,
    Success,
    Error,
}

struct Feedback {
    kind: FeedbackKind,
    message: String,
}

impl Feedback {
    fn info(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Info,
            message: message.into(),
        }
    }

    fn success(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Success,
            message: message.into(),
        }
    }

    fn error(message: impl Into<String>) -> Self {
        Self {
            kind: FeedbackKind::Error,
            message: message.into(),
        }
    }

    fn tone(&self) -> Hsla {
        match self.kind {
            FeedbackKind::Info => theme::accent(),
            FeedbackKind::Success => theme::success(),
            FeedbackKind::Error => theme::error(),
        }
    }
}

/// A guarded action that would discard the Connection draft.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingAction {
    Close,
    Reload,
}

/// The three choices in the compact unsaved-changes confirmation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmChoice {
    Stay,
    Discard,
    Save,
}

pub struct SettingsView {
    section: Section,
    /// Shared with Home; never a private copy.
    store: Entity<ConfigStore>,
    form: ConnectionForm,
    /// Store draft the form was loaded from, used for dirty checks independent
    /// of later revisions written from Home or Servers.
    baseline: ConnectionDraft,
    /// Config revision the form currently represents.
    form_revision: u64,
    /// Set while this view writes/reloads the store so its own observer does
    /// not mistake the change for an external edit.
    syncing_store: bool,
    /// Observe Home/Servers changes so the form never saves a stale draft into
    /// a newly selected target.
    _store_subscription: Subscription,
    feedback: Option<Feedback>,
    /// Set when Back/Close or Reload is waiting for the user to resolve a dirty
    /// form. The footer renders the inline Stay / Discard / Save confirmation.
    pending: Option<PendingAction>,
    /// Field highlighted after a validation failure.
    field_error: Option<Field>,
    /// Clear credentials waits for an explicit second click.
    clear_confirm: bool,
}

impl SettingsView {
    pub fn new(store: Entity<ConfigStore>, cx: &mut Context<Self>) -> Self {
        let (baseline, form_revision) = {
            let store = store.read(cx);
            (store.connection(), store.revision())
        };
        let form = ConnectionForm::from_draft(baseline.clone());
        let store_subscription = cx.observe(&store, |this, store, cx| {
            this.on_store_change(&store, cx);
        });
        Self {
            section: Section::General,
            store,
            form,
            baseline,
            form_revision,
            syncing_store: false,
            _store_subscription: store_subscription,
            feedback: None,
            pending: None,
            field_error: None,
            clear_confirm: false,
        }
    }

    /// Reload the form from the shared store and adopt its current revision as
    /// the baseline for dirty and stale checks.
    fn load_form_from_store(&mut self, cx: &App) {
        let (draft, revision) = {
            let store = self.store.read(cx);
            (store.connection(), store.revision())
        };
        self.form.apply_draft(draft.clone());
        self.baseline = draft;
        self.form_revision = revision;
    }

    /// React to config writes from Home or Servers. A clean form refreshes in
    /// place; a dirty form keeps the user's draft but blocks Save until Reload.
    fn on_store_change(&mut self, store: &Entity<ConfigStore>, cx: &mut Context<Self>) {
        if self.syncing_store {
            return;
        }
        let revision = store.read(cx).revision();
        if revision == self.form_revision {
            return;
        }
        if self.is_dirty() {
            self.pending = None;
            self.feedback = Some(Feedback::error(
                "Config changed in another window. Reload before saving.",
            ));
        } else {
            self.load_form_from_store(cx);
            self.pending = None;
            self.field_error = None;
            self.feedback = Some(Feedback::info(
                "Config changed in another window; the form was refreshed",
            ));
        }
        cx.notify();
    }

    fn is_stale(&self, cx: &App) -> bool {
        self.store.read(cx).revision() != self.form_revision
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let access = self.section.access();
        div()
            .w(px(236.0))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .px(px(14.0))
            .pt(px(20.0))
            .pb(px(16.0))
            .border_r_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(6.0))
                    .child(
                        div()
                            .size(px(34.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(9.0))
                            .border_1()
                            .border_color(theme::accent_line())
                            .bg(theme::accent_soft())
                            .child(ui::icon("icons/shield-check.svg", 18.0, theme::accent())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child("gp-tui"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child("Settings"),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(px(20.0))
                    .mx(px(6.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                div()
                    .mt(px(18.0))
                    .mb(px(6.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child("PREFERENCES"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(Section::ALL.into_iter().map(|section| {
                        let active = section == self.section;
                        div()
                            .id(section.id())
                            .relative()
                            .h(px(36.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if active {
                                theme::border()
                            } else {
                                theme::transparent()
                            })
                            .bg(if active {
                                theme::surface_raised()
                            } else {
                                theme::transparent()
                            })
                            .cursor_pointer()
                            .when(!active, |this| this.hover(|this| this.bg(theme::surface())))
                            .child(ui::icon(
                                section.icon(),
                                15.0,
                                if active {
                                    theme::accent()
                                } else {
                                    theme::muted()
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.0))
                                    .font_weight(if active {
                                        gpui::FontWeight::MEDIUM
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        theme::text()
                                    } else {
                                        theme::muted()
                                    })
                                    .child(section.label()),
                            )
                            .when(active, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(8.0))
                                        .h(px(20.0))
                                        .w(px(2.0))
                                        .rounded_full()
                                        .bg(theme::accent()),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.section = section;
                                this.pending = None;
                                this.feedback = None;
                                this.field_error = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    })),
            )
            .child(div().flex_1())
            .child(div().mx(px(6.0)).h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .mt(px(12.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(ui::dot(5.0, access.tone()))
                    .child(access.sidebar_label()),
            )
            .child(
                div()
                    .mt(px(7.0))
                    .px(px(8.0))
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child(format!("gp-tui {} · MIT", gp_tui::VERSION)),
            )
    }

    fn status_badge(&self) -> Div {
        match self.section {
            Section::Connection | Section::Hip | Section::Authentication | Section::Tls => div()
                .mt(px(5.0))
                .h(px(25.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(theme::accent_line())
                .bg(theme::accent_soft())
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::accent())
                .child(ui::icon(
                    "icons/sliders-horizontal.svg",
                    11.0,
                    theme::accent(),
                ))
                .child("Editable config"),
            Section::About => div()
                .mt(px(5.0))
                .h(px(25.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded_full()
                .border_1()
                .border_color(theme::success().alpha(0.28))
                .bg(theme::success_soft())
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::success())
                .child(ui::icon("icons/check.svg", 11.0, theme::success()))
                .child("MIT licensed"),
            _ => ui::coming_pill("Next wave").mt(px(5.0)),
        }
    }

    fn header(&self) -> Div {
        div()
            .flex_none()
            .px(px(40.0))
            .pt(px(26.0))
            .pb(px(18.0))
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(22.0))
                            .line_height(px(28.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(self.section.label()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(self.section.subtitle()),
                    ),
            )
            .child(div().flex_none().child(self.status_badge()))
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        if let Some(action) = self.pending {
            return self.confirm_footer(action, cx);
        }

        let (tone, message) = self.footer_status(cx);
        let mut actions = div().flex().flex_none().items_center().gap(px(8.0));

        let editable = self.section.access() == SectionAccess::Editable;
        if editable {
            actions = actions
                .child(self.reload_button(cx))
                .child(self.save_button(cx));
        }
        actions = actions.child(self.back_button(!editable, cx));

        div()
            .flex_none()
            .h(px(62.0))
            .px(px(40.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::dot(5.0, tone))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .line_clamp(2)
                            .text_color(tone)
                            .child(message),
                    ),
            )
            .child(actions)
    }

    /// Compact inline confirmation that replaces the normal footer actions when
    /// Back/Close or Reload would drop a dirty Connection draft.
    fn confirm_footer(&self, action: PendingAction, cx: &mut Context<Self>) -> Div {
        let message = match action {
            PendingAction::Close => {
                "Unsaved connection changes. Save or discard them before closing Settings."
            }
            PendingAction::Reload => {
                "Unsaved connection changes. Save or discard them before reloading from disk."
            }
        };

        let stay = self
            .confirm_button("settings-stay", "Stay", ConfirmChoice::Stay, cx)
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_color(theme::text())
            .hover(|this| this.bg(theme::surface_raised()));

        let discard = self
            .confirm_button("settings-discard", "Discard", ConfirmChoice::Discard, cx)
            .border_1()
            .border_color(theme::error().alpha(0.55))
            .bg(theme::error_soft())
            .text_color(theme::error())
            .hover(|this| this.bg(theme::error().alpha(0.16)));

        let save = self
            .confirm_button(
                "settings-save-confirm",
                "Save changes",
                ConfirmChoice::Save,
                cx,
            )
            .border_1()
            .border_color(theme::accent())
            .bg(theme::accent())
            .text_color(theme::white())
            .hover(|this| this.bg(theme::accent_hover()));

        div()
            .flex_none()
            .h(px(62.0))
            .px(px(40.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .border_t_1()
            .border_color(theme::divider())
            .bg(theme::bg())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(ui::dot(5.0, theme::warning()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(10.0))
                            .line_height(px(15.0))
                            .line_clamp(2)
                            .text_color(theme::warning())
                            .child(message),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .child(stay)
                    .child(discard)
                    .child(save),
            )
    }

    fn confirm_button(
        &self,
        id: &'static str,
        label: &'static str,
        choice: ConfirmChoice,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(28.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.resolve_confirmation(choice, window, cx);
            }))
    }

    fn footer_status(&self, cx: &Context<Self>) -> (Hsla, String) {
        if let Some(feedback) = &self.feedback {
            return (feedback.tone(), feedback.message.clone());
        }

        if self.section.access() == SectionAccess::Editable {
            if self.is_stale(cx) {
                return (
                    theme::error(),
                    "Config changed in another window · Reload before saving".to_string(),
                );
            }
            if self.is_dirty() {
                return (
                    theme::warning(),
                    "Unsaved changes · Save to write them or Reload to discard".to_string(),
                );
            }

            let store = self.store.read(cx);
            if let Some(notice) = store.notice() {
                return (theme::warning(), format!("Loaded with a warning: {notice}"));
            }
            let message = if store.is_no_profile() {
                "No saved profile active; fields save to the ad-hoc connection"
            } else {
                "Profile fields save to the gp-tui config file"
            };
            return (theme::muted(), message.to_string());
        }

        (
            theme::muted(),
            self.section.access().footer_message().to_string(),
        )
    }

    fn save_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-save")
            .h(px(32.0))
            .px(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .bg(theme::accent())
            .text_size(px(11.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::white())
            .cursor_pointer()
            .shadow(vec![BoxShadow::new(
                px(0.0),
                px(4.0),
                theme::accent().alpha(0.22),
            )
            .blur_radius(px(14.0))])
            .hover(|this| this.bg(theme::accent_hover()))
            .child("Save changes")
            .on_click(cx.listener(|this, _, window, cx| {
                this.save(window, cx);
            }))
    }

    fn reload_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-reload")
            .h(px(32.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(10.5))
            .text_color(theme::muted())
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
            .child(ui::icon("icons/rotate-ccw.svg", 12.0, theme::muted()))
            .child("Reload")
            .on_click(cx.listener(|this, _, _, cx| this.request_reload(cx)))
    }

    fn back_button(&self, primary: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("settings-close")
            .h(px(32.0))
            .px(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .text_size(px(11.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .cursor_pointer()
            .when(primary, |this| {
                this.border_color(theme::transparent())
                    .bg(theme::accent())
                    .text_color(theme::white())
                    .shadow(vec![BoxShadow::new(
                        px(0.0),
                        px(4.0),
                        theme::accent().alpha(0.22),
                    )
                    .blur_radius(px(14.0))])
                    .hover(|this| this.bg(theme::accent_hover()))
            })
            .when(!primary, |this| {
                this.border_color(theme::border())
                    .bg(theme::surface())
                    .text_color(theme::text())
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .child("Back to Home")
            .on_click(cx.listener(|this, _, window, cx| {
                this.request_close(window, cx);
            }))
    }

    /// True when the visible Connection draft differs from the draft loaded at
    /// the form's current baseline revision.
    fn is_dirty(&self) -> bool {
        self.form.draft() != self.baseline
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.allow_close(cx) {
            window.remove_window();
        }
    }

    /// Close guard shared by the Back button and the platform close request.
    /// Returning `false` keeps the window open with the inline confirmation.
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

    /// Save the Connection draft. Returns whether the store accepted it so a
    /// caller can continue a pending Close/Reload only after a successful write.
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
                // Notify Home's observer with the new revision.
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
                    "Saved the ad-hoc connection to the gp-tui config; Home reloaded it".to_string()
                } else {
                    format!("Saved profile '{profile}' to the gp-tui config; Home reloaded it")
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

    fn general_page(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Desktop preferences",
                        "The shell is ready; these controls arrive with their backing features.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Appearance",
                            "The GPUI shell currently uses the fixed dark palette.",
                            ui::read_only_value("Dark", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Launch & Resume",
                            "Start in background, connect on launch and reconnect on wake.",
                            ui::coming_pill("Next wave"),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Diagnostics",
                            "Log level, log viewer and export live with the Logs page.",
                            ui::coming_pill("Next wave"),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/info.svg", 16.0, theme::accent()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Only Connection writes config in this wave"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "Connection edits the current connection through the TUI's config setters. General preferences avoid mock toggles until the global settings layer exists.",
                                    ),
                            ),
                    ),
            )
    }

    fn connection_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (profile, notice) = {
            let store = self.store.read(cx);
            (
                store.profile_display().to_string(),
                store.notice().map(str::to_string),
            )
        };
        let mode = self.form.mode;
        let client_os = self.form.client_os;
        let backend = self.form.backend;

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .when_some(notice, |this, notice| {
                this.child(self.notice_banner(notice))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Current connection",
                        "Edits save to the same config file the TUI reads.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Profile",
                            "The active saved profile, or No profile for an ad-hoc connection.",
                            ui::read_only_value(profile, 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Portal",
                            "Portal host used in Portal mode.",
                            self.field_control(Field::Portal, 360.0, window, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "User",
                            "Optional username passed to the selected backend.",
                            self.text_input(Field::Username, 300.0, window, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Mode",
                            "Portal discovers gateways; Gateway connects directly.",
                            self.selector(
                                "connection-mode",
                                &[
                                    (ConnectMode::Portal, "Portal"),
                                    (ConnectMode::Gateway, "Gateway"),
                                ],
                                mode,
                                |this, mode| this.form.mode = mode,
                                cx,
                            ),
                            false,
                        )
                        .into_any_element(),
                        if mode == ConnectMode::Portal {
                            ui::setting_row(
                                "Gateway",
                                "Gateway used after portal sign-in. Gateways appear here once a connection has reported them; Auto tries them in priority order.",
                                self.gateway_picker(cx),
                                false,
                            )
                            .into_any_element()
                        } else {
                            ui::setting_row(
                                "Gateway",
                                "Direct-mode gateway. Empty means the portal host is used.",
                                self.field_control(Field::Gateway, 360.0, window, cx),
                                false,
                            )
                            .into_any_element()
                        },
                        ui::setting_row(
                            "Client OS",
                            "Operating system reported to the gateway.",
                            self.selector(
                                "connection-client-os",
                                &[
                                    (ClientOs::Linux, "Linux"),
                                    (ClientOs::Windows, "Windows"),
                                    (ClientOs::Mac, "Mac"),
                                ],
                                client_os,
                                |this, client_os| this.form.client_os = client_os,
                                cx,
                            ),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Backend",
                            "Backend preference used by gp-tui. Auto prefers the official CLI.",
                            self.selector(
                                "connection-backend",
                                &[
                                    (BackendPreference::Auto, "auto"),
                                    (BackendPreference::Official, "official"),
                                    (BackendPreference::Gpclient, "gpclient"),
                                ],
                                backend,
                                |this, backend| this.form.backend = backend,
                                cx,
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(self.openconnect_card(window, cx))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/info.svg", 16.0, theme::accent()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Saved to the same config as the TUI"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "Save changes updates this page and the HIP, Authentication and SSL/TLS pages on the current connection. Passwords, key passphrases and session data are never stored here. Home reloads the new values immediately, and an active tunnel keeps running.",
                                    ),
                            ),
                    ),
            )
    }

    fn notice_banner(&self, notice: String) -> Div {
        div()
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::warning().alpha(0.30))
            .bg(theme::warning_soft())
            .p(px(14.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(ui::icon("icons/info.svg", 16.0, theme::warning()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child("Config loaded with a warning"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(notice),
                    ),
            )
    }

    fn text_input(
        &self,
        field: Field,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = self.form.field(field);
        let focused = input.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let (before, after) = input.value.split_at(cursor);
        let empty = input.value.is_empty();
        let errored = self.field_error == Some(field);
        let input_handle = input.focus_handle();
        let placeholder = field.placeholder();

        // Keep the caret inside the fixed-width field: shape the value with the
        // same text style the row paints, then shift the line left by the
        // amount that keeps the caret visible. Unfocused fields show their start.
        let viewport_width = (width - FIELD_PAD_X * 2.0).max(1.0);
        let scroll = if focused && !empty {
            let run = TextRun {
                len: input.value.len(),
                font: gpui::font(theme::FONT_UI),
                color: theme::text(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                input.value.clone().into(),
                px(FIELD_TEXT_SIZE),
                &[run],
                None,
            );
            let caret_x: f32 = line.x_for_index(cursor).into();
            scroll_offset_for_caret(caret_x, line.width().into(), viewport_width)
        } else {
            0.0
        };

        let mut content = div()
            .flex()
            .flex_none()
            .items_center()
            .whitespace_nowrap()
            .ml(px(-scroll))
            .text_size(px(FIELD_TEXT_SIZE))
            .text_color(theme::text())
            .child(div().flex_none().child(before.to_string()));

        if focused {
            content = content.child(
                div()
                    .w(px(CARET_WIDTH))
                    .h(px(14.0))
                    .flex_none()
                    .bg(theme::accent()),
            );
        }

        content = content.child(div().flex_none().child(after.to_string()));

        div()
            .id(field.id())
            .w(px(width))
            .h(px(32.0))
            .px(px(FIELD_PAD_X))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(7.0))
            .border_1()
            .border_color(if errored {
                theme::error()
            } else if focused {
                theme::accent()
            } else {
                theme::border()
            })
            .bg(theme::bg())
            .cursor(CursorStyle::IBeam)
            .track_focus(&input_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    let handle = this.form.field(field).focus_handle();
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.handle_field_key(field, event, window, cx);
            }))
            .child(content.when(empty && !focused, |this| {
                this.text_color(theme::muted()).child(placeholder)
            }))
    }

    fn selector<T: Copy + PartialEq + 'static>(
        &self,
        id_prefix: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        apply: fn(&mut SettingsView, T),
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(3.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .children(options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                let active = value == selected;
                div()
                    .id(gpui::ElementId::named_usize(id_prefix, index))
                    .h(px(24.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .when(active, |this| {
                        this.bg(theme::accent_soft()).text_color(theme::accent())
                    })
                    .when(!active, |this| {
                        this.text_color(theme::muted()).hover(|this| {
                            this.bg(theme::surface_raised()).text_color(theme::text())
                        })
                    })
                    .child(*label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.blur(cx);
                        apply(this, value);
                        this.feedback = None;
                        cx.notify();
                    }))
                    .into_any_element()
            }))
    }

    fn coming_page(
        &self,
        glyph: &'static str,
        title: &'static str,
        description: &'static str,
        planned: &[(&'static str, &'static str)],
        note: &'static str,
    ) -> Div {
        let last = planned.len().saturating_sub(1);
        let rows: Vec<gpui::AnyElement> = planned
            .iter()
            .enumerate()
            .map(|(index, (row_title, row_description))| {
                ui::setting_row(
                    row_title,
                    row_description,
                    ui::coming_pill("Planned"),
                    index == last,
                )
                .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(title, description))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .child(
                                div()
                                    .p(px(20.0))
                                    .flex()
                                    .items_start()
                                    .gap(px(14.0))
                                    .border_b_1()
                                    .border_color(theme::divider())
                                    .child(
                                        div()
                                            .size(px(44.0))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(11.0))
                                            .border_1()
                                            .border_color(theme::accent_line())
                                            .bg(theme::accent_soft())
                                            .child(ui::icon(glyph, 22.0, theme::accent())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(px(15.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child("Coming in the next GPUI wave"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .line_height(px(17.0))
                                                    .text_color(theme::muted())
                                                    .child(note),
                                            ),
                                    ),
                            )
                            .children(rows),
                    ),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/clock.svg", 16.0, theme::muted()))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(
                                "Until then, use the existing TUI for this category. No mock controls are shown here.",
                            ),
                    ),
            )
    }

    /// A text field with its validation message directly underneath when it
    /// is the field that blocked the last save.
    fn field_control(
        &self,
        field: Field,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let error = (self.field_error == Some(field))
            .then(|| {
                self.feedback
                    .as_ref()
                    .filter(|feedback| feedback.kind == FeedbackKind::Error)
                    .map(|feedback| feedback.message.clone())
            })
            .flatten();
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.0))
            .child(self.text_input(field, width, window, cx))
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .max_w(px(width))
                        .text_size(px(10.0))
                        .line_height(px(14.0))
                        .text_color(theme::error())
                        .child(error),
                )
            })
    }

    fn toggle(
        &self,
        id_prefix: &'static str,
        value: bool,
        apply: fn(&mut SettingsView, bool),
        cx: &mut Context<Self>,
    ) -> Div {
        self.selector(id_prefix, &[(false, "Off"), (true, "On")], value, apply, cx)
    }

    /// Tinted information box used for scope notes and warnings.
    fn note(&self, tone: Hsla, title: &'static str, body: String) -> Div {
        div()
            .rounded(px(10.0))
            .border_1()
            .border_color(tone.alpha(0.30))
            .bg(tone.alpha(0.08))
            .p(px(14.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(ui::icon("icons/info.svg", 16.0, tone))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(body),
                    ),
            )
    }

    /// Per-profile gpclient options are not applied by the official CLI. Say
    /// so instead of letting the backend ignore them silently.
    fn backend_scope_note(&self) -> Option<Div> {
        match self.form.backend {
            BackendPreference::Gpclient => None,
            BackendPreference::Official => Some(self.note(
                theme::error(),
                "Not supported by this backend",
                "This profile uses the official GlobalProtect CLI, which cannot apply these options. They are saved but ignored, and Home logs a warning on connect. Switch the backend to gpclient on the Connection page to use them.".to_string(),
            )),
            BackendPreference::Auto => Some(self.note(
                theme::warning(),
                "Applies to the gpclient backend only",
                "Auto prefers the official GlobalProtect CLI when it is installed. That backend does not support these options: they are ignored and Home logs a warning on connect.".to_string(),
            )),
        }
    }

    fn editable_page(
        &self,
        heading: (&'static str, &'static str),
        rows: Vec<gpui::AnyElement>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(heading.0, heading.1))
                    .child(ui::card(rows)),
            )
    }

    fn hip_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.editable_page(
            (
                "Host Information Profile",
                "Saved on the current profile and passed to gpclient connect.",
            ),
            vec![
                ui::setting_row(
                    "Send HIP report",
                    "Submit a HIP report when the gateway asks for device posture (--hip).",
                    self.toggle(
                        "hip-enabled",
                        self.form.hip,
                        |this, value| this.form.hip = value,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "HIP script",
                    "Optional custom executable (absolute path). It runs as your user, not root.",
                    self.field_control(Field::HipScript, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ],
        )
    }

    fn authentication_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.editable_page(
            (
                "Client identity",
                "Passed to both gpauth and gpclient for the current profile.",
            ),
            vec![
                ui::setting_row(
                    "Client certificate",
                    "PKCS#12 (.p12/.pfx) bundle or PEM certificate (--certificate).",
                    self.field_control(Field::Certificate, 320.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Private key",
                    "Separate PEM key for a PEM certificate (--sslkey). Leave empty for PKCS#12.",
                    self.field_control(Field::SslKey, 320.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Client version",
                    "GlobalProtect version reported to the server (--client-version).",
                    self.field_control(Field::ClientVersion, 220.0, window, cx),
                    true,
                )
                .into_any_element(),
            ],
        )
        .child(self.note(
            theme::accent(),
            "Encrypted keys are not supported",
            "gpclient only accepts a key passphrase on its command line, where other local users can read it. gp-tui never stores or passes one: use an unencrypted key or a PKCS#12 bundle without a password, readable only by you (chmod 600).".to_string(),
        ))
    }

    fn tls_page(&self, cx: &mut Context<Self>) -> Div {
        let ignoring = self.form.ignore_tls_errors;
        self.editable_page(
            (
                "Certificate validation",
                "Server certificates are verified against the system trust store.",
            ),
            vec![ui::setting_row(
                "Ignore TLS errors",
                "Accept invalid or untrusted server certificates (--ignore-tls-errors). Unsafe.",
                self.toggle(
                    "tls-ignore-errors",
                    ignoring,
                    |this, value| this.form.ignore_tls_errors = value,
                    cx,
                ),
                true,
            )
            .into_any_element()],
        )
        .when(ignoring, |this| {
            this.child(self.note(
                theme::error(),
                "Certificate checks are disabled for this profile",
                "Anyone between you and the server can impersonate the portal or gateway and capture your sign-in. Only use this to diagnose a known server, and turn it off afterwards. gpclient also needs this flag before its connect subcommand, so a sudoers rule limited to \"gpclient connect *\" no longer matches and sudo asks for your password.".to_string(),
            ))
        })
        .child(self.note(
            theme::muted(),
            "Custom CA bundle",
            "gpclient and gpauth have no option for a custom CA bundle. Add your organization's CA to the system trust store instead (for example with trust anchor or update-ca-certificates).".to_string(),
        ))
    }

    /// Portal-mode gateway choice: Auto plus every gateway the backend has
    /// reported for this profile.
    fn gateway_picker(&self, cx: &mut Context<Self>) -> Div {
        let known = self.store.read(cx).known_gateways();
        let selected = self.form.selected_gateway.clone();
        let mut options: Vec<(String, String)> = vec![(String::new(), "Auto select".to_string())];
        options.extend(
            known
                .iter()
                .map(|gateway| (gateway.address.clone(), gateway.label())),
        );
        if !selected.is_empty()
            && !known
                .iter()
                .any(|gateway| gateway.address.eq_ignore_ascii_case(&selected))
        {
            options.push((
                selected.clone(),
                KnownGateway {
                    name: String::new(),
                    address: selected.clone(),
                }
                .label(),
            ));
        }

        div()
            .max_w(px(360.0))
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(4.0))
            .children(
                options
                    .into_iter()
                    .enumerate()
                    .map(|(index, (value, label))| {
                        let active = value.eq_ignore_ascii_case(&selected);
                        div()
                            .id(gpui::ElementId::named_usize(
                                "connection-gateway-choice",
                                index,
                            ))
                            .h(px(26.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(6.0))
                            .border_1()
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(active, |this| {
                                this.border_color(theme::accent_line())
                                    .bg(theme::accent_soft())
                                    .text_color(theme::accent())
                            })
                            .when(!active, |this| {
                                this.border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_color(theme::muted())
                                    .hover(|this| {
                                        this.bg(theme::surface_raised()).text_color(theme::text())
                                    })
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                window.blur(cx);
                                this.form.selected_gateway = value.clone();
                                this.feedback = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn openconnect_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "Tunnel options",
                "OpenConnect settings passed to gpclient connect for this profile. Empty uses the default.",
            ))
            .child(ui::card(vec![
                ui::setting_row(
                    "MTU",
                    "Request this MTU from the server (--mtu, 576–9000).",
                    self.field_control(Field::Mtu, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "DPD interval",
                    "Force dead peer detection every N seconds (--force-dpd).",
                    self.field_control(Field::DpdInterval, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Reconnect timeout",
                    "Give up reconnecting after N seconds (--reconnect-timeout).",
                    self.field_control(Field::ReconnectTimeout, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Disable DTLS",
                    "Use TLS only; no DTLS or ESP (--no-dtls).",
                    self.toggle("openconnect-no-dtls", self.form.no_dtls, |this, value| this.form.no_dtls = value, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Extra arguments",
                    "More gpclient connect options, separated by spaces. Each must start with '-'; write values as --option=value. Passed directly, never through a shell.",
                    self.field_control(Field::ExtraArgs, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ]))
    }

    fn license_page(&self) -> Div {
        self.coming_page(
            "icons/scale.svg",
            "License",
            "Licensing and project affiliation.",
            &[
                (
                    "MIT licence",
                    "gp-tui source is available under the MIT license.",
                ),
                (
                    "Third-party notices",
                    "GPUI (Apache-2.0), Inter (SIL OFL) and Lucide (ISC).",
                ),
                (
                    "Affiliation",
                    "Unofficial community project; no commercial activation.",
                ),
            ],
            "There is no licence key, trial or device activation in gp-tui. The About page carries the legal summary in this wave.",
        )
    }

    fn about_page(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Identity",
                        "Version and build information for this desktop frontend.",
                    ))
                    .child(
                        ui::card(vec![
                            div()
                                .p(px(20.0))
                                .flex()
                                .items_start()
                                .gap(px(14.0))
                                .border_b_1()
                                .border_color(theme::divider())
                                .child(
                                    div()
                                        .size(px(44.0))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(11.0))
                                        .border_1()
                                        .border_color(theme::accent_line())
                                        .bg(theme::accent_soft())
                                        .child(ui::icon(
                                            "icons/shield-check.svg",
                                            22.0,
                                            theme::accent(),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child("gp-tui"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(theme::muted())
                                                .child(format!(
                                                    "v{} · GPUI 0.3 desktop shell",
                                                    gp_tui::VERSION
                                                )),
                                        )
                                        .child(
                                            div()
                                                .mt(px(2.0))
                                                .text_size(px(11.0))
                                                .line_height(px(16.0))
                                                .text_color(theme::muted())
                                                .child(
                                                    "Unofficial GlobalProtect desktop frontend for Linux. Not affiliated with Palo Alto Networks.",
                                                ),
                                        ),
                                )
                                .into_any_element(),
                            ui::setting_row(
                                "License",
                                "The source is available under the MIT license.",
                                div()
                                    .id("about-license")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_size(px(11.5))
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url(
                                            "https://github.com/MD2SA/gp-arch/blob/main/LICENSE",
                                        );
                                    }))
                                    .child(ui::icon(
                                        "icons/external-link.svg",
                                        12.0,
                                        theme::muted(),
                                    ))
                                    .child("MIT License"),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Repository",
                                "Source, releases and the issue tracker.",
                                div()
                                    .id("about-repository")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_size(px(11.5))
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url("https://github.com/MD2SA/gp-arch");
                                    }))
                                    .child(ui::icon(
                                        "icons/external-link.svg",
                                        12.0,
                                        theme::muted(),
                                    ))
                                    .child("Open GitHub"),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Star on GitHub",
                                "If gp-tui is useful, star the repository on GitHub.",
                                div()
                                    .id("about-star-github")
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_size(px(11.5))
                                    .text_color(theme::text())
                                    .cursor_pointer()
                                    .hover(|this| this.bg(theme::surface_raised()))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.open_url("https://github.com/MD2SA/gp-arch");
                                    }))
                                    .child(ui::icon("icons/star.svg", 12.0, theme::muted()))
                                    .child("Star on GitHub"),
                                false,
                            )
                            .into_any_element(),
                            ui::setting_row(
                                "Affiliation",
                                "Unofficial project, not endorsed by Palo Alto Networks.",
                                ui::read_only_value("Community project", 140.0),
                                true,
                            )
                            .into_any_element(),
                        ]),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Built with",
                        "Open-source components used by the GPUI shell.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "GPUI 0.3",
                            "GPU-accelerated interface framework (Apache-2.0).",
                            ui::read_only_value("Apache-2.0", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Inter",
                            "Bundled UI typeface (SIL Open Font License 1.1).",
                            ui::read_only_value("SIL OFL", 120.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Lucide",
                            "Line icons (ISC licence).",
                            ui::read_only_value("ISC", 120.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(
                div()
                    .id("about-website")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme::accent())
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.open_url("https://github.com/MD2SA/gp-arch");
                    }))
                    .child("github.com/MD2SA/gp-arch")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
    }

    fn page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        match self.section {
            Section::General => self.general_page().child(self.session_card(cx)),
            Section::Connection => self.connection_page(window, cx),
            Section::Hip => self.hip_page(window, cx),
            Section::Authentication => self.authentication_page(window, cx),
            Section::Tls => self.tls_page(cx),
            Section::License => self.license_page(),
            Section::About => self.about_page(cx),
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.form.ensure_focus(cx);

        div()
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
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .overflow_y_scroll()
                            .scrollbar_width(px(6.0))
                            .px(px(40.0))
                            .pt(px(22.0))
                            .pb(px(26.0))
                            .child(self.page(window, cx)),
                    )
                    .child(self.footer(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        scroll_offset_for_caret, ConnectionField, Field, Section, SectionAccess, TextField,
        CARET_WIDTH,
    };
    use gp_tui::config::OptionField;

    #[test]
    fn every_option_error_maps_to_a_field_on_its_page() {
        for (option, field, section) in [
            (OptionField::HipScript, Field::HipScript, Section::Hip),
            (
                OptionField::Certificate,
                Field::Certificate,
                Section::Authentication,
            ),
            (OptionField::SslKey, Field::SslKey, Section::Authentication),
            (
                OptionField::ClientVersion,
                Field::ClientVersion,
                Section::Authentication,
            ),
            (OptionField::Mtu, Field::Mtu, Section::Connection),
            (
                OptionField::DpdInterval,
                Field::DpdInterval,
                Section::Connection,
            ),
            (
                OptionField::ReconnectTimeout,
                Field::ReconnectTimeout,
                Section::Connection,
            ),
            (
                OptionField::ExtraArgs,
                Field::ExtraArgs,
                Section::Connection,
            ),
        ] {
            let mapped = Field::from_connection_field(ConnectionField::Option(option));
            assert!(mapped == field);
            assert!(mapped.section() == section);
        }
        assert!(Field::from_connection_field(ConnectionField::Portal) == Field::Portal);
    }

    #[test]
    fn text_field_edits_at_the_cursor() {
        let mut field = TextField::new("ab".to_string());

        field.move_left();
        field.insert("X");
        assert_eq!(field.value, "aXb");
        assert_eq!(field.cursor, 2);

        field.backspace();
        assert_eq!(field.value, "ab");
        assert_eq!(field.cursor, 1);

        field.delete();
        assert_eq!(field.value, "a");
        assert_eq!(field.cursor, 1);

        field.move_left();
        field.backspace();
        assert_eq!(field.value, "a");
        assert_eq!(field.cursor, 0);
    }

    #[test]
    fn text_field_keeps_utf8_boundaries() {
        let mut field = TextField::new("é🙂".to_string());

        field.backspace();
        assert_eq!(field.value, "é");
        assert_eq!(field.cursor, 2);

        field.backspace();
        assert_eq!(field.value, "");
        assert_eq!(field.cursor, 0);

        field.insert("漢");
        assert_eq!(field.value, "漢");
        assert_eq!(field.cursor, 3);
    }

    #[test]
    fn text_field_paste_flattens_control_characters() {
        let mut field = TextField::new(String::new());

        field.insert("a\nb\tc\r");
        assert_eq!(field.value, "a b c ");
        assert_eq!(field.cursor, field.value.len());
    }

    #[test]
    fn text_field_scrolls_to_keep_the_caret_visible() {
        // A value that fits never scrolls, even with the caret at the end.
        assert_eq!(scroll_offset_for_caret(24.0, 24.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(98.0, 98.0, 100.0), 0.0);
        // Cursors near the start keep the leading text in view.
        assert_eq!(scroll_offset_for_caret(0.0, 240.0, 100.0), 0.0);

        // At the end of a long value the caret stays inside the viewport.
        let end = scroll_offset_for_caret(240.0, 240.0, 100.0);
        assert!(end > 0.0, "{end}");
        let visible_caret = 240.0 - end;
        assert!((0.0..=100.0).contains(&visible_caret), "{visible_caret}");
        assert!(visible_caret + CARET_WIDTH <= 100.0, "{visible_caret}");

        // A caret in the middle scrolls less than one at the end.
        let middle = scroll_offset_for_caret(120.0, 240.0, 100.0);
        assert!(middle > 0.0 && middle < end, "{middle}");
        let visible_middle = 120.0 - middle;
        assert!((0.0..=100.0).contains(&visible_middle), "{visible_middle}");
    }

    #[test]
    fn only_profile_pages_advertise_an_editable_config() {
        let editable = [
            Section::Connection,
            Section::Hip,
            Section::Authentication,
            Section::Tls,
        ];
        for section in editable {
            assert_eq!(section.access(), SectionAccess::Editable);
        }
        assert_eq!(
            SectionAccess::Editable.sidebar_label(),
            "Real config · editable"
        );

        for section in Section::ALL {
            if !editable.contains(&section) {
                assert_ne!(section.access(), SectionAccess::Editable);
                assert_ne!(
                    section.access().sidebar_label(),
                    "Real config · editable",
                    "{} must not look editable",
                    section.label()
                );
            }
        }

        assert_eq!(Section::About.access(), SectionAccess::ReadOnly);
        assert_eq!(
            Section::About.access().footer_message(),
            "Read-only in this wave"
        );

        for section in [Section::General, Section::License] {
            assert_eq!(section.access(), SectionAccess::Planned);
            assert_eq!(section.access().sidebar_label(), "Planned for a later wave");
            assert!(section
                .access()
                .footer_message()
                .contains("Planned for a later wave"));
        }
    }
}
