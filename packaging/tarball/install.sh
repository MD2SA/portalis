#!/bin/sh
#
# install.sh - install the prebuilt portalis desktop app from this tarball.
#
# Copies bin/portalis, the desktop entry, the icons and (in system mode) the
# polkit policy and helpers. It never installs packages; the runtime libraries,
# pkexec/polkit for passwordless connect and a GlobalProtect backend must
# already be present (see README.txt).
#
set -eu

HERE="$(cd -- "$(dirname -- "$0")" && pwd)"
PREFIX=""
MODE="system"
UNINSTALL=0
HELPER_DEST=/usr/libexec/portalis/portalis-privilege-setup
VPN_HELPER_DEST=/usr/libexec/portalis/portalis-helper
POLICY_DEST=/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy

usage() {
    cat <<EOF
Usage: ./install.sh [--user | --prefix DIR] [--uninstall]

  (default)      install under /usr/local (run as root, e.g. with sudo)
  --user         install under \${XDG_DATA_HOME:-~/.local/share} and ~/.local/bin
  --prefix DIR   install under DIR (DIR/bin, DIR/share)
  --uninstall    remove the files this script installs
  -h, --help     show this help
EOF
}

die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

while [ "$#" -gt 0 ]; do
    case "$1" in
    --user) MODE=user ;;
    --prefix)
        [ "$#" -ge 2 ] || die "--prefix needs a directory"
        MODE=prefix
        PREFIX="$2"
        shift
        ;;
    --prefix=*)
        MODE=prefix
        PREFIX="${1#--prefix=}"
        ;;
    --uninstall) UNINSTALL=1 ;;
    -h | --help)
        usage
        exit 0
        ;;
    *) die "unknown option: $1 (try --help)" ;;
    esac
    shift
done

case "$MODE" in
system)
    umask 022
    BIN_DIR=/usr/local/bin
    DATA_DIR=/usr/local/share
    ;;
user)
    [ "$(id -u)" -ne 0 ] || die "--user must run as your normal user, not root"
    [ -n "${HOME:-}" ] || die "HOME is not set"
    BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
    DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
    ;;
prefix)
    [ -n "$PREFIX" ] || die "--prefix needs a directory"
    BIN_DIR="$PREFIX/bin"
    DATA_DIR="$PREFIX/share"
    ;;
esac

SIZES="32 48 64 128 256 512"
set -- \
    "$BIN_DIR/portalis" \
    "$DATA_DIR/applications/portalis.desktop" \
    "$DATA_DIR/icons/hicolor/scalable/apps/portalis.svg"
for size in $SIZES; do
    set -- "$@" "$DATA_DIR/icons/hicolor/${size}x${size}/apps/portalis.png"
done
if [ "$MODE" = system ]; then
    set -- "$@" "$HELPER_DEST" "$VPN_HELPER_DEST" "$POLICY_DEST"
fi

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

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$DATA_DIR/applications" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
    fi
}

if [ "$UNINSTALL" -eq 1 ]; then
    for f; do
        if [ -e "$f" ]; then
            rm -f -- "$f"
            echo "removed $f"
        fi
    done
    refresh_caches
    if [ "$MODE" != system ]; then
        echo "note: the system polkit policy and helpers are only installed/removed by a system install"
    fi
    echo "configuration in ~/.config/portalis was left untouched"
    exit 0
fi

[ -x "$HERE/bin/portalis" ] || die "bin/portalis not found next to install.sh"
if [ "$MODE" = system ] && [ "$(id -u)" -ne 0 ]; then
    die "a system install needs root (sudo ./install.sh), or use --user"
fi

# Copy to a temporary name, then rename: an interrupted install never leaves
# a truncated binary behind.
put() {
    src="$1" dest="$2" mode="$3"
    mkdir -p -- "$(dirname -- "$dest")"
    cp -- "$src" "$dest.tmp.$$"
    chmod "$mode" "$dest.tmp.$$"
    mv -f -- "$dest.tmp.$$" "$dest"
    echo "installed $dest"
}

put "$HERE/bin/portalis" "$BIN_DIR/portalis" 755
put "$HERE/share/applications/portalis.desktop" "$DATA_DIR/applications/portalis.desktop" 644
put "$HERE/share/icons/hicolor/scalable/apps/portalis.svg" \
    "$DATA_DIR/icons/hicolor/scalable/apps/portalis.svg" 644
for size in $SIZES; do
    put "$HERE/share/icons/hicolor/${size}x${size}/apps/portalis.png" \
        "$DATA_DIR/icons/hicolor/${size}x${size}/apps/portalis.png" 644
done
if [ "$MODE" = system ]; then
    [ -f "$HERE/libexec/portalis/portalis-helper" ] || die "libexec/portalis/portalis-helper not found next to install.sh"
    put "$HERE/libexec/portalis/portalis-helper" "$VPN_HELPER_DEST" 755
    put "$HERE/libexec/portalis/portalis-privilege-setup" "$HELPER_DEST" 755
    put "$HERE/share/polkit-1/actions/io.github.md2sa.portalis.policy" "$POLICY_DEST" 644
else
    echo "note: skipping the polkit policy and helpers. Polkit needs system paths (/usr/libexec/portalis and /usr/share/polkit-1/actions)"
    echo "note: without the helper Portalis will ask for a sudo/doas password"
fi
refresh_caches

if command -v ldd >/dev/null 2>&1 && ldd "$BIN_DIR/portalis" 2>&1 | grep -q 'not found'; then
    echo "warning: portalis is missing shared libraries:" >&2
    ldd "$BIN_DIR/portalis" 2>&1 | grep 'not found' >&2
fi
if [ "$MODE" = system ] && ! command -v pkexec >/dev/null 2>&1; then
    echo "warning: pkexec not found. Install polkit/policykit-1 to connect without a password" >&2
fi
if [ -z "${PORTALIS_SKIP_VULKAN_CHECK:-}" ] && ! has_vulkan_driver; then
    echo "warning: no Vulkan driver found. Portalis may show a blank window without one." >&2
    echo "  Install the Vulkan driver package for your graphics card." >&2
    if command -v xbps-install >/dev/null 2>&1; then
        echo "  AMD graphics: sudo xbps-install -S mesa-vulkan-radeon" >&2
        echo "  Intel graphics: sudo xbps-install -S mesa-vulkan-intel" >&2
    fi
    echo "  NVIDIA graphics: use your distribution's NVIDIA driver." >&2
fi
if ! { command -v gpclient >/dev/null 2>&1 && command -v gpauth >/dev/null 2>&1; } &&
    ! command -v globalprotect >/dev/null 2>&1; then
    echo "warning: no GlobalProtect backend found on PATH. Install globalprotect-openconnect or the official GlobalProtect CLI" >&2
fi
case ":${PATH:-}:" in
*":$BIN_DIR:"*) ;;
*) echo "note: $BIN_DIR is not in PATH; the menu entry runs 'portalis' from PATH" ;;
esac
echo "done: run 'portalis' or launch portalis from the application menu"
