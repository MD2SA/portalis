#!/usr/bin/env bash
#
# install-gui.sh - build and install the gp-tui GPUI desktop app from source.
#
# The desktop app is optional, unofficial and not affiliated with Palo Alto
# Networks. This script installs a binary built from this checkout plus a
# desktop entry and icon. It does not install a Rust toolchain, the
# GlobalProtect backend, GPU drivers or any other package automatically.
#
set -euo pipefail

readonly PROG="${0##*/}"
readonly APP_NAME="gp-tui"
readonly BIN_NAME="gp-gui"

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly ROOT
readonly DESKTOP_SRC="$ROOT/installers/gui/$APP_NAME.desktop"
readonly ICON_SRC="$ROOT/installers/gui/$APP_NAME.svg"

MODE="system"
MODE_SET=0
DO_UNINSTALL=0
TARGET_DIR=""
BIN_SRC=""
BIN_DIR=""
APP_DIR=""
ICON_DIR=""
INSTALL_TMP=""

usage() {
    cat <<EOF
$PROG - build and install the gp-tui GPUI desktop app

Usage:
  $PROG [--system|--user]
  $PROG --uninstall [--system|--user]

Options:
  --system      Install system-wide under /usr/local (default).
                The build runs as you; sudo is used only for the final copy.
  --user        Install for the current user under ~/.local.
                Do not run this mode as root or with sudo.
  --uninstall   Remove the binary, desktop entry and icon for the chosen mode.
  -h, --help    Show this help.

Environment:
  CARGO_TARGET_DIR   Cargo build directory (default: <repo>/target).
  XDG_BIN_HOME       --user binary directory (default: ~/.local/bin).
  XDG_DATA_HOME      --user data directory (default: ~/.local/share).

System install paths:
  /usr/local/bin/$BIN_NAME
  /usr/local/share/applications/$APP_NAME.desktop
  /usr/local/share/icons/hicolor/scalable/apps/$APP_NAME.svg

User install paths:
  ~/.local/bin/$BIN_NAME
  ~/.local/share/applications/$APP_NAME.desktop
  ~/.local/share/icons/hicolor/scalable/apps/$APP_NAME.svg

The installer never installs packages automatically. If an Arch package is
missing it prints the pacman command to run.
EOF
}

log() { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

is_root() { [ "$(id -u)" -eq 0 ]; }

# Run a privileged command only for the final copy/removal in system mode.
# --user always runs as the invoking user, including cleanup.
run_priv() {
    if [ "$MODE" = system ] && ! is_root; then
        sudo -- "$@"
    else
        "$@"
    fi
}

cleanup() {
    if [ -n "$INSTALL_TMP" ]; then
        run_priv rm -f -- "$INSTALL_TMP" 2>/dev/null || true
    fi
}

set_mode() {
    local mode="$1"
    if [ "$MODE_SET" -eq 1 ] && [ "$MODE" != "$mode" ]; then
        die "--user and --system are mutually exclusive"
    fi
    MODE="$mode"
    MODE_SET=1
}

parse_args() {
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --user) set_mode user ;;
        --system) set_mode system ;;
        --uninstall) DO_UNINSTALL=1 ;;
        -h | --help)
            usage
            exit 0
            ;;
        --)
            shift
            [ "$#" -eq 0 ] || die "unexpected argument: $1"
            break
            ;;
        *) die "unknown option: $1 (try --help)" ;;
        esac
        shift
    done
}

resolve_paths() {
    if [ "$MODE" = system ]; then
        BIN_DIR="/usr/local/bin"
        APP_DIR="/usr/local/share/applications"
        ICON_DIR="/usr/local/share/icons/hicolor/scalable/apps"
    else
        [ -n "${HOME:-}" ] || die "HOME is not set; cannot resolve the --user install paths"
        BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
        APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
        ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
    fi
}

