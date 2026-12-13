//! Static GPUI foundation window for gp-tui.
//!
//! This spike opens the 360x500 Home window, shows the active profile loaded
//! from the shared config and deliberately stubs the connection action. All VPN
//! behavior stays in the TUI for now.

use gp_tui::config::Config;
use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, FontWeight, IntoElement, Render,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
};

const BACKGROUND: u32 = 0x1818_1b;
const SURFACE: u32 = 0x2020_24;
const SURFACE_RAISED: u32 = 0x2727_2a;
const BORDER: u32 = 0x3f3f_46;
const TEXT: u32 = 0xf4f4_f5;
const MUTED: u32 = 0xa1a1_aa;
const ACCENT: u32 = 0x3b82_f6;
const WARNING: u32 = 0xeab3_08;

struct Home {
    profile: SharedString,
    server: SharedString,
    server_kind: &'static str,
    backend: SharedString,
    notice: Option<SharedString>,
}

impl Home {
    fn from_config(config: &Config, notice: Option<String>) -> Self {
        let profile = config.active_profile();
        let (server, server_kind) = match profile {
            Some(profile) if !profile.portal.is_empty() => (profile.portal.clone(), "Portal"),
            Some(profile) if !profile.gateway.is_empty() => (profile.gateway.clone(), "Gateway"),
            _ => (String::from("Not configured"), "No server"),
        };

        Self {
            profile: profile
                .map(|profile| profile.name.clone())
                .unwrap_or_else(|| String::from("none"))
                .into(),
            server: server.into(),
            server_kind,
            backend: config.backend().to_string().into(),
            notice: notice.map(SharedString::from),
        }
    }
}

impl Render for Home {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_5()
            .p_6()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(header())
            .child(status_block())
            .child(server_card(
                self.server_kind,
                self.server.clone(),
                self.profile.clone(),
                self.backend.clone(),
            ))
            .child(div().flex_1())
            .child(footer(self.notice.clone()))
    }
}

fn header() -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child("gp-tui"),
        )
        .child(
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(SURFACE_RAISED))
                .text_xs()
                .text_color(rgb(ACCENT))
                .child("GPUI preview"),
        )
}

fn status_block() -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .py_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(84.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(SURFACE))
                .child(div().size(px(26.0)).rounded_full().bg(rgb(MUTED))),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::MEDIUM)
                .child("Not Connected"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child("Static preview, no VPN actions yet"),
        )
}

fn server_card(
    server_kind: &'static str,
    server: SharedString,
    profile: SharedString,
    backend: SharedString,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(SURFACE))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("Server address"),
                )
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(SURFACE_RAISED))
                        .text_xs()
                        .text_color(rgb(ACCENT))
                        .child(server_kind),
                ),
        )
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(server),
        )
        .child(div().h(px(1.0)).w_full().bg(rgb(BORDER)))
        .child(detail_row("Profile", profile))
        .child(detail_row("Backend", backend))
}

fn detail_row(label: &'static str, value: SharedString) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .flex_1()
                .text_sm()
                .text_right()
                .truncate()
                .child(value),
        )
}

fn footer(notice: Option<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .when_some(notice, |this, notice| {
            this.child(
                div()
                    .text_xs()
                    .text_color(rgb(WARNING))
                    .truncate()
                    .child(notice),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .py_3()
                .rounded_lg()
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(SURFACE_RAISED))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(MUTED))
                .child("Connect"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .text_center()
                .child("Connect is disabled in this foundation build"),
        )
}

fn main() {
    let (config, notice) = Config::load();
    let home = Home::from_config(&config, notice);

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(360.0), px(500.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("gp-tui".into()),
                ..Default::default()
            }),
            app_id: Some("gp-tui".to_string()),
            ..Default::default()
        };

        cx.open_window(options, move |_, cx| cx.new(|_| home))
            .detach();
    });
}
