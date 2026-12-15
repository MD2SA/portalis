//! StatusNotifierItem tray icon (KDE, GNOME with AppIndicator, waybar, …).
//!
//! `ksni` runs the D-Bus service on its own thread. Menu clicks are turned into
//! [`TrayCommand`]s on a channel that the GPUI side drains; model updates go
//! the other way through a small updater thread, so the UI thread never waits
//! on D-Bus.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use gp_tui::model::VpnState;
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};

/// What the user picked in the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    /// Same as clicking Home's main button (Connect / Disconnect / Cancel).
    Primary,
    /// `None` selects No profile.
    SelectProfile(Option<String>),
    ShowWindow,
    Quit,
}

/// The four icon states the tray distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconKind {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

impl TrayIconKind {
    pub fn for_state(state: VpnState) -> Self {
        match state {
            VpnState::Connected => TrayIconKind::Connected,
            VpnState::WaitingBrowser
            | VpnState::WaitingSudo
            | VpnState::Connecting
            | VpnState::Disconnecting => TrayIconKind::Connecting,
            VpnState::Error => TrayIconKind::Error,
            VpnState::Disconnected | VpnState::NoBackend | VpnState::Unknown => {
                TrayIconKind::Disconnected
            }
        }
    }

    /// Fill color as 0xRRGGBB.
    fn color(self) -> u32 {
        match self {
            TrayIconKind::Disconnected => 0x9ca3af,
            TrayIconKind::Connecting => 0xf59e0b,
            TrayIconKind::Connected => 0x22c55e,
            TrayIconKind::Error => 0xef4444,
        }
    }

    fn index(self) -> usize {
        match self {
            TrayIconKind::Disconnected => 0,
            TrayIconKind::Connecting => 1,
            TrayIconKind::Connected => 2,
            TrayIconKind::Error => 3,
        }
    }
}

/// Everything the tray shows. Built by Home from its snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayModel {
    pub state: VpnState,
    pub primary_label: &'static str,
    pub primary_enabled: bool,
    pub profiles: Vec<String>,
    /// `None` = No profile.
    pub active_profile: Option<String>,
    /// Profile switching is only allowed while idle, like Home's picker.
    pub profiles_enabled: bool,
    pub target: String,
}

impl Default for TrayModel {
    fn default() -> Self {
        Self {
            state: VpnState::Unknown,
            primary_label: "Connect",
            primary_enabled: false,
            profiles: Vec::new(),
            active_profile: None,
            profiles_enabled: false,
            target: String::new(),
        }
    }
}

struct GpTray {
    model: TrayModel,
    commands: Sender<TrayCommand>,
}

impl GpTray {
    fn send(&self, command: TrayCommand) {
        let _ = self.commands.send(command);
    }
}

impl ksni::Tray for GpTray {
    fn id(&self) -> String {
        "gp-tui".to_string()
    }

    fn title(&self) -> String {
        "gp-tui".to_string()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn status(&self) -> ksni::Status {
        match TrayIconKind::for_state(self.model.state) {
            TrayIconKind::Error => ksni::Status::NeedsAttention,
            _ => ksni::Status::Active,
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        icons(TrayIconKind::for_state(self.model.state)).to_vec()
    }

    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        icons(TrayIconKind::Error).to_vec()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let description = if self.model.target.is_empty() {
            self.model.state.label().to_string()
        } else {
            format!("{} · {}", self.model.state.label(), self.model.target)
        };
        ksni::ToolTip {
            title: "gp-tui".to_string(),
            description,
            ..Default::default()
        }
    }

    /// The panel went away (for example waybar restarted). Bring Home back so
    /// a hidden window is never stranded; the item re-registers on its own
    /// once a host returns.
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.send(TrayCommand::ShowWindow);
        true
    }

    /// Left click toggles nothing destructive: it just brings Home back.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::ShowWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let model = &self.model;
        let mut options = vec![RadioItem {
            label: "No profile".to_string(),
            enabled: model.profiles_enabled,
            ..Default::default()
        }];
        options.extend(model.profiles.iter().map(|name| RadioItem {
            label: name.replace('_', "__"),
            enabled: model.profiles_enabled,
            ..Default::default()
        }));
        let selected = model
            .active_profile
            .as_ref()
            .and_then(|active| model.profiles.iter().position(|name| name == active))
            .map_or(0, |index| index + 1);
        let profiles = model.profiles.clone();

