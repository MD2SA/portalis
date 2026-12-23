use std::path::PathBuf;
use std::sync::OnceLock;

use super::*;

/// Hicolor app icon installed by packaging; used for the idle tray state only.
pub(super) const APP_ICON: &str = "portalis";

impl GpTray {
    pub(super) fn uses_app_icon(&self) -> bool {
        TrayIconKind::for_state(self.model.state) == TrayIconKind::Disconnected
            && app_icon_installed()
    }
}

pub(super) fn app_icon_installed() -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| icon_in_dirs(&data_dirs(), APP_ICON))
}

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = dirs::data_dir().into_iter().collect();
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    dirs.extend(
        system
            .split(':')
            .filter(|d| !d.is_empty())
            .map(PathBuf::from),
    );
    dirs
}

pub(super) fn icon_in_dirs(data_dirs: &[PathBuf], name: &str) -> bool {
    data_dirs.iter().any(|dir| {
        let hicolor = dir.join("icons").join("hicolor");
        let Ok(sizes) = std::fs::read_dir(hicolor) else {
            return false;
        };
        sizes.flatten().any(|size| {
            ["png", "svg"].iter().any(|ext| {
                size.path()
                    .join("apps")
                    .join(format!("{name}.{ext}"))
                    .is_file()
            })
        })
    })
}

const ICON_SIZES: [i32; 3] = [22, 32, 48];

pub(super) fn icons(kind: TrayIconKind) -> &'static [ksni::Icon] {
    static CACHE: OnceLock<[Vec<ksni::Icon>; 4]> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        [
            TrayIconKind::Disconnected,
            TrayIconKind::Connecting,
            TrayIconKind::Connected,
            TrayIconKind::Error,
        ]
        .map(|kind| {
            ICON_SIZES
                .iter()
                .map(|&size| render_icon(kind, size))
                .collect()
        })
    });
    &cache[kind.index()]
}

fn render_icon(kind: TrayIconKind, size: i32) -> ksni::Icon {
    let n = size as f32;
    let center = n / 2.0;
    let outer = n * 0.44;
    let stroke = (n * 0.12).max(2.0);
    let dot = n * 0.17;
    let color = kind.color();
    let (r, g, b) = (
        ((color >> 16) & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        (color & 0xff) as u8,
    );

    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let d = (dx * dx + dy * dy).sqrt();
            let disc = |radius: f32| (radius - d + 0.5).clamp(0.0, 1.0);
            let ring = disc(outer) * (1.0 - disc(outer - stroke));
            let alpha = match kind {
                TrayIconKind::Connected | TrayIconKind::Error => {
                    // Filled disc with a transparent center mark so the state
                    // reads without color too.
                    let mark = match kind {
                        TrayIconKind::Error => {
                            (n * 0.08 - dy.abs() + 0.5).clamp(0.0, 1.0)
                                * (n * 0.22 - dx.abs() + 0.5).clamp(0.0, 1.0)
                        }
                        _ => disc(dot * 0.9),
                    };
                    disc(outer) * (1.0 - mark)
                }
                TrayIconKind::Connecting => ring.max(disc(dot)),
                TrayIconKind::Disconnected => ring,
            };
            data.extend_from_slice(&[(alpha * 255.0).round() as u8, r, g, b]);
        }
    }
    ksni::Icon {
        width: size,
        height: size,
        data,
    }
}
