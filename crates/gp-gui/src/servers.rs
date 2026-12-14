//! Servers window: the saved server profiles, activation and profile CRUD.
//!
//! Add, rename and delete write through the shared [`ConfigStore`], so Home and
//! Settings observe the same active profile and the same revision. Validation
//! and last-profile protection live in `ConfigStore`, which in turn uses the
//! TUI's `Config` methods and atomic writer.
//!
//! The TUI refuses profile changes while a tunnel is connected or busy. This
//! window can only observe Home's established-tunnel flag, so editing is
//! refused while connected; the footer states that policy. Activation while
//! connected is allowed and applies to the next connection, as before.

use gp_tui::config::{Config, ConnectMode};
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, BoxShadow, Context, CursorStyle, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Render, Stateful, Subscription, TextRun, Window,
};

use crate::config::{ConfigStore, LAST_PROFILE_ERROR};
use crate::home::HomeView;
use crate::theme;
use crate::ui;

/// Shared refusal copy for profile edits while Home has an established tunnel.
const CONNECTED_EDIT_NOTICE: &str = "Disconnect before adding, renaming or deleting a server.";

const FIELD_TEXT_SIZE: f32 = 11.5;
const FIELD_PAD_X: f32 = 10.0;
const CARET_WIDTH: f32 = 1.5;
const SCROLL_PAD: f32 = 2.0;
const EDITOR_WIDTH: f32 = 424.0;
const EDITOR_FIELD_WIDTH: f32 = 380.0;

/// One saved profile as the list needs it. Kept separate from [`Config`] so the
/// mapping can be tested without a GPUI window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ServerEntry {
    name: String,
    portal: Option<String>,
    mode: ConnectMode,
    backend: String,
    active: bool,
}

impl ServerEntry {
    fn from_config(config: &Config) -> Vec<Self> {
        let no_profile = config.is_no_profile();
        config
            .profiles
            .iter()
            .map(|profile| {
                let portal = profile.portal.trim();
                let backend = profile.backend.trim();
                Self {
                    name: profile.name.clone(),
                    portal: if portal.is_empty() {
                        None
                    } else {
                        Some(portal.to_string())
                    },
                    mode: profile.mode,
                    backend: if backend.is_empty() {
                        "auto".to_string()
                    } else {
                        backend.to_string()
                    },
                    active: !no_profile && profile.name == config.active,
                }
            })
            .collect()
    }
}

fn mode_label(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    }
}

fn mode_icon(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "icons/globe.svg",
        ConnectMode::Gateway => "icons/server.svg",
    }
}

/// Delete confirmation notice; No profile remains current when no saved
/// profile is active.
fn delete_notice(name: &str, active: &str, no_profile: bool) -> String {
    if no_profile {
        format!("Deleted '{name}'. No profile remains active.")
    } else {
        format!("Deleted '{name}'. Active server is now '{active}'.")
    }
}

/// Footer copy shared by the renderer and its tests. Connected and idle use
/// different wording so activation never looks like it reconnected the tunnel
/// and the disconnected editing rule stays visible.
fn footer_message(connected: bool) -> &'static str {
    if connected {
        "Tunnel connected · the new active server is used on the next connection; \
         disconnect to edit servers"
    } else {
        "Activation saves to the gp-tui config and updates Home · use Add, Rename or \
         Delete to edit servers"
    }
}

/// Why a profile edit is refused, if it is. Only an established tunnel is
/// observable through Home; the busy states cannot be read from this window.
fn edit_block_message(connected: bool) -> Option<&'static str> {
    connected.then_some(CONNECTED_EDIT_NOTICE)
}

/// Why deleting a profile is refused. The connected rule wins so the user is
/// never told to add another server when disconnecting is the actual fix.
fn delete_block_message(connected: bool, profile_count: usize) -> Option<&'static str> {
    if let Some(message) = edit_block_message(connected) {
        return Some(message);
    }
    (profile_count <= 1).then_some(LAST_PROFILE_ERROR)
}

