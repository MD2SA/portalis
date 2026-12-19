//! Visual tokens for the GPUI shell.
//!

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{rgb, Hsla};
use serde::{Deserialize, Serialize};

/// Bundled open-source UI face (Inter, SIL OFL).
pub(crate) const FONT_UI: &str = "Inter";

/// Resolved color scheme actually used for painting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scheme {
    Dark,
    Light,
}

/// User preference in Settings › General.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

/// `org.freedesktop.appearance color-scheme` as reported by the Settings portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortalScheme {
    NoPreference,
    PreferDark,
    PreferLight,
}

impl PortalScheme {
    pub(crate) fn from_portal(value: u32) -> Self {
        match value {
            1 => PortalScheme::PreferDark,
            2 => PortalScheme::PreferLight,
            _ => PortalScheme::NoPreference,
        }
    }
}

/// Pick the painted scheme.
pub(crate) fn resolve(mode: ThemeMode, portal: Option<PortalScheme>) -> Scheme {
    match mode {
        ThemeMode::Dark => Scheme::Dark,
        ThemeMode::Light => Scheme::Light,
        ThemeMode::System => match portal {
            Some(PortalScheme::PreferLight) => Scheme::Light,
            Some(PortalScheme::PreferDark | PortalScheme::NoPreference) | None => Scheme::Dark,
        },
    }
}

struct Palette {
    bg: u32,
    surface: u32,
    surface_raised: u32,
    border: u32,
    text: u32,
    muted: u32,
    accent: u32,
    accent_hover: u32,
    success: u32,
    warning: u32,
    error: u32,
    shadow_alpha: f32,
}

const DARK: Palette = Palette {
    bg: 0x18181b,
    surface: 0x202024,
    surface_raised: 0x27272a,
    border: 0x3f3f46,
    text: 0xf4f4f5,
    muted: 0xa1a1aa,
    accent: 0x3b82f6,
    accent_hover: 0x2563eb,
    success: 0x22c55e,
    warning: 0xeab308,
    error: 0xef4444,
    shadow_alpha: 0.35,
};

const LIGHT: Palette = Palette {
    bg: 0xf4f4f5,
    surface: 0xffffff,
    surface_raised: 0xebebee,
    border: 0xd4d4d8,
    text: 0x18181b,
    muted: 0x52525b,
    accent: 0x2360e8,
    accent_hover: 0x1d4ed8,
    success: 0x15803d,
    warning: 0x9a5b05,
    error: 0xc81e1e,
    shadow_alpha: 0.12,
};

const SCHEME_DARK: u8 = 0;
const SCHEME_LIGHT: u8 = 1;

// Atomic keeps the token functions free of context arguments and safe to call from tests.
static ACTIVE: AtomicU8 = AtomicU8::new(SCHEME_DARK);

pub(crate) fn scheme() -> Scheme {
    match ACTIVE.load(Ordering::Relaxed) {
        SCHEME_LIGHT => Scheme::Light,
        _ => Scheme::Dark,
    }
}

/// Switch the painted scheme.
pub(crate) fn set_scheme(scheme: Scheme) -> bool {
    let value = match scheme {
        Scheme::Dark => SCHEME_DARK,
        Scheme::Light => SCHEME_LIGHT,
    };
    ACTIVE.swap(value, Ordering::Relaxed) != value
}

fn palette() -> &'static Palette {
    match scheme() {
        Scheme::Dark => &DARK,
        Scheme::Light => &LIGHT,
    }
}

pub(crate) fn bg() -> Hsla {
    rgb(palette().bg).into()
}

pub(crate) fn surface() -> Hsla {
    rgb(palette().surface).into()
}

pub(crate) fn surface_raised() -> Hsla {
    rgb(palette().surface_raised).into()
}

pub(crate) fn border() -> Hsla {
    rgb(palette().border).into()
}

pub(crate) fn text() -> Hsla {
    rgb(palette().text).into()
}

pub(crate) fn muted() -> Hsla {
    rgb(palette().muted).into()
}

pub(crate) fn accent() -> Hsla {
    rgb(palette().accent).into()
}

/// Interaction-only shade, derived from the accent token.
pub(crate) fn accent_hover() -> Hsla {
    rgb(palette().accent_hover).into()
}

pub(crate) fn success() -> Hsla {
    rgb(palette().success).into()
}

pub(crate) fn warning() -> Hsla {
    rgb(palette().warning).into()
}

pub(crate) fn error() -> Hsla {
    rgb(palette().error).into()
}

/// Text on accent-filled buttons in both schemes.
pub(crate) fn white() -> Hsla {
    rgb(0xffffff).into()
}

pub(crate) fn transparent() -> Hsla {
    rgb(0x000000).alpha(0.0).into()
}

pub(crate) fn accent_soft() -> Hsla {
    accent().alpha(0.12)
}

pub(crate) fn accent_line() -> Hsla {
    accent().alpha(0.35)
}

pub(crate) fn success_soft() -> Hsla {
    success().alpha(0.10)
}

pub(crate) fn warning_soft() -> Hsla {
    warning().alpha(0.10)
}

pub(crate) fn error_soft() -> Hsla {
    error().alpha(0.10)
}

pub(crate) fn divider() -> Hsla {
    surface_raised()
}

pub(crate) fn shadow_soft() -> Hsla {
    rgb(0x000000).alpha(palette().shadow_alpha).into()
}

#[cfg(test)]
mod tests;
