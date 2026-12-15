#!/bin/sh
#
# install.sh - install the prebuilt gp-tui desktop app from this tarball.
#
# Copies bin/gp-gui, the desktop entry and the icons. It never installs
# packages; the runtime libraries and a GlobalProtect backend must already be
# present (see README.txt).
#
set -eu

HERE="$(cd -- "$(dirname -- "$0")" && pwd)"
PREFIX=""
MODE="system"
UNINSTALL=0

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
FILES="$BIN_DIR/gp-gui $DATA_DIR/applications/gp-tui.desktop $DATA_DIR/icons/hicolor/scalable/apps/gp-tui.svg"
for size in $SIZES; do
    FILES="$FILES $DATA_DIR/icons/hicolor/${size}x${size}/apps/gp-tui.png"
done

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$DATA_DIR/applications" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
    fi
}

if [ "$UNINSTALL" -eq 1 ]; then
    for f in $FILES; do
        if [ -e "$f" ]; then
            rm -f -- "$f"
            echo "removed $f"
        fi
    done
    refresh_caches
    echo "configuration in ~/.config/gp-tui was left untouched"
    exit 0
fi

[ -x "$HERE/bin/gp-gui" ] || die "bin/gp-gui not found next to install.sh"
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

put "$HERE/bin/gp-gui" "$BIN_DIR/gp-gui" 755
put "$HERE/share/applications/gp-tui.desktop" "$DATA_DIR/applications/gp-tui.desktop" 644
put "$HERE/share/icons/hicolor/scalable/apps/gp-tui.svg" \
    "$DATA_DIR/icons/hicolor/scalable/apps/gp-tui.svg" 644
for size in $SIZES; do
    put "$HERE/share/icons/hicolor/${size}x${size}/apps/gp-tui.png" \
        "$DATA_DIR/icons/hicolor/${size}x${size}/apps/gp-tui.png" 644
done
refresh_caches

if command -v ldd >/dev/null 2>&1 && ldd "$BIN_DIR/gp-gui" 2>&1 | grep -q 'not found'; then
    echo "warning: gp-gui is missing shared libraries:" >&2
    ldd "$BIN_DIR/gp-gui" 2>&1 | grep 'not found' >&2
fi
case ":${PATH:-}:" in
*":$BIN_DIR:"*) ;;
*) echo "note: $BIN_DIR is not in PATH; the menu entry runs 'gp-gui' from PATH" ;;
esac
echo "done: run 'gp-gui' or launch gp-tui from the application menu"
