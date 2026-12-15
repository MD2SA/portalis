//! The "Desktop" card on Settings > General.

use gpui::prelude::*;
use gpui::{div, px, Context, Div, ElementId};

use super::{autostart, prefs, tray_available, update_prefs};
use crate::settings::SettingsView;
use crate::theme::{self, ThemeMode};
use crate::ui;

/// Segmented control. `apply` runs on click and may fail with a message that
/// is logged (the control then simply keeps its old state on next render).
fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    apply: fn(&mut gpui::App, T),
    cx: &mut Context<SettingsView>,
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
                .id(ElementId::named_usize(id, index))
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
                    this.text_color(theme::muted())
                        .hover(|this| this.bg(theme::surface_raised()).text_color(theme::text()))
                })
                .child(*label)
                .on_click(cx.listener(move |_, _, window, cx| {
                    window.blur(cx);
                    apply(cx, value);
                    cx.notify();
                }))
                .into_any_element()
        }))
}

fn on_off(
    id: &'static str,
    value: bool,
    apply: fn(&mut gpui::App, bool),
    cx: &mut Context<SettingsView>,
) -> Div {
    segmented(id, &[(false, "Off"), (true, "On")], value, apply, cx)
}

fn set(cx: &mut gpui::App, change: impl FnOnce(&mut prefs::DesktopPrefs)) {
    if let Err(error) = update_prefs(cx, change) {
        eprintln!("gp-gui: {error}");
    }
}

pub fn card(cx: &mut Context<SettingsView>) -> Div {
    let prefs = super::prefs(cx);
    let tray = tray_available(cx);
    let keep = prefs.keep_in_tray(tray);
    let autostart_on = autostart::is_enabled();
    let tray_note = if tray {
        "Closing the window hides it to the tray icon."
    } else {
        "No system tray was found, so closing the window quits."
    };

    div()
        .flex()
        .flex_col()
        .child(ui::section_heading(
            "Desktop",
            "Theme, tray, notifications and launch behaviour.",
        ))
        .child(ui::card(vec![
            ui::setting_row(
                "Theme",
                "System follows the desktop's light or dark setting.",
                segmented(
                    "desk-theme",
                    &[
                        (ThemeMode::System, "System"),
                        (ThemeMode::Light, "Light"),
                        (ThemeMode::Dark, "Dark"),
                    ],
                    prefs.theme,
                    |cx, mode| set(cx, |p| p.theme = mode),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Notifications",
                "Connected, connection lost, errors and session expiry.",
                on_off(
                    "desk-notify",
                    prefs.notifications,
                    |cx, on| set(cx, |p| p.notifications = on),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Keep running in tray",
                tray_note,
                on_off(
                    "desk-tray",
                    keep,
                    |cx, on| set(cx, |p| p.keep_in_tray = Some(on)),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Start minimized",
                "Launch without opening the window (needs a tray icon).",
                on_off(
                    "desk-min",
                    prefs.start_minimized,
                    |cx, on| set(cx, |p| p.start_minimized = on),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Connect on launch",
                "Connect the active profile as soon as the app starts.",
                on_off(
                    "desk-connect",
                    prefs.connect_on_launch,
                    |cx, on| set(cx, |p| p.connect_on_launch = on),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Start at login",
                "Adds an autostart entry for this session's user.",
                on_off(
                    "desk-autostart",
                    autostart_on,
                    |_, on| {
                        if let Err(error) = autostart::set_enabled(on) {
                            eprintln!("gp-gui: {error}");
                        }
                    },
                    cx,
                ),
                true,
            )
            .into_any_element(),
        ]))
}