/// Validation errors belong to the name field; a failed atomic write does not,
/// because the typed name is still valid and retrying may succeed.
fn name_error(message: &str) -> bool {
    !message.starts_with("Could not save")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeTone {
    Success,
    Info,
    Error,
}

impl NoticeTone {
    fn color(self) -> Hsla {
        match self {
            NoticeTone::Success => theme::success(),
            NoticeTone::Info => theme::accent(),
            NoticeTone::Error => theme::error(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Notice {
    text: String,
    tone: NoticeTone,
}

impl Notice {
    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Success,
        }
    }

    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Info,
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Error,
        }
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormMode {
    Add,
    Rename,
}

impl FormMode {
    fn title(self) -> &'static str {
        match self {
            FormMode::Add => "Add server",
            FormMode::Rename => "Rename server",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            FormMode::Add => "The new profile becomes active and saves to the gp-tui config.",
            FormMode::Rename => "Only the profile name changes; its settings stay as they are.",
        }
    }

    fn submit_label(self) -> &'static str {
        match self {
            FormMode::Add => "Add server",
            FormMode::Rename => "Rename",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorField {
    Name,
    Portal,
}

impl EditorField {
    fn id(self) -> &'static str {
        match self {
            EditorField::Name => "server-editor-name",
            EditorField::Portal => "server-editor-portal",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            EditorField::Name => "Server name",
            EditorField::Portal => "vpn.example.com (optional)",
        }
    }
}

/// Values captured from the form before the shared store validates and writes
/// them. Kept plain so the mapping can be unit tested without a window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProfileDraft {
    mode: FormMode,
    target: String,
    name: String,
    portal: String,
}

struct ProfileForm {
    mode: FormMode,
    /// Existing name for a rename; empty for a new server.
    target: String,
    name: TextField,
    portal: TextField,
    error: Option<String>,
}

impl ProfileForm {
    fn add() -> Self {
        Self {
            mode: FormMode::Add,
            target: String::new(),
            name: TextField::new(String::new()),
            portal: TextField::new(String::new()),
            error: None,
        }
    }

    fn rename(name: &str) -> Self {
        Self {
            mode: FormMode::Rename,
            target: name.to_string(),
            name: TextField::new(name.to_string()),
            portal: TextField::new(String::new()),
            error: None,
        }
    }

    fn ensure_focus(&mut self, cx: &App) {
        self.name.ensure_focus(cx);
        self.portal.ensure_focus(cx);
    }

    fn field(&self, field: EditorField) -> &TextField {
        match field {
            EditorField::Name => &self.name,
            EditorField::Portal => &self.portal,
        }
    }

    fn field_mut(&mut self, field: EditorField) -> &mut TextField {
        match field {
            EditorField::Name => &mut self.name,
            EditorField::Portal => &mut self.portal,
        }
    }

    fn draft(&self) -> ProfileDraft {
        ProfileDraft {
            mode: self.mode,
            target: self.target.clone(),
            name: self.name.value.clone(),
            portal: self.portal.value.clone(),
        }
    }
}

struct DeleteDialog {
    name: String,
    error: Option<String>,
}

enum Dialog {
    Editor(ProfileForm),
    Delete(DeleteDialog),
}

pub struct ServersView {
    /// The same store Home and Settings use; never a private config copy.
    store: Entity<ConfigStore>,
    /// Used only to read whether a tunnel is live, so the footer can explain
    /// that activation applies next time and edits need a disconnect.
    home: Entity<HomeView>,
    notice: Option<Notice>,
    dialog: Option<Dialog>,
    /// Focus target for the delete confirmation, which has no text field.
    dialog_focus: FocusHandle,
    /// Dropping either subscription stops updates from that entity.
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

    /// Persist `name` as the active profile through the shared store. The
    /// current tunnel is left alone; the notice and footer say so explicitly.
    fn activate(&mut self, name: &str, cx: &mut Context<Self>) {
        let current = {
            let store = self.store.read(cx);
            (!store.is_no_profile()).then(|| store.config().active.clone())
        };
        if current.as_deref() == Some(name) {
            self.notice = Some(Notice::info(format!(
                "'{name}' is already the active server."
            )));
            cx.notify();
            return;
        }

        let connected = self.home.read(cx).is_connected();
        let result = self.store.update(cx, |store, cx| {
            let result = store.select_profile(name);
            if result.is_ok() {
                // Notify Home and any other observers with the new revision.
                cx.notify();
            }
            result
        });

        self.notice = Some(match result {
            Ok(()) if connected => Notice::success(format!(
                "Activated '{name}' for the next connection. The live tunnel stays up."
            )),
            Ok(()) => Notice::success(format!(
                "Activated '{name}'. Home uses this server for the next connection."
            )),
            Err(error) => Notice::error(error),
        });
        cx.notify();
    }

    fn editor(&self) -> Option<&ProfileForm> {
        match self.dialog.as_ref()? {
            Dialog::Editor(form) => Some(form),
            Dialog::Delete(_) => None,
        }
    }

    fn editor_mut(&mut self) -> Option<&mut ProfileForm> {
        match self.dialog.as_mut()? {
            Dialog::Editor(form) => Some(form),
            Dialog::Delete(_) => None,
        }
    }

    fn refuse_edit(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.notice = Some(Notice::error(message));
        cx.notify();
    }

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(message) = edit_block_message(self.home.read(cx).is_connected()) {
            self.refuse_edit(message, cx);
            return;
        }

        let mut form = ProfileForm::add();
        form.ensure_focus(cx);
        window.focus(&form.name.focus_handle(), cx);
        self.dialog = Some(Dialog::Editor(form));
        self.notice = None;
        cx.notify();
    }

    fn open_rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(message) = edit_block_message(self.home.read(cx).is_connected()) {
            self.refuse_edit(message, cx);
            return;
        }

        let mut form = ProfileForm::rename(name);
        form.ensure_focus(cx);
        window.focus(&form.name.focus_handle(), cx);
        self.dialog = Some(Dialog::Editor(form));
        self.notice = None;
        cx.notify();
    }

    fn open_delete(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let profile_count = self.store.read(cx).config().profiles.len();
        if let Some(message) =
            delete_block_message(self.home.read(cx).is_connected(), profile_count)
        {
            self.refuse_edit(message, cx);
            return;
        }

        self.dialog = Some(Dialog::Delete(DeleteDialog {
            name: name.to_string(),
            error: None,
        }));
        self.notice = None;
        window.focus(&self.dialog_focus, cx);
        cx.notify();
    }

    fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            window.blur(cx);
            cx.notify();
        }
    }

    fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.editor() else {
            return;
        };
        let draft = form.draft();

        if let Some(message) = edit_block_message(self.home.read(cx).is_connected()) {
            if let Some(form) = self.editor_mut() {
                form.error = Some(message.to_string());
            }
            cx.notify();
            return;
        }

        let result = match draft.mode {
            FormMode::Add => self.store.update(cx, |store, cx| {
                let result = store.add_profile(&draft.name, &draft.portal);
                if result.is_ok() {
                    // Publish the new revision to Home and the other windows.
                    cx.notify();
                }
                result
            }),
            FormMode::Rename => self.store.update(cx, |store, cx| {
                let result = store.rename_profile(&draft.target, &draft.name);
                if result.is_ok() {
                    cx.notify();
                }
                result
            }),
        };

        match result {
            Ok(()) => {
                let message = match draft.mode {
                    FormMode::Add => format!(
                        "Added '{}'. It is now the active server.",
                        draft.name.trim()
                    ),
                    FormMode::Rename => {
                        format!("Renamed '{}' to '{}'.", draft.target, draft.name.trim())
                    }
                };
                self.dialog = None;
                self.notice = Some(Notice::success(message));
                window.blur(cx);
            }
            Err(error) => {
                // Keep the typed values and the dialog open so the user can fix
                // the name or retry after a transient write failure.
                if let Some(form) = self.editor_mut() {
                    form.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Delete(dialog)) = self.dialog.as_ref() else {
            return;
        };
        let name = dialog.name.clone();

        if let Some(message) = edit_block_message(self.home.read(cx).is_connected()) {
            if let Some(Dialog::Delete(dialog)) = self.dialog.as_mut() {
                dialog.error = Some(message.to_string());
            }
            cx.notify();
            return;
        }

        let result = self.store.update(cx, |store, cx| {
            let result = store.delete_profile(&name);
            if result.is_ok() {
                cx.notify();
            }
            result
        });

        match result {
            Ok(()) => {
                let message = {
                    let store = self.store.read(cx);
                    delete_notice(&name, &store.config().active, store.is_no_profile())
                };
                self.dialog = None;
                self.notice = Some(Notice::success(message));
                window.blur(cx);
            }
            Err(error) => {
                if let Some(Dialog::Delete(dialog)) = self.dialog.as_mut() {
                    dialog.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    fn focus_editor_field(
        &mut self,
        field: EditorField,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.editor() else {
            return;
        };
        let next = match (form.mode, field, backwards) {
            (FormMode::Rename, _, _) => EditorField::Name,
            (FormMode::Add, EditorField::Name, true) => EditorField::Name,
            (FormMode::Add, EditorField::Portal, true) => EditorField::Name,
            (FormMode::Add, EditorField::Name, false) => EditorField::Portal,
            (FormMode::Add, EditorField::Portal, false) => EditorField::Name,
        };
        let handle = form.field(next).focus_handle();
        window.focus(&handle, cx);
    }

    fn handle_editor_key(
        &mut self,
        field: EditorField,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;

        if command {
            if keystroke.key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    if let Some(form) = self.editor_mut() {
                        form.field_mut(field).insert(&text);
                        form.error = None;
                    }
                    cx.notify();
                }
                cx.stop_propagation();
            }
            return;
        }

        if keystroke.modifiers.alt {
            return;
        }

        match keystroke.key.as_str() {
            "escape" => {
                self.cancel_dialog(window, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.submit_editor(window, cx);
                cx.stop_propagation();
            }
            "tab" => {
                self.focus_editor_field(field, keystroke.modifiers.shift, window, cx);
                cx.stop_propagation();
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                if let Some(form) = self.editor_mut() {
                    let input = form.field_mut(field);
                    match keystroke.key.as_str() {
                        "backspace" => input.backspace(),
                        "delete" => input.delete(),
                        "left" => input.move_left(),
                        "right" => input.move_right(),
                        "home" => input.cursor = 0,
                        "end" => input.cursor = input.value.len(),
                        _ => {}
                    }
                    form.error = None;
                }
                cx.stop_propagation();
                cx.notify();
            }
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                if let Some(form) = self.editor_mut() {
                    form.field_mut(field).insert(text);
                    form.error = None;
                }
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn handle_delete_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_dialog(window, cx),
            "enter" => self.confirm_delete(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn header(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        let count = self.store.read(cx).config().profiles.len();
        let subtitle = match count {
            0 => "No saved server profiles".to_string(),
            1 => "1 saved server profile".to_string(),
            count => format!("{count} saved server profiles"),
        };

        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .size(px(38.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .child(ui::icon("icons/server.svg", 19.0, theme::accent())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(17.0))
                            .line_height(px(22.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Servers"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(subtitle),
                    ),
            )
            .child(self.add_button("servers-add", connected, cx))
            .child(ui::icon_button(
                "servers-close",
                "icons/x.svg",
                false,
                |_, window, _| window.remove_window(),
            ))
    }

    fn add_button(
        &self,
        id: &'static str,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .h(px(28.0))
            .px(px(10.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .text_size(px(10.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .child("+ Add server")
            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)));

        if connected {
            button = button
                .border_color(theme::border())
                .bg(theme::surface())
                .text_color(theme::muted())
                .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()));
        } else {
            button = button
                .border_color(theme::accent_line())
                .bg(theme::accent_soft())
                .text_color(theme::accent())
                .hover(|this| this.bg(theme::accent().alpha(0.18)));
        }
        button
    }

    fn notice_banner(notice: &Notice) -> Div {
        let tone = notice.tone.color();
        div()
            .mt(px(12.0))
            .px(px(10.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(tone.alpha(0.30))
            .bg(tone.alpha(0.08))
            .text_size(px(10.5))
            .line_height(px(15.0))
            .text_color(tone)
            .child(ui::icon("icons/info.svg", 11.0, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(3)
                    .child(notice.text.clone()),
            )
    }

    fn row(&self, entry: ServerEntry, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let activate_name = entry.name.clone();
        let rename_name = entry.name.clone();
        let delete_name = entry.name.clone();
        let active = entry.active;
        let portal = entry
            .portal
            .clone()
            .unwrap_or_else(|| "No portal".to_string());
        let portal_configured = entry.portal.is_some();

        div()
            .id(("server-row", index))
            .w_full()
            .p(px(13.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(if active {
                theme::accent_line()
            } else {
                theme::border()
            })
            .bg(if active {
                theme::surface_raised()
            } else {
                theme::surface()
            })
            .cursor_pointer()
            .hover(|this| {
                this.bg(theme::surface_raised())
                    .border_color(theme::accent_line())
            })
            .on_click(cx.listener(move |this, _, _, cx| this.activate(&activate_name, cx)))
            .child(active_marker(active))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(entry.name.clone()),
                            )
                            .when(active, |this| this.child(active_chip())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .min_w(px(0.0))
                            .text_size(px(10.5))
                            .text_color(if portal_configured {
                                theme::muted()
                            } else {
                                theme::muted().alpha(0.65)
                            })
                            .child(ui::icon("icons/globe.svg", 11.0, theme::muted().alpha(0.8)))
                            .child(div().truncate().child(portal)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(5.0))
                    .child(mode_pill(entry.mode))
                    .child(backend_pill(&entry.backend))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(Self::row_action(
                                ("server-rename", index),
                                "Rename",
                                false,
                                cx,
                                move |this, window, cx| {
                                    this.open_rename(&rename_name, window, cx);
                                },
                            ))
                            .child(Self::row_action(
                                ("server-delete", index),
                                "Delete",
                                true,
                                cx,
                                move |this, window, cx| {
                                    this.open_delete(&delete_name, window, cx);
                                },
                            )),
                    ),
            )
    }

    fn row_action(
        id: (&'static str, usize),
        label: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut ServersView, &mut Window, &mut Context<ServersView>) + 'static,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .h(px(20.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .text_size(px(9.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::muted())
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                // The row underneath activates on click; an action must not
                // also switch the active profile.
                cx.stop_propagation();
                action(this, window, cx);
            }));

        button = if danger {
            button.hover(|this| this.bg(theme::error_soft()).text_color(theme::error()))
        } else {
            button.hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
        };
        button
    }

    fn empty_state(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(9.0))
            .px(px(46.0))
            .text_center()
            .child(
                div()
                    .size(px(52.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .child(ui::icon("icons/server.svg", 24.0, theme::muted())),
            )
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(13.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("No saved servers yet."),
            )
            .child(
                div()
                    .max_w(px(330.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(theme::muted())
                    .child(
                        "Add a server profile to save it for later, or connect directly \
                         from Home using No profile. New servers become active and are \
                         saved to the same config file as the TUI.",
                    ),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .child(self.add_button("servers-empty-add", connected, cx)),
            )
    }

    fn footer(&self, connected: bool, cx: &mut Context<Self>) -> Div {
        let tone = if connected {
            theme::success()
        } else {
            theme::muted()
        };

        div()
            .mt(px(12.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme::divider())
            .flex()
            .items_center()
            .gap(px(9.0))
            .child(ui::dot(5.0, tone))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(tone)
                    .child(footer_message(connected)),
            )
            .child(
                div()
                    .id("servers-back")
                    .h(px(30.0))
                    .px(px(12.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
                    .on_click(cx.listener(|_, _, window, _| window.remove_window()))
                    .child("Back to Home"),
            )
    }

    fn dialog_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        match self.dialog.as_ref()? {
            Dialog::Editor(form) => Some(self.editor_overlay(form, window, cx)),
            Dialog::Delete(dialog) => Some(self.delete_overlay(dialog, cx)),
        }
    }

    fn modal_shell(content: Div) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::bg().alpha(0.78))
            .child(content)
    }

    fn dialog_card() -> Div {
        div()
            .w(px(EDITOR_WIDTH))
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(18.0), theme::shadow_soft()).blur_radius(px(36.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
    }

    fn dialog_heading(mode: FormMode, title: String, subtitle: &str) -> Div {
        let glyph = match mode {
            FormMode::Add => "icons/server.svg",
            FormMode::Rename => "icons/file-text.svg",
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .size(px(34.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .child(ui::icon(glyph, 17.0, theme::accent())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(15.0))
                            .text_color(theme::muted())
                            .child(subtitle.to_string()),
                    ),
            )
    }

    fn editor_overlay(&self, form: &ProfileForm, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut card = Self::dialog_card().child(Self::dialog_heading(
            form.mode,
            form.mode.title().to_string(),
            form.mode.subtitle(),
        ));

        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(field_label("Server name"))
                .child(self.editor_input(
                    EditorField::Name,
                    form.field(EditorField::Name),
                    form.error.as_deref().is_some_and(name_error),
                    window,
                    cx,
                )),
        );

        if form.mode == FormMode::Add {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(field_label("Portal (optional)"))
                    .child(self.editor_input(
                        EditorField::Portal,
                        form.field(EditorField::Portal),
                        false,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .line_height(px(14.0))
                            .text_color(theme::muted())
                            .child(
                                "Leave empty to configure the portal in Settings. \
                                 https:// is removed when the profile is saved.",
                            ),
                    ),
            );
        }

        if let Some(error) = form.error.clone() {
            card = card.child(error_banner(&error));
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("server-editor-cancel")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::bg())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_dialog(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("server-editor-submit")
                        .h(px(30.0))
                        .px(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .bg(theme::accent())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::accent_hover()))
                        .child(form.mode.submit_label())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_editor(window, cx);
                        })),
                ),
        );

        Self::modal_shell(card)
    }

    fn delete_overlay(&self, dialog: &DeleteDialog, cx: &mut Context<Self>) -> Div {
        let mut card = Self::dialog_card().child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .size(px(34.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(9.0))
                        .border_1()
                        .border_color(theme::error().alpha(0.40))
                        .bg(theme::error_soft())
                        .child(ui::icon("icons/x.svg", 17.0, theme::error())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text())
                                .child(format!("Delete server '{}'?", dialog.name)),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(15.0))
                                .text_color(theme::muted())
                                .child("The profile is removed from the gp-tui config."),
                        ),
                ),
        );

        card = card.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(theme::muted())
                .child(
                    "This cannot be undone unless you add the server again. A live tunnel is \
                     not affected, and at least one server must remain.",
                ),
        );

        if let Some(error) = dialog.error.clone() {
            card = card.child(error_banner(&error));
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("server-delete-cancel")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::bg())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::surface_raised()))
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_dialog(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("server-delete-confirm")
                        .h(px(30.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(theme::error().alpha(0.55))
                        .bg(theme::error_soft())
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::error())
                        .cursor_pointer()
                        .hover(|this| this.bg(theme::error().alpha(0.16)))
                        .child("Delete server")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_delete(window, cx);
                        })),
                ),
        );

        Self::modal_shell(card)
            .track_focus(&self.dialog_focus)
            .on_key_down(cx.listener(|this, event, window, cx| {
                this.handle_delete_key(event, window, cx);
            }))
    }

    fn editor_input(
        &self,
        field: EditorField,
        input: &TextField,
        errored: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = input.is_focused(window);
        let cursor = input.cursor.min(input.value.len());
        let (before, after) = input.value.split_at(cursor);
        let empty = input.value.is_empty();
        let input_handle = input.focus_handle();
        let placeholder = field.placeholder();

        // Keep the caret inside the fixed-width field: shape the value with the
        // same text style the field paints, then shift the line left by the
        // amount that keeps the caret visible. Unfocused fields show their start.
        let viewport_width = (EDITOR_FIELD_WIDTH - FIELD_PAD_X * 2.0).max(1.0);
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
            .w(px(EDITOR_FIELD_WIDTH))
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
                    let Some(form) = this.editor() else {
                        return;
                    };
                    let handle = form.field(field).focus_handle();
                    window.focus(&handle, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event, window, cx| {
                this.handle_editor_key(field, event, window, cx);
            }))
            .child(content.when(empty && !focused, |this| {
                this.text_color(theme::muted()).child(placeholder)
            }))
    }
}