        vec![
            StandardItem {
                label: format!("Status: {}", model.state.label()),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: model.primary_label.to_string(),
                enabled: model.primary_enabled,
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Primary)),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Profile".to_string(),
                submenu: vec![RadioGroup {
                    selected,
                    select: Box::new(move |tray: &mut Self, index| {
                        let name = index.checked_sub(1).and_then(|i| profiles.get(i).cloned());
                        tray.send(TrayCommand::SelectProfile(name));
                    }),
                    options,
                }
                .into()],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Show window".to_string(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::ShowWindow)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".to_string(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Connected tray: push models, drain commands.
pub struct TrayLink {
    models: Sender<TrayModel>,
    pub commands: Receiver<TrayCommand>,
}

impl TrayLink {
    pub fn update(&self, model: TrayModel) {
        let _ = self.models.send(model);
    }
}

/// Outcome of the registration attempt, reported back to the UI thread.
pub type TraySpawn = Result<TrayLink, String>;

/// Register the tray off the UI thread. The result arrives on the returned
/// channel; registration fails cleanly when no StatusNotifierWatcher/host
/// exists (plain GNOME without the AppIndicator extension, bare compositors).
pub fn spawn() -> Receiver<TraySpawn> {
    let (result_tx, result_rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("gp-gui-tray".to_string())
        .spawn(move || {
            let (command_tx, command_rx) = mpsc::channel();
            let tray = GpTray {
                model: TrayModel::default(),
                commands: command_tx,
            };
            let handle = match tray.spawn() {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = result_tx.send(Err(error.to_string()));
                    return;
                }
            };
            let (model_tx, model_rx) = mpsc::channel::<TrayModel>();
            let link = TrayLink {
                models: model_tx,
                commands: command_rx,
            };
            if result_tx.send(Ok(link)).is_err() {
                handle.shutdown().wait();
                return;
            }
            // Coalesce bursts: only the newest model matters.
            while let Ok(mut model) = model_rx.recv() {
                while let Ok(newer) = model_rx.try_recv() {
                    model = newer;
                }
                if handle.update(|tray| tray.model = model).is_none() {
                    break;
                }
            }
            handle.shutdown().wait();
        });
    result_rx
}

/// How long startup waits for the tray before deciding whether Home can
/// start hidden. Registration is normally a few milliseconds.
pub const STARTUP_WAIT: Duration = Duration::from_millis(1500);

const ICON_SIZES: [i32; 3] = [22, 32, 48];

fn icons(kind: TrayIconKind) -> &'static [ksni::Icon] {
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

/// Draw the status glyph: a filled disc (connected/error), a ring with a dot
/// (connecting) or a plain ring (disconnected). ARGB32, network byte order.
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
            // Antialiased coverage of a disc of radius `radius`.
            let disc = |radius: f32| (radius - d + 0.5).clamp(0.0, 1.0);
            let ring = disc(outer) * (1.0 - disc(outer - stroke));
            let alpha = match kind {
                TrayIconKind::Connected | TrayIconKind::Error => {
                    // Filled disc with a transparent center mark so the state
                    // reads without color too.
                    let mark = match kind {
                        TrayIconKind::Error => {
                            let bar = (n * 0.08 - dy.abs() + 0.5).clamp(0.0, 1.0)
                                * (n * 0.22 - dx.abs() + 0.5).clamp(0.0, 1.0);
                            bar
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

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray;

    #[test]
    fn every_state_maps_to_an_icon() {
        use TrayIconKind::*;
        let cases = [
            (VpnState::Connected, Connected),
            (VpnState::WaitingBrowser, Connecting),
            (VpnState::WaitingSudo, Connecting),
            (VpnState::Connecting, Connecting),
            (VpnState::Disconnecting, Connecting),
            (VpnState::Error, Error),
            (VpnState::Disconnected, Disconnected),
            (VpnState::NoBackend, Disconnected),
            (VpnState::Unknown, Disconnected),
        ];
        for (state, kind) in cases {
            assert_eq!(TrayIconKind::for_state(state), kind, "{state:?}");
        }
    }

    #[test]
    fn icons_are_distinct_argb_pixmaps() {
        let kinds = [
            TrayIconKind::Disconnected,
            TrayIconKind::Connecting,
            TrayIconKind::Connected,
            TrayIconKind::Error,
        ];
        for kind in kinds {
            for icon in icons(kind) {
                assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
                // Corners are transparent, the shape is not.
                assert_eq!(icon.data[0], 0);
                assert!(icon.data.chunks(4).any(|px| px[0] == 255));
            }
        }
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(icons(*a)[1].data, icons(*b)[1].data, "{a:?} vs {b:?}");
            }
        }
    }

    fn tray(model: TrayModel) -> (GpTray, Receiver<TrayCommand>) {
        let (tx, rx) = mpsc::channel();
        (
            GpTray {
                model,
                commands: tx,
            },
            rx,
        )
    }

    #[test]
    fn menu_routes_primary_profiles_show_and_quit() {
        let (mut tray, rx) = tray(TrayModel {
            state: VpnState::Disconnected,
            primary_label: "Connect",
            primary_enabled: true,
            profiles: vec!["work".to_string(), "lab".to_string()],
            active_profile: Some("lab".to_string()),
            profiles_enabled: true,
            target: "vpn.example.com".to_string(),
        });
        let menu = tray.menu();
        let MenuItem::Standard(primary) = &menu[1] else {
            panic!("primary item");
        };
        assert_eq!(primary.label, "Connect");
        (primary.activate)(&mut tray);

        let MenuItem::SubMenu(profiles) = &menu[2] else {
            panic!("profile submenu");
        };
        let MenuItem::RadioGroup(group) = &profiles.submenu[0] else {
            panic!("radio group");
        };
        assert_eq!(group.selected, 2);
        (group.select)(&mut tray, 1);
        (group.select)(&mut tray, 0);

        let MenuItem::Standard(show) = &menu[4] else {
            panic!("show item");
        };
        (show.activate)(&mut tray);
        let MenuItem::Standard(quit) = &menu[5] else {
            panic!("quit item");
        };
        (quit.activate)(&mut tray);
        tray.activate(0, 0);

        let received: Vec<_> = rx.try_iter().collect();
        assert_eq!(
            received,
            vec![
                TrayCommand::Primary,
                TrayCommand::SelectProfile(Some("work".to_string())),
                TrayCommand::SelectProfile(None),
                TrayCommand::ShowWindow,
                TrayCommand::Quit,
                TrayCommand::ShowWindow,
            ]
        );
    }

    #[test]
    fn error_state_requests_attention() {
        let (tray, _rx) = tray(TrayModel {
            state: VpnState::Error,
            ..TrayModel::default()
        });
        assert_eq!(tray.status(), ksni::Status::NeedsAttention);
        assert!(tray.tool_tip().description.starts_with("Error"));
    }
}
