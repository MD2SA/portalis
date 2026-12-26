#!/bin/sh
# Install or uninstall the latest Portalis release for the current glibc Linux
# system.
#
# Downloads the release SHA256SUMS first, selects the package for the package
# manager on this system, verifies the download and installs it with sudo or
# doas when not already root. Systems without a supported package manager use
# the portable tarball installer. --uninstall removes the install through the
# same route and leaves user configuration and caches alone.

set -eu

REPO_URL="${PORTALIS_REPO_URL:-https://github.com/MD2SA/portalis}"
VERSION=""
DRY_RUN=0
UNINSTALL=0
METHOD=""
REMOVE_METHOD=""
PKG_NAME=""
ASSET=""
ASSET_PATH=""
TMP_DIR=""
PRIV=""

usage() {
    cat <<EOF
Install Portalis from a GitHub release.

Usage:
  $0 [--version X.Y.Z] [--dry-run]
  $0 --uninstall [--dry-run]

Options:
  --version X.Y.Z   Install this release instead of the latest one
  --uninstall       Remove a package or system tarball install
  --dry-run         Verify the download and print the command without running it
  -h, --help        Show this help

Package selection:
  Debian, Ubuntu, Mint   .deb through apt-get
  openSUSE               .rpm through zypper
  Fedora, RHEL, Rocky    .rpm through dnf
  Arch                   .pkg.tar.zst through pacman
  other glibc systems    portable tarball through its install.sh

The installer verifies the selected file with the release SHA256SUMS before
installing it. The GlobalProtect backend is not installed automatically.
Uninstalling leaves ~/.config/portalis and ~/.cache/portalis untouched.
EOF
}

log() { printf '==> %s\n' "$*"; }
die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

cleanup() {
    if [ -n "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

parse_args() {
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --version)
            [ "$#" -ge 2 ] || die "--version needs a release number"
            VERSION="$2"
            shift
            ;;
        --version=*) VERSION="${1#--version=}" ;;
        --uninstall) UNINSTALL=1 ;;
        --dry-run) DRY_RUN=1 ;;
        -h | --help)
            usage
            exit 0
            ;;
        --)
            shift
            break
            ;;
        *) die "unknown option: $1 (try --help)" ;;
        esac
        shift
    done
    [ "$#" -eq 0 ] || die "unexpected argument: $1"
    case "$VERSION" in
    *[!0-9A-Za-z.+-]*) die "invalid release version: $VERSION" ;;
    esac
}

check_platform() {
    [ "$(uname -s)" = "Linux" ] || die "Portalis release packages are for Linux"
    [ "$(uname -m)" = "x86_64" ] || die "Portalis release packages support x86_64 only"
    if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
        die "Portalis requires glibc, not musl"
    fi
    glibc="$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)"
    case "$glibc" in
    '' | *[!0-9.]*) ;;
    *)
        major="${glibc%%.*}"
        rest="${glibc#*.}"
        minor="${rest%%.*}"
        [ -n "$minor" ] || minor=0
        if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 34 ]; }; then
            die "glibc 2.34 or newer is required (found $glibc)"
        fi
        ;;
    esac
}

detect_method() {
    if command -v apt-get >/dev/null 2>&1; then
        METHOD="deb"
        log "detected apt-get"
    elif command -v zypper >/dev/null 2>&1; then
        METHOD="rpm-zypper"
        log "detected zypper"
    elif command -v dnf >/dev/null 2>&1; then
        METHOD="rpm-dnf"
        log "detected dnf"
    elif command -v pacman >/dev/null 2>&1; then
        METHOD="arch"
        log "detected pacman"
    else
        METHOD="tarball"
        log "no supported package manager found, using the portable tarball"
    fi
}

release_url() {
    if [ -n "$VERSION" ]; then
        case "$VERSION" in
        v*) tag="$VERSION" ;;
        *) tag="v$VERSION" ;;
        esac
        printf '%s/releases/download/%s' "$REPO_URL" "$tag"
    else
        printf '%s/releases/latest/download' "$REPO_URL"
    fi
}

fetch() {
    url="$1"
    dest="$2"
    case "$url" in
    https://*) secure=1 ;;
    *) secure=0 ;;
    esac
    if command -v curl >/dev/null 2>&1; then
        if [ "$secure" -eq 1 ]; then
            curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 --connect-timeout 15 -o "$dest" "$url" ||
                die "failed to download $url"
        else
            curl -fsSL --retry 3 --connect-timeout 15 -o "$dest" "$url" ||
                die "failed to download $url"
        fi
    elif command -v wget >/dev/null 2>&1; then
        if [ "$secure" -eq 1 ] && wget --help 2>&1 | grep -q -e '--https-only'; then
            wget -q --https-only -O "$dest" "$url" || die "failed to download $url"
        else
            wget -q -O "$dest" "$url" || die "failed to download $url"
        fi
    else
        die "curl or wget is required to download release files"
    fi
}

