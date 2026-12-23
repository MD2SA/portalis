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

#[test]
fn focus_ring_contrasts_with_surfaces_and_accent() {
    for (name, palette) in [("dark", &DARK), ("light", &LIGHT)] {
        for background in [
            palette.bg,
            palette.surface,
            palette.surface_raised,
            palette.accent,
        ] {
            let ratio = contrast(palette.focus_ring, background);
            assert!(
                ratio >= 3.0,
                "{name} focus ring on {background:06x}: {ratio:.2}"
            );
        }
    }
}
