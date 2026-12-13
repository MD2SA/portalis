//! Servers window: the saved server profiles and one activation action.
//!
//! This wave is deliberately list + activate only. Add, rename and delete stay
//! in the TUI until the next GPUI wave. Activation writes through the shared
//! [`ConfigStore`], so Home and Settings observe the same active profile.
//!
//! A live tunnel is never torn down by this window. Home's engine keeps an
//! established connection when its config is replaced, so the footer says that
//! a newly active profile is used on the next connection instead of implying a
//! silent reconnect.

use gp_tui::config::{Config, ConnectMode};
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, Context, Div, Entity, Hsla, Render, Stateful, Subscription, Window,
};

use crate::config::ConfigStore;
use crate::home::HomeView;
use crate::theme;
use crate::ui;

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
                    active: profile.name == config.active,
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

/// Footer copy shared by the renderer and its tests. Connected and idle use
/// different wording so activation never looks like it reconnected the tunnel.
fn footer_message(connected: bool) -> &'static str {
    if connected {
        "Tunnel connected · the new active server is used on the next connection"
    } else {
        "Activation saves to the gp-tui config and updates Home"
    }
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

pub struct ServersView {
    /// The same store Home and Settings use; never a private config copy.
    store: Entity<ConfigStore>,
    /// Used only to read whether a tunnel is live, so the footer can explain
    /// that activation applies next time.
    home: Entity<HomeView>,
    notice: Option<Notice>,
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

        Self {
            store,
            home,
            notice: None,
            _store_subscription: store_subscription,
            _home_subscription: home_subscription,
        }
    }

    /// Persist `name` as the active profile through the shared store. The
    /// current tunnel is left alone; the notice and footer say so explicitly.
    fn activate(&mut self, name: &str, cx: &mut Context<Self>) {
        let current = self.store.read(cx).config().active.clone();
        if current == name {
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
            Ok(()) => Notice::success(format!("Activated '{name}'. Home now uses this server.")),
            Err(error) => Notice::error(error),
        });
        cx.notify();
    }

    fn header(&self, cx: &Context<Self>) -> Div {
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
            .child(ui::icon_button(
                "servers-close",
                "icons/x.svg",
                false,
                |_, window, _| window.remove_window(),
            ))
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
        let name = entry.name.clone();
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
            .on_click(cx.listener(move |this, _, _, cx| this.activate(&name, cx)))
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
                    .child(backend_pill(&entry.backend)),
            )
    }

    fn empty_state(&self) -> Div {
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
                        "Create a profile in the TUI Servers page, then reopen this window. \
                         Add, rename and delete arrive here in a later GPUI wave.",
                    ),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = {
            let store = self.store.read(cx);
            ServerEntry::from_config(store.config())
        };
        let connected = self.home.read(cx).is_connected();
        let notice = self.notice.clone();

        let body: AnyElement = if entries.is_empty() {
            self.empty_state().into_any_element()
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

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg())
            .font_family(theme::FONT_UI)
            .text_size(px(12.0))
            .text_color(theme::text())
            .px(px(20.0))
            .pt(px(16.0))
            .pb(px(14.0))
            .child(self.header(cx))
            .when_some(notice, |this, notice| {
                this.child(Self::notice_banner(&notice))
            })
            .child(body)
            .child(self.footer(connected, cx))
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

        let entries = ServerEntry::from_config(&config);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].portal, None);
        assert_eq!(entries[0].backend, "auto");
        assert!(entries[0].active);
    }

    #[test]
    fn footer_does_not_claim_a_connected_tunnel_reconnects() {
        let connected = footer_message(true);
        assert!(connected.contains("next connection"), "{connected}");
        assert!(!connected.contains("reconnect"), "{connected}");

        let idle = footer_message(false);
        assert!(idle.contains("updates Home"), "{idle}");
    }
}
