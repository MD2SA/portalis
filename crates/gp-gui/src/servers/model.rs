use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServerEntry {
    pub(super) name: String,
    pub(super) portal: Option<String>,
    pub(super) gateway: Option<String>,
    pub(super) mode: ConnectMode,
    pub(super) backend: String,
    pub(super) active: bool,
}

impl ServerEntry {
    pub(super) fn from_config(config: &Config) -> Vec<Self> {
        let no_profile = config.is_no_profile();
        config
            .profiles
            .iter()
            .map(|profile| {
                let portal = profile.portal.trim();
                let gateway = profile.gateway.trim();
                let backend = profile.backend.trim();
                Self {
                    name: profile.name.clone(),
                    portal: if portal.is_empty() {
                        None
                    } else {
                        Some(portal.to_string())
                    },
                    gateway: if gateway.is_empty() {
                        None
                    } else {
                        Some(gateway.to_string())
                    },
                    mode: profile.mode,
                    backend: if backend.is_empty() {
                        "auto".to_string()
                    } else {
                        backend.to_string()
                    },
                    active: !no_profile && profile.name == config.active,
                }
            })
            .collect()
    }
}

pub(super) fn mode_label(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "Portal",
        ConnectMode::Gateway => "Gateway",
    }
}

pub(super) fn mode_icon(mode: ConnectMode) -> &'static str {
    match mode {
        ConnectMode::Portal => "icons/globe.svg",
        ConnectMode::Gateway => "icons/server.svg",
    }
}

pub(super) fn delete_notice(name: &str, active: &str, no_profile: bool) -> String {
    if no_profile {
        format!("Deleted '{name}'. No profile remains active.")
    } else {
        format!("Deleted '{name}'. Active server is now '{active}'.")
    }
}

pub(super) fn footer_message(connected: bool) -> &'static str {
    if connected {
        "Tunnel connected · the new active server is used on the next connection; \
         disconnect to edit servers"
    } else {
        "Activation saves to the Portalis config and updates Home · open a server to edit its \
         settings, or use Add to create one"
    }
}

pub(super) fn edit_block_message(connected: bool) -> Option<&'static str> {
    connected.then_some(CONNECTED_EDIT_NOTICE)
}

// The connected rule wins so the user is never told to add a server when disconnecting is the fix.
pub(super) fn delete_block_message(connected: bool, profile_count: usize) -> Option<&'static str> {
    if let Some(message) = edit_block_message(connected) {
        return Some(message);
    }
    (profile_count <= 1).then_some(LAST_PROFILE_ERROR)
}

// A failed atomic write is not a name error: the name is still valid and a retry may succeed.
pub(super) fn name_error(message: &str) -> bool {
    !message.starts_with("Could not save")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeTone {
    Success,
    Info,
    Error,
}

impl NoticeTone {
    pub(super) fn color(self) -> Hsla {
        match self {
            NoticeTone::Success => theme::success(),
            NoticeTone::Info => theme::accent(),
            NoticeTone::Error => theme::error(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notice {
    pub(super) text: String,
    pub(super) tone: NoticeTone,
}

impl Notice {
    pub(super) fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Success,
        }
    }

    pub(super) fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Info,
        }
    }

    pub(super) fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: NoticeTone::Error,
        }
    }
}
