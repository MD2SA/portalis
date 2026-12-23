use super::*;

const ARCH: &str = r#"NAME="Arch Linux"
PRETTY_NAME="Arch Linux"
ID=arch
BUILD_ID=rolling
ANSI_COLOR="38;2;23;147;209"
HOME_URL="https://archlinux.org/"
LOGO=archlinux-logo
"#;

const MANJARO: &str = r#"NAME="Manjaro Linux"
ID=manjaro
ID_LIKE=arch
"#;

const UBUNTU: &str = r#"PRETTY_NAME="Ubuntu 24.04.1 LTS"
NAME="Ubuntu"
VERSION_ID="24.04"
VERSION="24.04.1 LTS (Noble Numbat)"
VERSION_CODENAME=noble
ID=ubuntu
ID_LIKE=debian
HOME_URL="https://www.ubuntu.com/"
SUPPORT_URL="https://help.ubuntu.com/"
BUG_REPORT_URL="https://bugs.launchpad.net/ubuntu/"
PRIVACY_POLICY_URL="https://www.ubuntu.com/legal/terms-and-policies/privacy-policy"
UBUNTU_CODENAME=noble
LOGO=ubuntu-logo
"#;

const MINT: &str = r#"NAME="Linux Mint"
VERSION="22 (Wilma)"
ID=linuxmint
ID_LIKE="ubuntu debian"
PRETTY_NAME="Linux Mint 22"
VERSION_ID="22"
HOME_URL="https://www.linuxmint.com/"
SUPPORT_URL="https://forums.linuxmint.com/"
BUG_REPORT_URL="http://linuxmint-troubleshooting-guide.readthedocs.io/en/latest/"
PRIVACY_POLICY_URL="https://www.linuxmint.com/"
UBUNTU_CODENAME=wilma
"#;

const LMDE: &str = r#"NAME="LMDE"
VERSION="6 (Faye)"
ID=linuxmint
ID_LIKE=debian
PRETTY_NAME="LMDE 6 (faye)"
VERSION_ID="6"
"#;

const POP: &str = r#"NAME="Pop!_OS"
ID=pop
ID_LIKE="ubuntu debian"
PRETTY_NAME="Pop!_OS 22.04 LTS"
"#;

const ZORIN: &str = r#"NAME="Zorin OS"
ID=zorin
ID_LIKE=ubuntu
PRETTY_NAME="Zorin OS 17.2"
"#;

const ELEMENTARY: &str = r#"NAME="elementary OS"
ID=elementary
ID_LIKE=ubuntu
PRETTY_NAME="elementary OS 8"
"#;

const FEDORA: &str = r#"NAME="Fedora Linux"
VERSION="44 (Server Edition)"
ID=fedora
VERSION_ID=44
"#;

const ROCKY: &str = r#"NAME="Rocky Linux"
ID="rocky"
ID_LIKE="rhel centos fedora"
"#;

const RHEL: &str = r#"NAME="Red Hat Enterprise Linux"
ID="rhel"
ID_LIKE="fedora"
"#;

const DEBIAN: &str = r#"PRETTY_NAME="Debian GNU/Linux 12 (bookworm)"
NAME="Debian GNU/Linux"
VERSION_ID="12"
ID=debian
"#;

const OPENSUSE: &str = r#"ID=opensuse-leap
ID_LIKE="suse"
NAME="openSUSE Leap"
"#;

const ARTIX: &str = r#"NAME="Artix Linux"
ID=artix
ID_LIKE=arch
"#;

#[test]
fn detects_arch_family_from_id_and_id_like() {
    assert_eq!(distro_family_from_os_release(ARCH), DistroFamily::Arch);
    assert_eq!(distro_family_from_os_release(MANJARO), DistroFamily::Arch);
    assert_eq!(
        distro_family_from_os_release("ID=omarchy\nID_LIKE=arch\n"),
        DistroFamily::Arch
    );
    assert_eq!(
        distro_family_from_os_release("ID=cachyos\nID_LIKE=\"arch\"\n"),
        DistroFamily::Arch
    );
    assert_eq!(distro_family_from_os_release(ARTIX), DistroFamily::Arch);
}

#[test]
fn detects_debian_family() {
    for (text, family) in [
        (UBUNTU, DistroFamily::Debian),
        (DEBIAN, DistroFamily::Debian),
        (MINT, DistroFamily::Debian),
        (LMDE, DistroFamily::Debian),
        (POP, DistroFamily::Debian),
        (ZORIN, DistroFamily::Debian),
        (ELEMENTARY, DistroFamily::Debian),
        ("ID=raspbian\nID_LIKE=debian\n", DistroFamily::Debian),
    ] {
        assert_eq!(distro_family_from_os_release(text), family, "{text:?}");
    }
}