download_release() {
    command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required to verify the download"
    base="$(release_url)"
    TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/portalis-install.XXXXXX")" ||
        die "failed to create a temporary directory"
    fetch "$base/SHA256SUMS" "$TMP_DIR/SHA256SUMS"
    case "$METHOD" in
    deb) pattern='_amd64[.]deb$' ;;
    rpm-*) pattern='x86_64[.]rpm$' ;;
    arch) pattern='x86_64[.]pkg[.]tar[.]zst$' ;;
    tarball) pattern='x86_64-linux-gnu[.]tar[.]gz$' ;;
    esac
    ASSET="$(awk -v re="$pattern" '$2 ~ re {print $2}' "$TMP_DIR/SHA256SUMS")"
    count="$(printf '%s\n' "$ASSET" | awk 'NF {n++} END {print n + 0}')"
    [ "$count" -eq 1 ] || die "expected one release asset matching $pattern, found $count"
    case "$ASSET" in
    */* | *..*) die "unexpected asset name in SHA256SUMS: $ASSET" ;;
    esac
    ASSET_PATH="$TMP_DIR/$ASSET"
    fetch "$base/$ASSET" "$ASSET_PATH"
    expected="$(awk -v name="$ASSET" '$2 == name {print $1}' "$TMP_DIR/SHA256SUMS")"
    [ -n "$expected" ] || die "SHA256SUMS has no entry for $ASSET"
    actual="$(sha256sum "$ASSET_PATH" | awk '{print $1}')"
    [ "$expected" = "$actual" ] || die "checksum mismatch for $ASSET"
    log "verified $ASSET"
}

resolve_priv() {
    if [ "$DRY_RUN" -eq 1 ]; then
        if [ "$(id -u)" -eq 0 ]; then
            PRIV=""
        elif command -v sudo >/dev/null 2>&1; then
            PRIV="sudo"
        elif command -v doas >/dev/null 2>&1; then
            PRIV="doas"
        fi
        return 0
    fi
    if [ "$(id -u)" -eq 0 ]; then
        PRIV=""
    elif command -v sudo >/dev/null 2>&1; then
        PRIV="sudo"
    elif command -v doas >/dev/null 2>&1; then
        PRIV="doas"
    else
        die "root privileges are required to install packages. Use sudo or doas"
    fi
}

show_command() {
    if [ -n "$PRIV" ]; then
        printf '%s ' "$PRIV"
    fi
    printf '%s\n' "$*"
}

run_priv() {
    if [ -n "$PRIV" ]; then
        "$PRIV" "$@"
    else
        "$@"
    fi
}

extract_tarball_installer() {
    extract_dir="$TMP_DIR/extract"
    mkdir -p "$extract_dir"
    tar -xzf "$ASSET_PATH" -C "$extract_dir" ||
        die "failed to extract $ASSET"
    installer=""
    for candidate in "$extract_dir"/*/install.sh; do
        [ -f "$candidate" ] || continue
        [ -z "$installer" ] || die "multiple install.sh scripts in $ASSET"
        installer="$candidate"
    done
    [ -n "$installer" ] || die "no install.sh found in $ASSET"
}

install_package() {
    case "$METHOD" in
    deb)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command apt-get install -y "$ASSET_PATH")"
        else
            run_priv apt-get install -y "$ASSET_PATH"
        fi
        ;;
    rpm-dnf)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command dnf install -y "$ASSET_PATH")"
        else
            run_priv dnf install -y "$ASSET_PATH"
        fi
        ;;
    rpm-zypper)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command zypper --non-interactive install --allow-unsigned-rpm "$ASSET_PATH")"
        else
            run_priv zypper --non-interactive install --allow-unsigned-rpm "$ASSET_PATH"
        fi
        ;;
    arch)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command pacman -U --noconfirm "$ASSET_PATH")"
        else
            run_priv pacman -U --noconfirm "$ASSET_PATH"
        fi
        ;;
    tarball)
        extract_tarball_installer
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command sh "$installer")"
        else
            # sudo drops the VK_* and XDG_* variables, so this script checks for a driver itself.
            run_priv env PORTALIS_SKIP_VULKAN_CHECK=1 sh "$installer"
        fi
        ;;
    esac
}