fn field_label(label: &'static str) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::muted())
        .child(label)
}

fn error_banner(message: &str) -> Div {
    div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .gap(px(7.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::error().alpha(0.35))
        .bg(theme::error_soft())
        .text_size(px(10.5))
        .line_height(px(15.0))
        .text_color(theme::error())
        .child(ui::icon("icons/info.svg", 11.0, theme::error()))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .line_clamp(3)
                .child(message.to_string()),
        )
}

fn active_marker(active: bool) -> Div {
    let marker = div()
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full();

    if active {
        marker
            .border_1()
            .border_color(theme::success().alpha(0.45))
            .bg(theme::success_soft())
            .child(ui::icon("icons/check.svg", 12.0, theme::success()))
    } else {
        marker
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .child(ui::dot(5.0, theme::muted().alpha(0.6)))
    }
}

fn active_chip() -> Div {
    div()
        .h(px(18.0))
        .px(px(6.0))
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme::success().alpha(0.35))
        .bg(theme::success_soft())
        .text_size(px(9.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::success())
        .child("Active")
}

fn mode_pill(mode: ConnectMode) -> Div {
    div()
        .h(px(21.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .gap(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .text_size(px(9.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::text())
        .child(ui::icon(mode_icon(mode), 10.0, theme::muted()))
        .child(mode_label(mode))
}

fn backend_pill(backend: &str) -> Div {
    div()
        .h(px(19.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(px(5.0))
        .text_size(px(9.0))
        .text_color(theme::muted())
        .child(format!("backend · {backend}"))
}

impl Render for ServersView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Focus handles are created on first render, before the form paints.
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
mod tests {
    use super::*;
    use gp_tui::config::Profile;

    fn config_with_profiles() -> Config {
        let mut config = Config::default();
        config
            .add_profile("work".to_string(), "vpn.example.com".to_string())
            .unwrap();
        config
            .add_profile("home".to_string(), "https://home.example.com".to_string())
            .unwrap();
        assert!(config.select_profile("work"));
        config
    }

    #[test]
    fn entries_keep_config_order_and_mark_the_active_profile() {
        let entries = ServerEntry::from_config(&config_with_profiles());

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "work");
        assert!(entries[0].active);
        assert_eq!(entries[0].portal.as_deref(), Some("vpn.example.com"));
        assert_eq!(entries[0].mode, ConnectMode::Portal);
        assert_eq!(entries[0].backend, "auto");

        assert_eq!(entries[1].name, "home");
        assert!(!entries[1].active);
        assert_eq!(
            entries[1].portal.as_deref(),
            Some("https://home.example.com")
        );
    }

    #[test]
    fn entries_report_a_missing_portal_and_empty_backend() {
        let mut config = Config::default();
        let mut profile = Profile::new("empty");
        profile.backend = "   ".to_string();
        profile.portal = "  ".to_string();
        config.profiles.push(profile);
        config.active = "empty".to_string();
        config.no_profile = false;

        let entries = ServerEntry::from_config(&config);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].portal, None);
        assert_eq!(entries[0].backend, "auto");
        assert!(entries[0].active);
    }

    #[test]
    fn entries_mark_no_saved_profile_active_in_no_profile_mode() {
        let mut config = config_with_profiles();
        assert!(entries_active(&config) == vec![true, false]);

        config.no_profile = true;
        assert!(config.is_no_profile());
        let entries = ServerEntry::from_config(&config);
        assert!(entries.iter().all(|entry| !entry.active));
    }

    fn entries_active(config: &Config) -> Vec<bool> {
        ServerEntry::from_config(config)
            .into_iter()
            .map(|entry| entry.active)
            .collect()
    }

    #[test]
    fn footer_explains_activation_and_the_disconnect_rule() {
        let connected = footer_message(true);
        assert!(connected.contains("next connection"), "{connected}");
        assert!(
            connected.contains("disconnect to edit servers"),
            "{connected}"
        );
        assert!(!connected.contains("reconnect"), "{connected}");

        let idle = footer_message(false);
        assert!(idle.contains("updates Home"), "{idle}");
        assert!(idle.contains("Add, Rename or Delete"), "{idle}");
    }

    #[test]
    fn delete_notice_reports_no_profile_when_it_is_active() {
        assert_eq!(
            delete_notice("work", "home", true),
            "Deleted 'work'. No profile remains active."
        );
        assert_eq!(
            delete_notice("work", "home", false),
            "Deleted 'work'. Active server is now 'home'."
        );
    }

    #[test]
    fn editing_is_blocked_only_while_connected() {
        assert_eq!(edit_block_message(true), Some(CONNECTED_EDIT_NOTICE));
        assert!(CONNECTED_EDIT_NOTICE.contains("Disconnect"));
        assert_eq!(edit_block_message(false), None);
    }

    #[test]
    fn only_validation_errors_mark_the_name_field() {
        assert!(name_error("Server name cannot be empty."));
        assert!(name_error("Server 'work' already exists."));
        assert!(!name_error("Could not save config: permission denied"));
    }

    #[test]
    fn deleting_is_blocked_for_the_last_profile_and_prefers_the_connected_rule() {
        assert_eq!(
            delete_block_message(false, 1),
            Some(LAST_PROFILE_ERROR),
            "the last profile must stay"
        );
        assert_eq!(delete_block_message(false, 0), Some(LAST_PROFILE_ERROR));
        assert_eq!(delete_block_message(false, 2), None);
        assert_eq!(
            delete_block_message(true, 1),
            Some(CONNECTED_EDIT_NOTICE),
            "disconnecting is the first fix when connected"
        );
    }

    #[test]
    fn add_form_draft_captures_typed_values() {
        let mut form = ProfileForm::add();
        form.name.insert("lab");
        form.portal.insert("https://lab.example.com/");

        let draft = form.draft();

        assert_eq!(draft.mode, FormMode::Add);
        assert_eq!(draft.target, "");
        assert_eq!(draft.name, "lab");
        assert_eq!(draft.portal, "https://lab.example.com/");
    }

    #[test]
    fn rename_form_prefills_target_and_name() {
        let form = ProfileForm::rename("work");
        let draft = form.draft();

        assert_eq!(draft.mode, FormMode::Rename);
        assert_eq!(draft.target, "work");
        assert_eq!(draft.name, "work");
        assert_eq!(draft.portal, "");
        assert!(form.error.is_none());
    }

    #[test]
    fn text_field_edits_at_the_cursor_and_keeps_utf8_boundaries() {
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

        let mut utf8 = TextField::new("é🙂".to_string());
        utf8.backspace();
        assert_eq!(utf8.value, "é");
        assert_eq!(utf8.cursor, 2);
    }

    #[test]
    fn text_field_scrolls_to_keep_the_caret_visible() {
        assert_eq!(scroll_offset_for_caret(24.0, 24.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(98.0, 98.0, 100.0), 0.0);
        assert_eq!(scroll_offset_for_caret(0.0, 240.0, 100.0), 0.0);

        let end = scroll_offset_for_caret(240.0, 240.0, 100.0);
        assert!(end > 0.0, "{end}");
        let visible_caret = 240.0 - end;
        assert!((0.0..=100.0).contains(&visible_caret), "{visible_caret}");
        assert!(visible_caret + CARET_WIDTH <= 100.0, "{visible_caret}");

        let middle = scroll_offset_for_caret(120.0, 240.0, 100.0);
        assert!(middle > 0.0 && middle < end, "{middle}");
    }
}
