//! Visual tokens for the GPUI spike.
//!
//! These mirror the palette documented in `docs/gpui-migration.md` so the
//! production `gp-gui` crate can lift this module with little change.

use gpui::{Hsla, rgb};

/// Bundled open-source UI face (Inter, SIL OFL).
pub const FONT_UI: &str = "Inter";

pub fn bg() -> Hsla {
    rgb(0x18181b).into()
}

pub fn surface() -> Hsla {
    rgb(0x202024).into()
}

pub fn surface_raised() -> Hsla {
    rgb(0x27272a).into()
}

pub fn border() -> Hsla {
    rgb(0x3f3f46).into()
}

pub fn text() -> Hsla {
    rgb(0xf4f4f5).into()
}

pub fn muted() -> Hsla {
    rgb(0xa1a1aa).into()
}

pub fn accent() -> Hsla {
    rgb(0x3b82f6).into()
}

/// Interaction-only shade, derived from the accent token.
pub fn accent_hover() -> Hsla {
    rgb(0x2563eb).into()
}

pub fn success() -> Hsla {
    rgb(0x22c55e).into()
}

pub fn warning() -> Hsla {
    rgb(0xeab308).into()
}

/// Reserved for connection-error states in the production app.
#[allow(dead_code)]
pub fn error() -> Hsla {
    rgb(0xef4444).into()
}

pub fn white() -> Hsla {
    rgb(0xffffff).into()
}

pub fn transparent() -> Hsla {
    rgb(0x000000).alpha(0.0).into()
}

pub fn accent_soft() -> Hsla {
    accent().alpha(0.12)
}

pub fn accent_line() -> Hsla {
    accent().alpha(0.35)
}

pub fn success_soft() -> Hsla {
    success().alpha(0.10)
}

pub fn warning_soft() -> Hsla {
    warning().alpha(0.10)
}

#[allow(dead_code)]
pub fn error_soft() -> Hsla {
    error().alpha(0.10)
}

pub fn divider() -> Hsla {
    surface_raised()
}

pub fn shadow_soft() -> Hsla {
    rgb(0x000000).alpha(0.35).into()
}
