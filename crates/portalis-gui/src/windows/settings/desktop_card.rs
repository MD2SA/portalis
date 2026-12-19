use gpui::prelude::*;
use gpui::{Context, Div};

use super::SettingsView;
use crate::components::theme::ThemeMode;
use crate::components::ui;
use crate::desktop::{autostart, prefs, tray_available, update_prefs};

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    apply: fn(&mut gpui::App, T),
    cx: &mut Context<SettingsView>,
) -> Div {
    ui::segmented(id, options, selected, cx, move |_, value, cx| {
        apply(cx, value);
    })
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
        eprintln!("portalis: {error}");
    }
    cx.refresh_windows();
}

pub(crate) fn card(cx: &mut Context<SettingsView>) -> Div {
    let prefs = prefs(cx);
    let tray = tray_available(cx);
    let keep = prefs.keep_in_tray(tray);
    let autostart_on = autostart::is_enabled();
    let tray_note = if tray {
        "Closing the window hides it to the tray icon."
    } else {
        "No system tray was found, so closing the window quits."
    };

    ui::section(
        "Desktop",
        "Theme, tray, notifications and launch behaviour.",
        vec![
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
                "Check for updates",
                "Ask GitHub once a day if a newer version exists.",
                on_off(
                    "desk-updates",
                    prefs.check_for_updates,
                    |cx, on| set(cx, |p| p.check_for_updates = on),
                    cx,
                ),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Start at login",
                "Start portalis automatically when you log in.",
                on_off(
                    "desk-autostart",
                    autostart_on,
                    |_, on| {
                        if let Err(error) = autostart::set_enabled(on) {
                            eprintln!("portalis: {error}");
                        }
                    },
                    cx,
                ),
                true,
            )
            .into_any_element(),
        ],
    )
}
