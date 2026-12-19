use super::*;

#[test]
fn detects_arch_family_from_id_and_id_like() {
    assert_eq!(
        distro_family_from_os_release("ID=arch\n"),
        DistroFamily::Arch
    );
    assert_eq!(
        distro_family_from_os_release("ID=manjaro\nID_LIKE=arch\n"),
        DistroFamily::Arch
    );
    assert_eq!(
        distro_family_from_os_release("ID=omarchy\nID_LIKE=arch\n"),
        DistroFamily::Arch
    );
    assert_eq!(
        distro_family_from_os_release("ID=cachyos\nID_LIKE=\"arch\"\n"),
        DistroFamily::Arch
    );
}

#[test]
fn detects_debian_family() {
    for text in [
        "ID=ubuntu\n",
        "ID=debian\n",
        "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n",
        "ID=pop\nID_LIKE=\"ubuntu\"\n",
        "ID=zorin\nID_LIKE=\"ubuntu\"\n",
        "ID=raspbian\nID_LIKE=debian\n",
    ] {
        assert_eq!(
            distro_family_from_os_release(text),
            DistroFamily::Debian,
            "{text:?}"
        );
    }
}

#[test]
fn detects_fedora_and_suse_families() {
    for (text, family) in [
        ("ID=fedora\n", DistroFamily::Fedora),
        ("ID=rhel\nID_LIKE=\"fedora\"\n", DistroFamily::Fedora),
        (
            "ID=rocky\nID_LIKE=\"rhel centos fedora\"\n",
            DistroFamily::Fedora,
        ),
        ("ID=almalinux\nID_LIKE=\"rhel\"\n", DistroFamily::Fedora),
        (
            "ID=opensuse-leap\nID_LIKE=\"suse\"\n",
            DistroFamily::OpenSuse,
        ),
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
fn install_guide_links_upstream_and_offers_only_the_arch_command() {
    let arch = InstallGuide::for_family(DistroFamily::Arch);
    assert_eq!(arch.command, Some("yay -S globalprotect-openconnect-bin"));
    assert_eq!(
        arch.url,
        "https://github.com/yuezk/GlobalProtect-openconnect"
    );
    assert!(!arch.steps.is_empty());

    for family in [
        DistroFamily::Debian,
        DistroFamily::Fedora,
        DistroFamily::OpenSuse,
        DistroFamily::Other,
    ] {
        let guide = InstallGuide::for_family(family);
        assert_eq!(guide.family, family);
        assert_eq!(guide.command, None, "{family:?}");
        assert_eq!(
            guide.url, "https://github.com/yuezk/GlobalProtect-openconnect",
            "{family:?}"
        );
        assert!(!guide.steps.is_empty(), "{family:?}");
    }
}