#[test]
fn detects_fedora_and_suse_families() {
    for (text, family) in [
        (FEDORA, DistroFamily::Fedora),
        (RHEL, DistroFamily::Fedora),
        (ROCKY, DistroFamily::Fedora),
        ("ID=almalinux\nID_LIKE=\"rhel\"\n", DistroFamily::Fedora),
        (OPENSUSE, DistroFamily::OpenSuse),
        (
            "ID=opensuse-tumbleweed\nID_LIKE=\"opensuse suse\"\n",
            DistroFamily::OpenSuse,
        ),
        ("ID=sles\nID_LIKE=\"suse\"\n", DistroFamily::OpenSuse),
    ] {
        assert_eq!(distro_family_from_os_release(text), family, "{text:?}");
    }
}

#[test]
fn parses_quotes_comments_and_unknown_distributions() {
    assert_eq!(
        distro_family_from_os_release("# comment\nID=\"ubuntu\"\nID_LIKE='debian'\n"),
        DistroFamily::Debian
    );
    assert_eq!(
        distro_family_from_os_release("NAME=\"Test Linux\"\nID=example\n"),
        DistroFamily::Other
    );
    assert_eq!(distro_family_from_os_release(""), DistroFamily::Other);
    assert_eq!(
        distro_family_from_os_release("not os-release\n"),
        DistroFamily::Other
    );
}

#[test]
fn automatic_install_methods_cover_only_supported_distributions() {
    let automatic = [
        (ARCH, InstallMethod::Arch),
        (MANJARO, InstallMethod::Arch),
        ("ID=endeavouros\nID_LIKE=arch\n", InstallMethod::Arch),
        ("ID=garuda\nID_LIKE=arch\n", InstallMethod::Arch),
        ("ID=omarchy\nID_LIKE=arch\n", InstallMethod::Arch),
        ("ID=cachyos\nID_LIKE=arch\n", InstallMethod::Arch),
        (UBUNTU, InstallMethod::Ubuntu),
        (MINT, InstallMethod::Ubuntu),
        (POP, InstallMethod::Ubuntu),
        (ZORIN, InstallMethod::Ubuntu),
        (ELEMENTARY, InstallMethod::Ubuntu),
        ("ID=ubuntu\nID_LIKE=debian\n", InstallMethod::Ubuntu),
        (FEDORA, InstallMethod::Fedora),
    ];
    for (text, method) in automatic {
        assert_eq!(
            InstallPlan::for_os_release(text).method,
            Some(method),
            "{text:?}"
        );
    }

    let manual = [
        DEBIAN,
        LMDE,
        ARTIX,
        RHEL,
        ROCKY,
        "ID=almalinux\nID_LIKE=\"rhel centos fedora\"\n",
        "ID=nobara\nID_LIKE=\"fedora rhel centos\"\n",
        OPENSUSE,
        "ID=example\n",
        "",
    ];
    for text in manual {
        assert_eq!(InstallPlan::for_os_release(text).method, None, "{text:?}");
    }
}

#[test]
fn install_plan_offers_automatic_install_only_when_supported() {
    let arch = InstallPlan::for_os_release(ARCH);
    assert_eq!(arch.family, DistroFamily::Arch);
    assert_eq!(arch.method, Some(InstallMethod::Arch));
    assert_eq!(
        arch.command,
        Some("sudo pacman -S globalprotect-openconnect")
    );
    assert_eq!(
        arch.url,
        "https://github.com/yuezk/GlobalProtect-openconnect"
    );
    assert!(!arch.steps.is_empty());

    let ubuntu = InstallPlan::for_os_release(UBUNTU);
    assert_eq!(ubuntu.family, DistroFamily::Debian);
    assert_eq!(ubuntu.method, Some(InstallMethod::Ubuntu));
    assert_eq!(ubuntu.command, None);
    assert!(!ubuntu.steps.is_empty());

    let fedora = InstallPlan::for_os_release(FEDORA);
    assert_eq!(fedora.family, DistroFamily::Fedora);
    assert_eq!(fedora.method, Some(InstallMethod::Fedora));
    assert_eq!(fedora.command, None);
    assert!(!fedora.steps.is_empty());

    for text in [DEBIAN, LMDE, ARTIX, RHEL, ROCKY, OPENSUSE, "ID=example\n"] {
        let plan = InstallPlan::for_os_release(text);
        assert_eq!(plan.method, None, "{text:?}");
        assert_eq!(
            plan.url, "https://github.com/yuezk/GlobalProtect-openconnect",
            "{text:?}"
        );
        assert!(!plan.steps.is_empty(), "{text:?}");
    }
}

#[test]
fn install_methods_have_fixed_script_tokens() {
    assert_eq!(InstallMethod::Arch.token(), "arch");
    assert_eq!(InstallMethod::Ubuntu.token(), "ubuntu");
    assert_eq!(InstallMethod::Fedora.token(), "fedora");
}
