//! Production Home window.
//!
//! The visual composition comes from the static prototype and the values now
//! come from a live [`EngineSnapshot`]. A background refresh loop polls the
//! backend off the UI thread; connection actions are still disabled in this
//! wave.

use std::time::Duration;

use gp_tui::config::ConnectMode;
use gp_tui::engine::{Engine, EngineSnapshot};
use gp_tui::model::VpnState;
use gpui::prelude::*;
use gpui::{div, px, BoxShadow, Context, Div, Hsla, Render, Stateful, Task, Window};

use crate::config::ConfigView;
use crate::theme;
use crate::ui;

/// Fast enough to follow a sign-in or tunnel transition.
const ACTIVE_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Slow enough to stay cheap while idle.
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);

fn poll_interval(state: VpnState) -> Duration {
    if state.is_active() {
        ACTIVE_POLL_INTERVAL
    } else {
        IDLE_POLL_INTERVAL
    }
}

fn state_tone(state: VpnState) -> Hsla {
    match state {
        VpnState::Connected => theme::success(),
        VpnState::WaitingBrowser
        | VpnState::WaitingSudo
        | VpnState::Connecting
        | VpnState::Disconnecting
        | VpnState::NoBackend => theme::warning(),
        VpnState::Error => theme::error(),
        VpnState::Disconnected | VpnState::Unknown => theme::muted(),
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

fn display_or(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

pub struct HomeView {
    config: ConfigView,
    snapshot: EngineSnapshot,
    menu_open: bool,
    help_open: bool,
    /// Dropping the view drops the task, which stops the polling loop.
    _poll_task: Task<()>,
}

impl HomeView {
    pub fn new(config: ConfigView, cx: &mut Context<Self>) -> Self {
        // `Engine::new` only detects the backend on PATH; the first real
        // `client::snapshot` call runs in the background loop below.
        let engine = Engine::new(config.config().clone());
        let snapshot = engine.snapshot().clone();
        let poll_task = cx.spawn(async move |this, cx| {
            let mut engine = engine;
            loop {
                let (returned, snapshot) = cx
                    .background_executor()
                    .spawn(async move {
                        engine.refresh();
                        let snapshot = engine.snapshot().clone();
                        (engine, snapshot)
                    })
                    .await;
                engine = returned;

                let delay = poll_interval(snapshot.state);
                let updated = this.update(cx, |this, cx| {
                    this.snapshot = snapshot;
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }

                cx.background_executor().timer(delay).await;
            }
        });

        Self {
            config,
            snapshot,
            menu_open: false,
            help_open: false,
            _poll_task: poll_task,
        }
    }

    fn close_overlays(&mut self) {
        self.menu_open = false;
        self.help_open = false;
    }

    fn state(&self) -> VpnState {
        self.snapshot.state
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let help_color = if self.config.notice.is_some() || self.snapshot.error.is_some() {
            theme::warning()
        } else {
            theme::muted()
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .child(ui::icon_button(
                "home-overflow",
                "icons/ellipsis.svg",
                self.menu_open,
                cx.listener(|this, _, _, cx| {
                    this.menu_open = !this.menu_open;
                    this.help_open = false;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child("gp-tui"),
            )
            .child(
                div()
                    .id("home-help")
                    .size(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(self.help_open, |this| this.bg(theme::surface_raised()))
                    .hover(|this| this.bg(theme::surface_raised()))
                    .child(ui::icon(
                        "icons/circle-help.svg",
                        16.0,
                        if self.help_open {
                            theme::text()
                        } else {
                            help_color
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.help_open = !this.help_open;
                        this.menu_open = false;
                        cx.notify();
                    })),
            )
    }

    fn status_orb(&self) -> Div {
        let state = self.state();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let ring = if neutral {
            theme::border()
        } else {
            tone.alpha(0.32)
        };
        let middle_ring = if neutral {
            theme::surface_raised()
        } else {
            tone.alpha(0.20)
        };
        let core_bg = if neutral {
            theme::bg()
        } else {
            tone.alpha(0.09)
        };
        let glow = if neutral {
            theme::shadow_soft()
        } else {
            tone.alpha(0.16)
        };

        div()
            .relative()
            .size(px(132.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(ring)
            .bg(if neutral {
                theme::bg()
            } else {
                tone.alpha(0.04)
            })
            .shadow(vec![
                BoxShadow::new(px(0.0), px(10.0), glow).blur_radius(px(26.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(8.0)),
            ])
            .child(
                div()
                    .size(px(110.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(middle_ring)
                    .bg(if neutral {
                        theme::surface()
                    } else {
                        tone.alpha(0.06)
                    })
                    .child(
                        div()
                            .size(px(78.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(ring)
                            .bg(core_bg)
                            .child(ui::icon("icons/power.svg", 27.0, tone)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(64.0))
                    .top(px(8.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral { theme::accent() } else { tone }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(25.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(103.0))
                    .top(px(100.0))
                    .size(px(4.0))
                    .rounded_full()
                    .bg(if neutral {
                        theme::border()
                    } else {
                        tone.alpha(0.5)
                    }),
            )
    }

    fn state_title(&self) -> Div {
        let state = self.state();
        let color = if state.is_busy()
            || matches!(
                state,
                VpnState::Connected | VpnState::Error | VpnState::NoBackend
            ) {
            state_tone(state)
        } else {
            theme::text()
        };

        div()
            .mt(px(11.0))
            .text_size(px(21.0))
            .line_height(px(26.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(state.label())
    }

    fn chip_label(&self) -> String {
        match self.state() {
            VpnState::Connected if !self.snapshot.details.uptime.is_empty() => {
                format!("Active for {}", self.snapshot.details.uptime)
            }
            VpnState::Connected => "Tunnel established".to_string(),
            VpnState::WaitingBrowser => "Complete SSO/MFA in your browser".to_string(),
            VpnState::WaitingSudo => "Enter your sudo password".to_string(),
            VpnState::Connecting => "Starting the tunnel".to_string(),
            VpnState::Disconnecting => "Stopping the tunnel".to_string(),
            VpnState::Error => "Connection error".to_string(),
            VpnState::NoBackend => "No backend installed".to_string(),
            VpnState::Unknown => "Status unavailable".to_string(),
            VpnState::Disconnected => self.gateway_label(),
        }
    }

    fn state_chip(&self) -> Div {
        let state = self.state();
        let neutral = matches!(state, VpnState::Disconnected | VpnState::Unknown);
        let tone = state_tone(state);
        let background = if neutral {
            theme::surface()
        } else {
            tone.alpha(0.10)
        };
        let border = if neutral {
            theme::border()
        } else {
            tone.alpha(0.30)
        };

        div()
            .mt(px(6.0))
            .h(px(27.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(background)
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if neutral { theme::muted() } else { tone })
            .child(ui::dot(5.0, if neutral { theme::muted() } else { tone }))
            .child(self.chip_label())
    }

    fn server_type_badge(&self) -> Div {
        let mode = self.snapshot.mode;

        div()
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(11.0))
            .text_color(theme::text())
            .child(ui::icon(mode_icon(mode), 11.0, theme::muted()))
            .child(mode_label(mode))
    }

    fn server_block(&self) -> Div {
        if self.state() == VpnState::Connected {
            return self.connected_server_card();
        }

        let server = self.server_address();
        let configured = server != "Not configured";

        div()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(24.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::muted())
                            .child("Server address"),
                    )
                    .child(self.server_type_badge()),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .h(px(44.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(if self.snapshot.installed {
                        theme::border()
                    } else {
                        theme::warning().alpha(0.40)
                    })
                    .bg(theme::surface())
                    .child(ui::icon(
                        mode_icon(self.snapshot.mode),
                        15.0,
                        theme::muted(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if configured {
                                theme::text()
                            } else {
                                theme::muted()
                            })
                            .child(server),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(theme::muted())
                            .child("read-only"),
                    ),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(self.detail_pair(
                        "Profile",
                        self.profile_display(),
                        "Mode",
                        mode_label(self.snapshot.mode).to_string(),
                    ))
                    .child(self.detail_row("Portal", self.portal_display()))
                    .child(self.detail_row("Gateway", self.gateway_label())),
            )
    }

    fn connected_server_card(&self) -> Div {
        div()
            .w_full()
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .child(
                        div()
                            .h(px(44.0))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .w(px(64.0))
                                    .text_size(px(11.0))
                                    .text_color(theme::muted())
                                    .child("Gateway"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(self.live_gateway()),
                            ),
                    )
                    .child(
                        div()
                            .h(px(44.0))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(64.0))
                                    .text_size(px(11.0))
                                    .text_color(theme::muted())
                                    .child("Server"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .child(self.portal_display()),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(self.detail_pair(
                        "IP",
                        display_or(&self.snapshot.details.ip, "—"),
                        "Protocol",
                        display_or(&self.snapshot.details.protocol, "—"),
                    ))
                    .child(self.detail_pair(
                        "Profile",
                        self.profile_display(),
                        "Mode",
                        mode_label(self.snapshot.mode).to_string(),
                    )),
            )
    }

    /// Full-width label/value line, kept compact so the fixed 360x500 window
    /// can show every config field without scrolling.
    fn detail_row(&self, label: &'static str, value: String) -> Div {
        div()
            .h(px(13.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(10.5))
            .line_height(px(13.0))
            .child(
                div()
                    .w(px(46.0))
                    .flex_none()
                    .text_size(px(9.5))
                    .line_height(px(13.0))
                    .text_color(theme::muted())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(theme::text())
                    .child(value),
            )
    }

    /// Two compact label/value cells on one line.
    fn detail_pair(
        &self,
        left_label: &'static str,
        left_value: String,
        right_label: &'static str,
        right_value: String,
    ) -> Div {
        div()
            .h(px(13.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(self.detail_cell(left_label, left_value))
            .child(self.detail_cell(right_label, right_value))
    }

    fn detail_cell(&self, label: &'static str, value: String) -> Div {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(10.5))
            .line_height(px(13.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.5))
                    .line_height(px(13.0))
                    .text_color(theme::muted())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(theme::text())
                    .child(value),
            )
    }

    fn server_address(&self) -> String {
        match self.snapshot.mode {
            ConnectMode::Portal => self.portal_display(),
            ConnectMode::Gateway => {
                let gateway = self.effective_gateway();
                if gateway.is_empty() {
                    "Not configured".to_string()
                } else {
                    gateway
                }
            }
        }
    }

    /// Gateway as the TUI resolves it: the profile gateway, falling back to the
    /// portal host in direct-gateway mode.
    fn effective_gateway(&self) -> String {
        if !self.snapshot.gateway.trim().is_empty() {
            self.snapshot.gateway.clone()
        } else if self.snapshot.mode == ConnectMode::Gateway {
            self.snapshot.portal.clone()
        } else {
            String::new()
        }
    }

    fn gateway_label(&self) -> String {
        match self.snapshot.mode {
            ConnectMode::Portal => "Auto select".to_string(),
            ConnectMode::Gateway => {
                let gateway = self.effective_gateway();
                if gateway.is_empty() {
                    "Auto select".to_string()
                } else {
                    gateway
                }
            }
        }
    }

    /// Prefer the live gateway reported by the backend once connected.
    fn live_gateway(&self) -> String {
        if self.snapshot.details.gateway.trim().is_empty() {
            self.gateway_label()
        } else {
            self.snapshot.details.gateway.clone()
        }
    }

    fn portal_display(&self) -> String {
        display_or(&self.snapshot.portal, "Not configured")
    }

    fn profile_display(&self) -> String {
        display_or(&self.snapshot.active_profile, "No profile")
    }

    fn backend_summary(&self) -> String {
        format!(
            "{} · {}",
            self.snapshot.backend_label,
            self.snapshot.preference.label()
        )
    }

    fn error_notice(&self) -> Option<Div> {
        let error = self.snapshot.error.as_ref()?;
        let tone = if self.state() == VpnState::Error {
            theme::error()
        } else {
            theme::warning()
        };

        Some(
            div()
                .mt(px(5.0))
                .w_full()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(9.5))
                .line_height(px(12.0))
                .text_color(tone)
                .child(ui::icon("icons/info.svg", 10.0, tone))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .child(error.clone()),
                ),
        )
    }

    fn primary_action(&self) -> Div {
        let (id, label) = if self.state() == VpnState::Connected {
            ("home-disconnect", "Disconnect")
        } else {
            ("home-connect", "Connect")
        };

        div()
            .mt(px(7.0))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .id(id)
                    .h(px(44.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface_raised())
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child(ui::icon("icons/power.svg", 15.0, theme::muted()))
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .line_height(px(12.0))
                    .text_color(theme::muted())
                    .text_center()
                    .child("Actions arrive next wave"),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .h(px(18.0))
            .child(
                div()
                    .id("home-about")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .cursor_pointer()
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        this.help_open = true;
                        cx.notify();
                    }))
                    .child(ui::icon("icons/info.svg", 11.0, theme::muted()))
                    .child("About"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .text_size(px(10.0))
                    .text_color(if self.snapshot.installed {
                        theme::muted()
                    } else {
                        theme::warning()
                    })
                    .child(ui::dot(
                        4.0,
                        if self.snapshot.installed {
                            theme::success()
                        } else {
                            theme::warning()
                        },
                    ))
                    .child(div().truncate().child(self.backend_summary())),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme::muted())
                    .child(format!("v{}", gp_tui::VERSION)),
            )
    }

    fn menu_row(
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        trailing: Option<&'static str>,
        enabled: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(34.0))
            .px(px(9.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .rounded(px(7.0))
            .text_size(px(11.5))
            .when(enabled, |this| {
                this.text_color(theme::text())
                    .cursor_pointer()
                    .hover(|this| this.bg(theme::surface_raised()))
            })
            .when(!enabled, |this| this.text_color(theme::muted().alpha(0.5)))
            .child(ui::icon(
                glyph,
                14.0,
                if enabled {
                    theme::muted()
                } else {
                    theme::muted().alpha(0.45)
                },
            ))
            .child(div().flex_1().child(label))
            .when_some(trailing, |this, hint| {
                this.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(theme::muted().alpha(0.65))
                        .child(hint),
                )
            })
    }

    fn overflow_menu(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .left(px(20.0))
            .w(px(224.0))
            .p(px(6.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(Self::menu_row(
                "menu-details",
                "icons/activity.svg",
                "Connection details",
                Some("Next wave"),
                false,
            ))
            .child(
                Self::menu_row(
                    "menu-settings",
                    "icons/settings.svg",
                    "Settings",
                    None,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_overlays();
                    crate::open_settings(cx, this.config.clone());
                    cx.notify();
                })),
            )
            .child(
                Self::menu_row("menu-about", "icons/info.svg", "About gp-tui", None, true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu_open = false;
                        this.help_open = true;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .my(px(5.0))
                    .mx(px(9.0))
                    .h(px(1.0))
                    .bg(theme::divider()),
            )
            .child(
                Self::menu_row("menu-quit", "icons/x.svg", "Quit", None, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.quit())),
            )
    }

    fn help_card(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(52.0))
            .right(px(20.0))
            .w(px(292.0))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(11.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .shadow(vec![
                BoxShadow::new(px(0.0), px(16.0), theme::shadow_soft()).blur_radius(px(32.0)),
                BoxShadow::new(px(0.0), px(2.0), theme::shadow_soft()).blur_radius(px(6.0)),
            ])
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme::accent_line())
                            .bg(theme::accent_soft())
                            .child(ui::icon("icons/shield-check.svg", 15.0, theme::accent())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("gp-tui"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::muted())
                                    .child(format!("v{} · GPUI shell", gp_tui::VERSION)),
                            ),
                    )
                    .child(
                        div()
                            .id("help-close")
                            .size(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|this| this.bg(theme::surface_raised()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.help_open = false;
                                cx.notify();
                            }))
                            .child(ui::icon("icons/x.svg", 13.0, theme::muted())),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.5))
                    .text_color(theme::muted())
                    .child(
                        "Read-only visual shell. It loads your real gp-tui config and polls the live backend status; connect and disconnect actions arrive in the next wave.",
                    ),
            )
            .when_some(self.config.notice.clone(), |this, notice| {
                this.child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::warning().alpha(0.30))
                        .bg(theme::warning_soft())
                        .p(px(9.0))
                        .text_size(px(10.0))
                        .line_height(px(15.0))
                        .text_color(theme::warning())
                        .child(notice),
                )
            })
            .child(div().h(px(1.0)).bg(theme::divider()))
            .child(
                div()
                    .id("help-project")
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme::accent())
                    .hover(|this| this.text_color(theme::text()))
                    .on_click(|_, _, cx| {
                        cx.open_url("https://github.com/MD2SA/gp-arch");
                    })
                    .child("Project website")
                    .child(ui::icon(
                        "icons/arrow-up-right.svg",
                        12.0,
                        theme::accent(),
                    )),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme::muted())
                    .child("MIT licensed · Not affiliated with Palo Alto Networks"),
            )
    }

    fn overlay(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("home-dismiss")
            .absolute()
            .top(px(-14.0))
            .left(px(-20.0))
            .w(px(400.0))
            .h(px(530.0))
            .bg(theme::bg().alpha(0.22))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_overlays();
                cx.notify();
            }))
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .pt(px(4.0))
            .child(self.status_orb())
            .child(self.state_title())
            .child(self.state_chip())
            .child(div().flex_1())
            .child(self.server_block())
            .when_some(self.error_notice(), |this, notice| this.child(notice))
            .child(self.primary_action())
            .child(self.footer(cx).mt(px(5.0)))
    }
}

impl Render for HomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlays_open = self.menu_open || self.help_open;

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
            .pt(px(14.0))
            .pb(px(14.0))
            .child(self.header(cx))
            .child(self.body(cx))
            .when(overlays_open, |this| this.child(self.overlay(cx)))
            .when(self.menu_open, |this| this.child(self.overflow_menu(cx)))
            .when(self.help_open, |this| this.child(self.help_card(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polls_fast_while_active_and_slow_while_idle() {
        for state in [
            VpnState::Connected,
            VpnState::WaitingBrowser,
            VpnState::WaitingSudo,
            VpnState::Connecting,
            VpnState::Disconnecting,
        ] {
            assert_eq!(poll_interval(state), ACTIVE_POLL_INTERVAL, "{state:?}");
        }

        for state in [
            VpnState::Disconnected,
            VpnState::Error,
            VpnState::NoBackend,
            VpnState::Unknown,
        ] {
            assert_eq!(poll_interval(state), IDLE_POLL_INTERVAL, "{state:?}");
        }
    }
}
