pub const INSTALL_GUIDE_URL: &str = "https://github.com/yuezk/GlobalProtect-openconnect";
pub const AUR_INSTALL_COMMAND: &str = "yay -S globalprotect-openconnect-bin";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistroFamily {
    Arch,
    Debian,
    Fedora,
    OpenSuse,
    Other,
}

impl DistroFamily {
    pub fn steps(self) -> &'static str {
        match self {
            Self::Arch => "Arch and Manjaro can install it from the AUR.",
            Self::Debian => "Ubuntu, Debian and Mint can use the upstream PPA or .deb package.",
            Self::Fedora => "Fedora and RHEL can use the upstream dnf instructions or release rpm.",
            Self::OpenSuse => "openSUSE can use the upstream OBS package or release rpm.",
            Self::Other => {
                "Install globalprotect-openconnect from your distribution or the upstream releases."
            }
        }
    }

    pub fn command(self) -> Option<&'static str> {
        (self == Self::Arch).then_some(AUR_INSTALL_COMMAND)
    }

    pub fn guide_url(self) -> &'static str {
        INSTALL_GUIDE_URL
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallGuide {
    pub family: DistroFamily,
    pub steps: &'static str,
    pub command: Option<&'static str>,
    pub url: &'static str,
}

impl InstallGuide {
    pub fn for_family(family: DistroFamily) -> Self {
        Self {
            family,
            steps: family.steps(),
            command: family.command(),
            url: family.guide_url(),
        }
    }

    pub fn for_system() -> Self {
        Self::for_family(detect_distro_family())
    }
}

pub fn detect_distro_family() -> DistroFamily {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    distro_family_from_os_release(&text)
}

pub fn distro_family_from_os_release(text: &str) -> DistroFamily {
    let mut id = None;
    let mut id_like = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = os_release_value(value);
        match key.trim() {
            "ID" => id = Some(value.to_ascii_lowercase()),
            "ID_LIKE" => {
                id_like = value
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
            }
            _ => {}
        }
    }

    id.as_deref()
        .and_then(family_for_token)
        .or_else(|| id_like.iter().find_map(|token| family_for_token(token)))
        .unwrap_or(DistroFamily::Other)
}

fn os_release_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 {
        let bytes = raw.as_bytes();
        let quote = bytes[0];
        if (quote == b'"' || quote == b'\'') && bytes[bytes.len() - 1] == quote {
            return raw[1..raw.len() - 1]
                .replace("\\\"", "\"")
                .replace("\\'", "'")
                .replace("\\\\", "\\");
        }
    }
    raw.to_string()
}

fn family_for_token(token: &str) -> Option<DistroFamily> {
    match token {
        "arch" | "manjaro" | "endeavouros" | "garuda" | "cachyos" | "artix" | "arcolinux"
        | "archcraft" | "rebornos" => Some(DistroFamily::Arch),
        "debian" | "ubuntu" | "linuxmint" | "mint" | "pop" | "zorin" | "elementary" | "kali"
        | "raspbian" | "devuan" | "tuxedo" => Some(DistroFamily::Debian),
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "ol" | "nobara" => {
            Some(DistroFamily::Fedora)
        }
        "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" | "suse" | "sles" | "suse-microos" => {
            Some(DistroFamily::OpenSuse)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
