//! Visual tokens for the GPUI shell.
//!

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{rgb, Hsla};
use serde::{Deserialize, Serialize};

/// Bundled open-source UI face (Inter, SIL OFL).
pub const FONT_UI: &str = "Inter";

/// Resolved color scheme actually used for painting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Dark,
    Light,
}

/// User preference in Settings › General.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

/// `org.freedesktop.appearance color-scheme` as reported by the Settings portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalScheme {
    NoPreference,
    PreferDark,
    PreferLight,
}

impl PortalScheme {
    pub fn from_portal(value: u32) -> Self {
        match value {
            1 => PortalScheme::PreferDark,
            2 => PortalScheme::PreferLight,
            _ => PortalScheme::NoPreference,
        }
    }
}

/// Pick the painted scheme.
pub fn resolve(mode: ThemeMode, portal: Option<PortalScheme>) -> Scheme {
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

pub fn scheme() -> Scheme {
    match ACTIVE.load(Ordering::Relaxed) {
        SCHEME_LIGHT => Scheme::Light,
        _ => Scheme::Dark,
    }
}

/// Switch the painted scheme.
pub fn set_scheme(scheme: Scheme) -> bool {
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

pub fn bg() -> Hsla {
    rgb(palette().bg).into()
}

pub fn surface() -> Hsla {
    rgb(palette().surface).into()
}

pub fn surface_raised() -> Hsla {
    rgb(palette().surface_raised).into()
}

pub fn border() -> Hsla {
    rgb(palette().border).into()
}

pub fn text() -> Hsla {
    rgb(palette().text).into()
}

pub fn muted() -> Hsla {
    rgb(palette().muted).into()
}

pub fn accent() -> Hsla {
    rgb(palette().accent).into()
}

/// Interaction-only shade, derived from the accent token.
pub fn accent_hover() -> Hsla {
    rgb(palette().accent_hover).into()
}

pub fn success() -> Hsla {
    rgb(palette().success).into()
}

pub fn warning() -> Hsla {
    rgb(palette().warning).into()
}

pub fn error() -> Hsla {
    rgb(palette().error).into()
}

/// Text on accent-filled buttons in both schemes.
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

pub fn error_soft() -> Hsla {
    error().alpha(0.10)
}

pub fn divider() -> Hsla {
    surface_raised()
}

pub fn shadow_soft() -> Hsla {
    rgb(0x000000).alpha(palette().shadow_alpha).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((hex >> shift) & 0xff) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn system_follows_the_portal_and_falls_back_to_dark() {
        use PortalScheme::*;
        assert_eq!(resolve(ThemeMode::System, None), Scheme::Dark);
        assert_eq!(resolve(ThemeMode::System, Some(NoPreference)), Scheme::Dark);
        assert_eq!(resolve(ThemeMode::System, Some(PreferDark)), Scheme::Dark);
        assert_eq!(resolve(ThemeMode::System, Some(PreferLight)), Scheme::Light);
        for portal in [
            None,
            Some(NoPreference),
            Some(PreferDark),
            Some(PreferLight),
        ] {
            assert_eq!(resolve(ThemeMode::Dark, portal), Scheme::Dark);
            assert_eq!(resolve(ThemeMode::Light, portal), Scheme::Light);
        }
    }

    #[test]
    fn portal_values_map_to_the_spec() {
        assert_eq!(PortalScheme::from_portal(0), PortalScheme::NoPreference);
        assert_eq!(PortalScheme::from_portal(1), PortalScheme::PreferDark);
        assert_eq!(PortalScheme::from_portal(2), PortalScheme::PreferLight);
        assert_eq!(PortalScheme::from_portal(7), PortalScheme::NoPreference);
    }

    #[test]
    fn theme_mode_round_trips_as_lowercase() {
        #[derive(Serialize, Deserialize)]
        struct Wrap {
            theme: ThemeMode,
        }
        let text = toml::to_string(&Wrap {
            theme: ThemeMode::Light,
        })
        .unwrap();
        assert_eq!(text.trim(), "theme = \"light\"");
        let back: Wrap = toml::from_str("theme = \"system\"").unwrap();
        assert_eq!(back.theme, ThemeMode::System);
    }

    #[test]
    fn both_palettes_meet_text_contrast() {
        for (name, palette) in [("dark", &DARK), ("light", &LIGHT)] {
            for background in [palette.bg, palette.surface, palette.surface_raised] {
                for (role, fg) in [("text", palette.text), ("muted", palette.muted)] {
                    let ratio = contrast(fg, background);
                    assert!(
                        ratio >= 4.5,
                        "{name} {role} on {background:06x}: {ratio:.2}"
                    );
                }
                for (role, fg) in [
                    ("accent", palette.accent),
                    ("success", palette.success),
                    ("warning", palette.warning),
                    ("error", palette.error),
                ] {
                    let ratio = contrast(fg, background);
                    assert!(
                        ratio >= 3.0,
                        "{name} {role} on {background:06x}: {ratio:.2}"
                    );
                }
            }
        }
        for fg in [LIGHT.accent, LIGHT.success, LIGHT.warning, LIGHT.error] {
            assert!(contrast(fg, LIGHT.surface) >= 4.5, "{fg:06x}");
        }
        for palette in [&DARK, &LIGHT] {
            assert!(contrast(0xffffff, palette.accent_hover) >= 4.5);
        }
        assert!(contrast(0xffffff, LIGHT.accent) >= 4.5);
    }

    // Alpha-composites `fg` at `alpha` over `bg`, like the `*_soft` tokens paint.
    fn tint(fg: u32, bg: u32, alpha: f64) -> u32 {
        [16, 8, 0].iter().fold(0, |acc, shift| {
            let (f, b) = (
                f64::from((fg >> shift) & 0xff),
                f64::from((bg >> shift) & 0xff),
            );
            acc | (((f * alpha + b * (1.0 - alpha)).round() as u32) << shift)
        })
    }

    #[test]
    fn light_theme_meets_wcag_for_text_and_accent() {
        let p = &LIGHT;
        let backgrounds = [p.bg, p.surface, p.surface_raised];
        let mut pairs: Vec<(String, u32, u32, f64)> = Vec::new();
        for bg in backgrounds {
            pairs.push((format!("text on {bg:06x}"), p.text, bg, 4.5));
            pairs.push((format!("muted on {bg:06x}"), p.muted, bg, 4.5));
            // Accent also draws icons, borders and focus rings: UI components need 3.0.
            pairs.push((format!("accent ui on {bg:06x}"), p.accent, bg, 3.0));
        }
        pairs.push(("accent text on surface".into(), p.accent, p.surface, 4.5));
        pairs.push(("accent text on bg".into(), p.accent, p.bg, 4.5));
        pairs.push((
            "accent text on raised".into(),
            p.accent,
            p.surface_raised,
            4.5,
        ));
        pairs.push((
            "accent text on its tint over surface".into(),
            p.accent,
            tint(p.accent, p.surface, 0.12),
            4.5,
        ));
        pairs.push((
            "accent on its tint over bg".into(),
            p.accent,
            tint(p.accent, p.bg, 0.12),
            3.0,
        ));
        pairs.push(("white on accent button".into(), 0xffffff, p.accent, 4.5));
        pairs.push((
            "white on accent hover".into(),
            0xffffff,
            p.accent_hover,
            4.5,
        ));
        for (name, fg, bg, min) in pairs {
            let ratio = contrast(fg, bg);
            assert!(ratio >= min, "light {name}: {ratio:.2} < {min}");
        }
    }

    #[test]
    fn set_scheme_reports_changes() {
        // Tests share the process-wide scheme; restore it afterwards.
        let before = scheme();
        set_scheme(Scheme::Dark);
        assert!(set_scheme(Scheme::Light));
        assert!(!set_scheme(Scheme::Light));
        assert_eq!(scheme(), Scheme::Light);
        assert!(set_scheme(Scheme::Dark));
        set_scheme(before);
    }
}