has_driver_manifest() {
    for manifest in "$1" "$1"/*.json; do
        case "$manifest" in
        *i686*) ;;
        *.json) [ ! -f "$manifest" ] || return 0 ;;
        esac
    done
    return 1
}

# The Vulkan loader searches no other location when an override variable is set.
has_vulkan_driver() (
    IFS=:
    override="${VK_DRIVER_FILES:-${VK_ICD_FILENAMES:-}}"
    for path in ${override:-${VK_ADD_DRIVER_FILES:-}}; do
        ! has_driver_manifest "$path" || exit 0
    done
    [ -z "$override" ] || exit 1
    for base in "${XDG_CONFIG_HOME:-${HOME:-}/.config}" ${XDG_CONFIG_DIRS:-/etc/xdg} /etc \
        "${XDG_DATA_HOME:-${HOME:-}/.local/share}" ${XDG_DATA_DIRS:-/usr/local/share:/usr/share}; do
        ! has_driver_manifest "$base/vulkan/icd.d" || exit 0
    done
    exit 1
)

vulkan_driver_advice() {
    sudo="${PRIV:-sudo}"
    case "$METHOD" in
    deb)
        printf '  Install the Mesa driver: %s apt-get install mesa-vulkan-drivers\n' "$sudo"
        ;;
    rpm-dnf)
        printf '  Install the Mesa driver: %s dnf install mesa-vulkan-drivers\n' "$sudo"
        ;;
    rpm-zypper)
        printf '  AMD graphics: %s zypper install libvulkan_radeon\n' "$sudo"
        printf '  Intel graphics: %s zypper install libvulkan_intel\n' "$sudo"
        ;;
    arch)
        printf '  The right package depends on your graphics card.\n'
        printf '  AMD graphics: %s pacman -S vulkan-radeon\n' "$sudo"
        printf '  Intel graphics: %s pacman -S vulkan-intel\n' "$sudo"
        printf '  NVIDIA graphics: %s pacman -S nvidia-utils\n' "$sudo"
        return 0
        ;;
    tarball)
        printf '  Install the Vulkan driver package for your graphics card.\n'
        if command -v xbps-install >/dev/null 2>&1; then
            printf '  AMD graphics: %s xbps-install -S mesa-vulkan-radeon\n' "$sudo"
            printf '  Intel graphics: %s xbps-install -S mesa-vulkan-intel\n' "$sudo"
        fi
        ;;
    esac
    printf "  NVIDIA graphics: use your distribution's NVIDIA driver.\n"
}

warn_missing_vulkan_driver() {
    if ! has_vulkan_driver; then
        printf 'warning: no Vulkan driver found. Portalis may show a blank window without one.\n' >&2
        vulkan_driver_advice >&2
    fi
}

detect_installed() {
    if command -v dpkg-query >/dev/null 2>&1 &&
        dpkg-query -W -f='${Status}' portalis 2>/dev/null | grep -q '^install ok installed$'; then
        PKG_NAME="portalis"
        if command -v apt-get >/dev/null 2>&1; then
            REMOVE_METHOD="apt-get"
        else
            die "portalis is installed but apt-get is missing. Remove it with dpkg --remove portalis"
        fi
    elif command -v pacman >/dev/null 2>&1 && pacman -Q portalis >/dev/null 2>&1; then
        PKG_NAME="portalis"
        REMOVE_METHOD="pacman"
    elif command -v pacman >/dev/null 2>&1 && pacman -Q portalis-git >/dev/null 2>&1; then
        PKG_NAME="portalis-git"
        REMOVE_METHOD="pacman"
    elif command -v rpm >/dev/null 2>&1 && rpm -q portalis >/dev/null 2>&1; then
        PKG_NAME="portalis"
        if command -v zypper >/dev/null 2>&1; then
            REMOVE_METHOD="zypper"
        elif command -v dnf >/dev/null 2>&1; then
            REMOVE_METHOD="dnf"
        else
            die "portalis is installed but zypper and dnf are missing. Remove it with rpm -e portalis"
        fi
    elif [ -e /usr/local/bin/portalis ] || [ -e /usr/libexec/portalis/portalis-helper ]; then
        PKG_NAME="portable tarball"
        REMOVE_METHOD="tarball"
    else
        die "no Portalis install found. Remove a --user tarball install with its install.sh --user --uninstall"
    fi
}

uninstall_package() {
    case "$REMOVE_METHOD" in
    apt-get)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command apt-get remove -y "$PKG_NAME")"
        else
            run_priv apt-get remove -y "$PKG_NAME"
        fi
        ;;
    dnf)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command dnf remove -y "$PKG_NAME")"
        else
            run_priv dnf remove -y "$PKG_NAME"
        fi
        ;;
    zypper)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command zypper --non-interactive remove "$PKG_NAME")"
        else
            run_priv zypper --non-interactive remove "$PKG_NAME"
        fi
        ;;
    pacman)
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command pacman -R --noconfirm "$PKG_NAME")"
        else
            run_priv pacman -R --noconfirm "$PKG_NAME"
        fi
        ;;
    tarball)
        extract_tarball_installer
        if [ "$DRY_RUN" -eq 1 ]; then
            log "would run: $(show_command sh "$installer" --uninstall)"
        else
            run_priv sh "$installer" --uninstall
        fi
        ;;
    esac
    if [ "$DRY_RUN" -eq 1 ]; then
        log "dry run complete"
    else
        log "Portalis removed. User configuration in ~/.config/portalis and caches in ~/.cache/portalis were left untouched"
    fi
}

main() {
    parse_args "$@"
    check_platform
    if [ "$UNINSTALL" -eq 1 ]; then
        detect_installed
        log "found install: $PKG_NAME"
        if [ "$REMOVE_METHOD" = tarball ]; then
            METHOD="tarball"
            download_release
        fi
        resolve_priv
        uninstall_package
        return 0
    fi
    detect_method
    download_release
    resolve_priv
    install_package
    if [ "$DRY_RUN" -eq 1 ]; then
        log "dry run complete"
    else
        log "Portalis installed"
        warn_missing_vulkan_driver
    fi
}

main "$@"
