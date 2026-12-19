use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use portalis_core::vpn_state::VpnState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrayCommand {
    Primary,
    SelectProfile(Option<String>),
    ShowWindow,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayIconKind {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

impl TrayIconKind {
    pub(crate) fn for_state(state: VpnState) -> Self {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrayModel {
    pub(crate) state: VpnState,
    pub(crate) primary_label: &'static str,
    pub(crate) primary_enabled: bool,
    pub(crate) profiles: Vec<String>,
    /// `None` = No profile.
    pub(crate) active_profile: Option<String>,
    /// Profile switching is only allowed while idle, like Home's picker.
    pub(crate) profiles_enabled: bool,
    pub(crate) target: String,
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
        "portalis".to_string()
    }

    fn title(&self) -> String {
        "portalis".to_string()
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

    // StatusNotifierItem hosts prefer a non-empty name over the pixmap, so keep the name empty for
    // stateful icons and use the themed app icon while idle. The pixmap is always a fallback.
    fn icon_name(&self) -> String {
        if self.uses_app_icon() {
            APP_ICON.to_string()
        } else {
            String::new()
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
            title: "portalis".to_string(),
            description,
            ..Default::default()
        }
    }

    // The panel went away (e.g. waybar restarted): bring Home back so a hidden window is never
    // stranded.
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.send(TrayCommand::ShowWindow);
        true
    }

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
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub(crate) struct TrayLink {
    models: Sender<TrayModel>,
    pub(crate) commands: Receiver<TrayCommand>,
}

impl TrayLink {
    pub(crate) fn update(&self, model: TrayModel) {
        let _ = self.models.send(model);
    }
}

pub(crate) type TraySpawn = Result<TrayLink, String>;

// Registration fails cleanly when no StatusNotifierWatcher/host exists (plain GNOME without
// AppIndicator, bare compositors).
pub(crate) fn spawn() -> Receiver<TraySpawn> {
    let (result_tx, result_rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("portalis-tray".to_string())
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

pub(crate) const STARTUP_WAIT: Duration = Duration::from_millis(1500);

/// Hicolor app icon installed by packaging; used for the idle tray state only.
const APP_ICON: &str = "portalis";

impl GpTray {
    fn uses_app_icon(&self) -> bool {
        TrayIconKind::for_state(self.model.state) == TrayIconKind::Disconnected
            && app_icon_installed()
    }
}

fn app_icon_installed() -> bool {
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

fn icon_in_dirs(data_dirs: &[PathBuf], name: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray;

    #[test]
    fn icon_lookup_finds_hicolor_png_or_svg_only() {
        let root = std::env::temp_dir().join(format!("portalis-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let apps = root.join("icons/hicolor/48x48/apps");
        std::fs::create_dir_all(&apps).unwrap();
        assert!(!icon_in_dirs(std::slice::from_ref(&root), "portalis"));
        std::fs::write(apps.join("portalis.png"), b"x").unwrap();
        assert!(icon_in_dirs(
            &[PathBuf::from("/nonexistent"), root.clone()],
            "portalis"
        ));
        assert!(!icon_in_dirs(std::slice::from_ref(&root), "other"));
        let _ = std::fs::remove_dir_all(&root);
    }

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
    fn pixmaps_are_always_provided_even_when_the_app_icon_name_is_used() {
        for state in [VpnState::Disconnected, VpnState::Connected, VpnState::Error] {
            let tray = GpTray {
                model: TrayModel {
                    state,
                    ..TrayModel::default()
                },
                commands: std::sync::mpsc::channel().0,
            };
            assert!(!tray.icon_pixmap().is_empty(), "{state:?}");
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

    fn assert_no_menu_icons<T>(items: &[MenuItem<T>]) {
        for item in items {
            match item {
                MenuItem::Standard(item) => {
                    assert!(item.icon_name.is_empty(), "{}", item.label);
                    assert!(item.icon_data.is_empty(), "{}", item.label);
                }
                MenuItem::Separator => {}
                MenuItem::Checkmark(item) => {
                    assert!(item.icon_name.is_empty(), "{}", item.label);
                    assert!(item.icon_data.is_empty(), "{}", item.label);
                }
                MenuItem::SubMenu(item) => {
                    assert!(item.icon_name.is_empty(), "{}", item.label);
                    assert!(item.icon_data.is_empty(), "{}", item.label);
                    assert_no_menu_icons(&item.submenu);
                }
                MenuItem::RadioGroup(group) => {
                    for option in &group.options {
                        assert!(option.icon_name.is_empty(), "{}", option.label);
                        assert!(option.icon_data.is_empty(), "{}", option.label);
                    }
                }
            }
        }
    }

    #[test]
    fn menu_items_never_carry_icons() {
        let (tray, _rx) = tray(TrayModel {
            state: VpnState::Disconnected,
            primary_label: "Connect",
            primary_enabled: true,
            profiles: vec!["work".to_string(), "lab".to_string()],
            active_profile: Some("lab".to_string()),
            profiles_enabled: true,
            target: "vpn.example.com".to_string(),
        });
        assert_no_menu_icons(&tray.menu());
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