resolve_target_dir() {
    if [ -n "${CARGO_TARGET_DIR:-}" ]; then
        case "$CARGO_TARGET_DIR" in
        /*) TARGET_DIR="$CARGO_TARGET_DIR" ;;
        *) TARGET_DIR="$ROOT/$CARGO_TARGET_DIR" ;;
        esac
        # Make relative values consistent with the directory cargo will use.
        export CARGO_TARGET_DIR="$TARGET_DIR"
    else
        TARGET_DIR="$ROOT/target"
    fi
}

check_mode() {
    if [ "$MODE" = user ]; then
        if is_root; then
            die "--user must run as your normal user, not root (do not use sudo)"
        fi
        return 0
    fi

    if ! is_root && ! command -v sudo >/dev/null 2>&1; then
        die "sudo is required for a system install; use --user or install sudo"
    fi
    if is_root && [ "$DO_UNINSTALL" -eq 0 ]; then
        warn "running as root; the build will create root-owned files in $ROOT/target"
        warn "prefer running the installer as your normal user; it uses sudo only for the final copy"
    fi
}

check_tools() {
    command -v cargo >/dev/null 2>&1 ||
        die "cargo not found; install Rust (sudo pacman -S --needed rust) or use https://rustup.rs"
}

check_arch_packages() {
    if ! command -v pacman >/dev/null 2>&1; then
        warn "pacman not found; skipping Arch package checks (this project targets Arch Linux)"
        return 0
    fi

    local pkg
    local missing=()
    for pkg in gcc pkgconf fontconfig wayland libxkbcommon libxcb \
        libxkbcommon-x11 vulkan-icd-loader; do
        pacman -Q "$pkg" >/dev/null 2>&1 || missing+=("$pkg")
    done

    if [ "${#missing[@]}" -gt 0 ]; then
        warn "missing Arch packages: ${missing[*]}"
        printf '    install them with: sudo pacman -S --needed %s\n' \
            "${missing[*]}" >&2
        warn "the build or the desktop app may fail until they are installed"
    fi
}

check_backend() {
    if ! command -v gpclient >/dev/null 2>&1 &&
        ! command -v globalprotect >/dev/null 2>&1; then
        warn "no GlobalProtect backend found on PATH"
        warn "install one before connecting: sudo pacman -S --needed globalprotect-openconnect"
        warn "or install the official GlobalProtect CLI with installers/arch/gp_install_arch.sh"
    fi
}

# Copy to a temporary file in the destination directory, then rename it into
# place. A rename on the same filesystem is atomic, so an interrupted copy
# cannot leave a truncated binary, desktop file or icon behind.
install_file() {
    local src="$1"
    local dest="$2"
    local mode="$3"
    local dir tmp

    [ -f "$src" ] || die "missing install source: $src"
    dir="$(dirname -- "$dest")"

    run_priv install -d -- "$dir" || die "cannot create $dir"
    tmp="$(run_priv mktemp -- "$dir/.${APP_NAME}-install.XXXXXX")" ||
        die "cannot create a temporary file in $dir"
    INSTALL_TMP="$tmp"

    if ! run_priv install -m "$mode" -- "$src" "$tmp"; then
        die "cannot copy $src to $dir"
    fi
    run_priv mv -f -- "$tmp" "$dest" || die "cannot move $tmp into place at $dest"
    INSTALL_TMP=""
}

refresh_desktop_database() {
    command -v update-desktop-database >/dev/null 2>&1 || return 0
    run_priv update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
}

install_all() {
    resolve_target_dir
    check_tools
    check_arch_packages
    check_backend

    [ -f "$DESKTOP_SRC" ] || die "missing desktop entry: $DESKTOP_SRC"
    [ -f "$ICON_SRC" ] || die "missing icon: $ICON_SRC"

    log "building $BIN_NAME (release) in $TARGET_DIR"
    (
        cd -- "$ROOT"
        cargo build --release -p "$BIN_NAME"
    ) || die "cargo build failed"

    BIN_SRC="$TARGET_DIR/release/$BIN_NAME"
    [ -x "$BIN_SRC" ] || die "build succeeded but $BIN_SRC is missing or not executable"

    log "installing $APP_NAME desktop app ($MODE mode)"
    install_file "$BIN_SRC" "$BIN_DIR/$BIN_NAME" 755
    install_file "$DESKTOP_SRC" "$APP_DIR/$APP_NAME.desktop" 644
    install_file "$ICON_SRC" "$ICON_DIR/$APP_NAME.svg" 644
    refresh_desktop_database

    log "installed $BIN_DIR/$BIN_NAME"
    log "installed $APP_DIR/$APP_NAME.desktop"
    log "installed $ICON_DIR/$APP_NAME.svg"

    if [ "$MODE" = system ]; then
        log "run 'gp-gui' or launch gp-tui from the application menu"
    else
        case ":${PATH:-}:" in
        *":$BIN_DIR:"*) ;;
        *)
            warn "$BIN_DIR is not in PATH; add it to launch 'gp-gui' from a terminal"
            ;;
        esac
        log "run '$BIN_DIR/gp-gui' or launch gp-tui from the application menu"
        log "if the menu entry does not launch, make sure $BIN_DIR is in your session PATH"
    fi
}

uninstall_all() {
    local paths=(
        "$BIN_DIR/$BIN_NAME"
        "$APP_DIR/$APP_NAME.desktop"
        "$ICON_DIR/$APP_NAME.svg"
    )
    local path
    local removed=0

    log "removing $APP_NAME desktop app ($MODE mode)"
    for path in "${paths[@]}"; do
        if [ -e "$path" ] || [ -L "$path" ]; then
            run_priv rm -f -- "$path" || die "cannot remove $path"
            log "removed $path"
            removed=$((removed + 1))
        fi
    done

    if [ "$removed" -eq 0 ]; then
        log "nothing to remove; $APP_NAME is not installed in $MODE mode"
        return 0
    fi

    refresh_desktop_database
    log "configuration in ~/.config/gp-tui was left untouched"
}

trap cleanup EXIT

parse_args "$@"
check_mode
resolve_paths

if [ "$DO_UNINSTALL" -eq 1 ]; then
    uninstall_all
else
    install_all
fi
