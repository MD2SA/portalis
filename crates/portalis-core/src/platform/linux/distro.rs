pub const INSTALL_GUIDE_URL: &str = "https://github.com/yuezk/GlobalProtect-openconnect";
pub const ARCH_INSTALL_COMMAND: &str = "sudo pacman -S globalprotect-openconnect";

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
            Self::Arch => "Arch and Manjaro can install it from the official Extra repository.",
            Self::Debian => {
                "Ubuntu and Ubuntu-based systems can add the upstream PPA. Debian and LMDE can use the release .deb package."
            }
            Self::Fedora => {
                "Fedora can add the upstream COPR. RHEL clones can use the release .rpm package."
            }
            Self::OpenSuse => "openSUSE can use the upstream OBS package or release rpm.",
            Self::Other => {
                "Install globalprotect-openconnect from your distribution or the upstream releases."
            }
        }
    }

    pub fn command(self) -> Option<&'static str> {
        (self == Self::Arch).then_some(ARCH_INSTALL_COMMAND)
    }

    pub fn guide_url(self) -> &'static str {
        INSTALL_GUIDE_URL
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    Arch,
    Ubuntu,
    Fedora,
}

impl InstallMethod {
    pub fn token(self) -> &'static str {
        match self {
            Self::Arch => "arch",
            Self::Ubuntu => "ubuntu",
            Self::Fedora => "fedora",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallPlan {
    pub family: DistroFamily,
    pub method: Option<InstallMethod>,
    pub steps: &'static str,
    pub command: Option<&'static str>,
    pub url: &'static str,
}

impl InstallPlan {
    pub fn for_system() -> Self {
        let mut plan = Self::for_os_release(&read_os_release());
        // Silverblue and other ostree systems have a read-only /usr, so dnf install fails there.
        if std::path::Path::new("/run/ostree-booted").exists() {
            plan.method = None;
        }
        plan
    }

    pub fn for_os_release(text: &str) -> Self {
        let os = OsRelease::parse(text);
        let family = os.family();
        let method = os.install_method();
        Self {
            family,
            method,
            steps: family.steps(),
            command: family.command(),
            url: family.guide_url(),
        }
    }
}

struct OsRelease {
    id: Option<String>,
    id_like: Vec<String>,
}

impl OsRelease {
    fn parse(text: &str) -> Self {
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
        Self { id, id_like }
    }

    fn id_is(&self, token: &str) -> bool {
        self.id.as_deref() == Some(token)
    }

    fn like_contains(&self, token: &str) -> bool {
        self.id_like.iter().any(|item| item == token)
    }

    fn family(&self) -> DistroFamily {
        self.id
            .as_deref()
            .and_then(family_for_token)
            .or_else(|| {
                self.id_like
                    .iter()
                    .find_map(|token| family_for_token(token))
            })
            .unwrap_or(DistroFamily::Other)
    }

    fn install_method(&self) -> Option<InstallMethod> {
        if self.id_is("artix") || self.like_contains("artix") {
            return None;
        }
        if self.id.as_deref().is_some_and(is_arch_id) || self.like_contains("arch") {
            return Some(InstallMethod::Arch);
        }
        if self.id_is("ubuntu") || self.like_contains("ubuntu") {
            return Some(InstallMethod::Ubuntu);
        }
        if self.id_is("fedora") {
            return Some(InstallMethod::Fedora);
        }
        None
    }
}

pub fn detect_distro_family() -> DistroFamily {
    distro_family_from_os_release(&read_os_release())
}

pub fn distro_family_from_os_release(text: &str) -> DistroFamily {
    OsRelease::parse(text).family()
}

fn read_os_release() -> String {
    std::fs::read_to_string("/etc/os-release").unwrap_or_default()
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

fn is_arch_id(token: &str) -> bool {
    token != "artix" && family_for_token(token) == Some(DistroFamily::Arch)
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
