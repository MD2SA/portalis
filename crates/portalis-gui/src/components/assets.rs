//! Embedded fonts and SVG icons.
//!

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

pub(crate) struct Assets;

const ICONS: &[(&str, &[u8])] = &[
    (
        "icons/activity.svg",
        include_bytes!("../../assets/icons/activity.svg"),
    ),
    (
        "icons/arrow-up-right.svg",
        include_bytes!("../../assets/icons/arrow-up-right.svg"),
    ),
    (
        "icons/bell.svg",
        include_bytes!("../../assets/icons/bell.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../../assets/icons/check.svg"),
    ),
    (
        "icons/chevron-down.svg",
        include_bytes!("../../assets/icons/chevron-down.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/circle-help.svg",
        include_bytes!("../../assets/icons/circle-help.svg"),
    ),
    (
        "icons/clock.svg",
        include_bytes!("../../assets/icons/clock.svg"),
    ),
    (
        "icons/copy.svg",
        include_bytes!("../../assets/icons/copy.svg"),
    ),
    (
        "icons/ellipsis.svg",
        include_bytes!("../../assets/icons/ellipsis.svg"),
    ),
    (
        "icons/external-link.svg",
        include_bytes!("../../assets/icons/external-link.svg"),
    ),
    (
        "icons/file-text.svg",
        include_bytes!("../../assets/icons/file-text.svg"),
    ),
    (
        "icons/globe.svg",
        include_bytes!("../../assets/icons/globe.svg"),
    ),
    (
        "icons/info.svg",
        include_bytes!("../../assets/icons/info.svg"),
    ),
    (
        "icons/key-round.svg",
        include_bytes!("../../assets/icons/key-round.svg"),
    ),
    (
        "icons/lock-keyhole.svg",
        include_bytes!("../../assets/icons/lock-keyhole.svg"),
    ),
    (
        "icons/monitor.svg",
        include_bytes!("../../assets/icons/monitor.svg"),
    ),
    (
        "icons/moon.svg",
        include_bytes!("../../assets/icons/moon.svg"),
    ),
    (
        "icons/pencil.svg",
        include_bytes!("../../assets/icons/pencil.svg"),
    ),
    (
        "icons/power.svg",
        include_bytes!("../../assets/icons/power.svg"),
    ),
    (
        "icons/rotate-ccw.svg",
        include_bytes!("../../assets/icons/rotate-ccw.svg"),
    ),
    (
        "icons/scale.svg",
        include_bytes!("../../assets/icons/scale.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../../assets/icons/search.svg"),
    ),
    (
        "icons/server.svg",
        include_bytes!("../../assets/icons/server.svg"),
    ),
    (
        "icons/settings.svg",
        include_bytes!("../../assets/icons/settings.svg"),
    ),
    (
        "icons/shield-check.svg",
        include_bytes!("../../assets/icons/shield-check.svg"),
    ),
    (
        "icons/sliders-horizontal.svg",
        include_bytes!("../../assets/icons/sliders-horizontal.svg"),
    ),
    (
        "icons/star.svg",
        include_bytes!("../../assets/icons/star.svg"),
    ),
    (
        "icons/sun.svg",
        include_bytes!("../../assets/icons/sun.svg"),
    ),
    (
        "icons/trash-2.svg",
        include_bytes!("../../assets/icons/trash-2.svg"),
    ),
    ("icons/x.svg", include_bytes!("../../assets/icons/x.svg")),
];

const FONT_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const FONT_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");
const FONT_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-Bold.ttf");

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub(crate) fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(FONT_REGULAR),
        Cow::Borrowed(FONT_MEDIUM),
        Cow::Borrowed(FONT_SEMIBOLD),
        Cow::Borrowed(FONT_BOLD),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("portalis: failed to load Inter: {error:#}");
    }
}
