#!/usr/bin/env bash
#
# install-gui.sh - build and install the portalis GPUI desktop app from source.
#
# The desktop app is optional, unofficial and not affiliated with Palo Alto
# Networks. This script installs a binary built from this checkout plus a
# desktop entry and icon. It does not install a Rust toolchain, the
# GlobalProtect backend, GPU drivers or any other package automatically.
#
set -euo pipefail

readonly PROG="${0##*/}"
readonly APP_NAME="portalis"
readonly BIN_NAME="portalis"
# Oldest rustc the GPUI dependency tree builds with (see crates/portalis-gui/Cargo.toml).
readonly MIN_RUSTC="1.95"

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly ROOT
readonly DESKTOP_SRC="$ROOT/installers/gui/$APP_NAME.desktop"
readonly ICON_SRC="$ROOT/installers/gui/$APP_NAME.svg"
readonly HELPER_SRC="$ROOT/installers/gui/portalis-privilege-setup"
readonly POLICY_SRC="$ROOT/installers/gui/io.github.md2sa.portalis.policy"
readonly SYSTEM_HELPER_DIR="/usr/libexec/portalis"
readonly SYSTEM_POLICY_DIR="/usr/share/polkit-1/actions"

MODE="system"
MODE_SET=0
DO_UNINSTALL=0
TARGET_DIR=""
BIN_SRC=""
BIN_DIR=""
APP_DIR=""
ICON_DIR=""
HELPER_DIR=""
POLICY_DIR=""
INSTALL_TMP=""
# Elevation helper for system mode, selected by resolve_priv_helper.
PRIV_CMD=()
PRIV_NAME=""

usage() {
    cat <<EOF
$PROG - build and install the portalis GPUI desktop app

Usage:
  $PROG [--system|--user]
  $PROG --uninstall [--system|--user]

Options:
  --system      Install system-wide under /usr/local (default).
                The build runs as you; sudo or doas is used only for the final
                copy/removal.
  --user        Install for the current user under ~/.local.
                Do not run this mode as root or through sudo/doas.
  --uninstall   Remove the binary, desktop entry and icon for the chosen mode.
  -h, --help    Show this help.

Environment:
  CARGO_TARGET_DIR   Cargo build directory (default: <repo>/target).
  XDG_BIN_HOME       --user binary directory (default: ~/.local/bin).
  XDG_DATA_HOME      --user data directory (default: ~/.local/share).
  SUDO               Privilege helper override for system mode; checked first.
  DOAS               Privilege helper override; checked before automatic
                     sudo/doas detection.

System install paths:
  /usr/local/bin/$BIN_NAME
  /usr/libexec/portalis/portalis-helper
  /usr/libexec/portalis/portalis-privilege-setup
  /usr/share/polkit-1/actions/io.github.md2sa.portalis.policy
  /usr/local/share/applications/$APP_NAME.desktop
  /usr/local/share/icons/hicolor/scalable/apps/$APP_NAME.svg

User install paths:
  ~/.local/bin/$BIN_NAME
  ~/.local/share/applications/$APP_NAME.desktop
  ~/.local/share/icons/hicolor/scalable/apps/$APP_NAME.svg
  (the polkit policy and helpers need system paths and are skipped)

System mode installs the polkit policy and helpers so an active local session
can connect without a password through pkexec. Without pkexec/polkit, or in
--user mode, Portalis falls back to sudo or doas and asks for a password.

The installer never installs packages automatically. Install Rust and the
GPUI/backend dependencies with your distribution's package manager; see
installers/gui/README.md and docs/INSTALL.md for per-distribution examples.
EOF
}

log() { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

is_root() { [ "$(id -u)" -eq 0 ]; }

# Pick an elevation helper for system mode. Explicit SUDO/DOAS overrides are
# checked before the automatic sudo-then-doas lookup. --user and root need no
# helper. The helper is only used for the final install/removal paths.
resolve_priv_helper() {
    local candidate
    for candidate in "${SUDO:-}" "${DOAS:-}"; do
        [ -n "$candidate" ] || continue
        command -v "$candidate" >/dev/null 2>&1 ||
            die "privilege helper not found or not executable: $candidate"
        PRIV_CMD=("$candidate")
        PRIV_NAME="$candidate"
        return 0
    done

    if command -v sudo >/dev/null 2>&1; then
        PRIV_CMD=(sudo)
        PRIV_NAME="sudo"
        return 0
    fi
    if command -v doas >/dev/null 2>&1; then
        PRIV_CMD=(doas)
        PRIV_NAME="doas"
        return 0
    fi
    die "a system install needs root or sudo/doas; use --user, install sudo or doas, or set SUDO/DOAS to the helper path"
}

# Run a privileged command only for the final copy/removal in system mode.
# --user always runs as the invoking user, including cleanup.
run_priv() {
    if [ "$MODE" = system ] && ! is_root; then
        [ "${#PRIV_CMD[@]}" -gt 0 ] ||
            die "no privilege helper selected for system mode"
        "${PRIV_CMD[@]}" "$@"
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
        HELPER_DIR="$SYSTEM_HELPER_DIR"
        POLICY_DIR="$SYSTEM_POLICY_DIR"
    else
        [ -n "${HOME:-}" ] || die "HOME is not set; cannot resolve the --user install paths"
        BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
        APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
        ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
        HELPER_DIR=""
        POLICY_DIR=""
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
            die "--user must run as your normal user, not root (do not use sudo/doas)"
        fi
        return 0
    fi

    if ! is_root; then
        resolve_priv_helper
        log "using $PRIV_NAME for the final system copy/removal"
    fi
    if is_root && [ "$DO_UNINSTALL" -eq 0 ]; then
        warn "running as root; the build will create root-owned files in $ROOT/target"
        warn "prefer running the installer as your normal user; it uses sudo/doas only for the final copy"
    fi
}

check_tools() {
    command -v cargo >/dev/null 2>&1 ||
        die "cargo not found; install a recent Rust toolchain with your distribution's package manager or from https://rustup.rs"
}

# Distribution rustc packages are often older than MIN_RUSTC (Debian stable,
# Ubuntu LTS), and old cargo versions fail with unrelated lockfile errors, so
# say so up front. Only a warning: rustup may provide a newer cargo.
check_rustc_version() {
    local text version major minor
    command -v rustc >/dev/null 2>&1 || return 0
    text="$(rustc --version 2>/dev/null)" || return 0
    version="${text#rustc }"
    version="${version%% *}"
    major="${version%%.*}"
    minor="${version#*.}"
    minor="${minor%%.*}"
    case "$major$minor" in
    '' | *[!0-9]*) return 0 ;;
    esac
    if [ "$major" -lt "${MIN_RUSTC%%.*}" ] ||
        { [ "$major" -eq "${MIN_RUSTC%%.*}" ] && [ "$minor" -lt "${MIN_RUSTC#*.}" ]; }; then
        warn "rustc $version is older than the $MIN_RUSTC needed to build $BIN_NAME; install a current toolchain with rustup (https://rustup.rs)"
    fi
}

# Distro-neutral hints only. Package names differ, so the installer never probes
# a package database or prints an install command.
check_build_hints() {
    if ! command -v pkg-config >/dev/null 2>&1; then
        warn "pkg-config not found; GPUI needs it at build time (often packaged as pkgconf or pkg-config)"
    fi
    if ! command -v cc >/dev/null 2>&1 &&
        ! command -v gcc >/dev/null 2>&1 &&
        ! command -v clang >/dev/null 2>&1; then
        warn "no C compiler found; GPUI needs gcc or clang at build time"
    fi
    if ! command -v vulkaninfo >/dev/null 2>&1; then
        warn "vulkaninfo not found; GPUI needs a working Vulkan driver at runtime (package names vary by distribution)"
    fi
}

check_backend() {
    if ! { command -v gpclient >/dev/null 2>&1 && command -v gpauth >/dev/null 2>&1; } &&
        ! command -v globalprotect >/dev/null 2>&1; then
        warn "no GlobalProtect backend found on PATH (free backend needs gpclient and gpauth; official backend needs globalprotect)"
        warn "install globalprotect-openconnect from your distribution, the AUR or https://github.com/yuezk/GlobalProtect-openconnect/releases,"
        warn "or install the official GlobalProtect CLI; see docs/INSTALL.md for platform notes"
    fi
}

check_polkit_hint() {
    if [ "$MODE" = system ] && ! command -v pkexec >/dev/null 2>&1; then
        warn "pkexec not found; install polkit (or policykit-1 on older Debian/Ubuntu) to connect without a password"
        warn "Portalis will fall back to sudo/doas, or the polkit helper will be unavailable"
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
    check_rustc_version
    check_build_hints
    check_backend
    check_polkit_hint

    [ -f "$DESKTOP_SRC" ] || die "missing desktop entry: $DESKTOP_SRC"
    [ -f "$ICON_SRC" ] || die "missing icon: $ICON_SRC"
    if [ "$MODE" = system ]; then
        [ -f "$HELPER_SRC" ] || die "missing privilege helper: $HELPER_SRC"
        [ -f "$POLICY_SRC" ] || die "missing polkit policy: $POLICY_SRC"
    fi

    log "building $BIN_NAME (release) in $TARGET_DIR"
    (
        cd -- "$ROOT"
        cargo build --release -p "$BIN_NAME"
        cargo build --release -p portalis-helper --bin portalis-helper
    ) || die "cargo build failed"

    BIN_SRC="$TARGET_DIR/release/$BIN_NAME"
    [ -x "$BIN_SRC" ] || die "build succeeded but $BIN_SRC is missing or not executable"
    VPN_HELPER_BIN="$TARGET_DIR/release/portalis-helper"
    [ -x "$VPN_HELPER_BIN" ] || die "build succeeded but $VPN_HELPER_BIN is missing or not executable"

    log "installing $APP_NAME desktop app ($MODE mode)"
    install_file "$BIN_SRC" "$BIN_DIR/$BIN_NAME" 755
    install_file "$DESKTOP_SRC" "$APP_DIR/$APP_NAME.desktop" 644
    install_file "$ICON_SRC" "$ICON_DIR/$APP_NAME.svg" 644
    if [ "$MODE" = system ]; then
        install_file "$VPN_HELPER_BIN" "$HELPER_DIR/portalis-helper" 755
        install_file "$HELPER_SRC" "$HELPER_DIR/portalis-privilege-setup" 755
        install_file "$POLICY_SRC" "$POLICY_DIR/io.github.md2sa.portalis.policy" 644
    fi
    refresh_desktop_database

    log "installed $BIN_DIR/$BIN_NAME"
    log "installed $APP_DIR/$APP_NAME.desktop"
    log "installed $ICON_DIR/$APP_NAME.svg"
    if [ "$MODE" = system ]; then
        log "installed $HELPER_DIR/portalis-helper"
        log "installed $HELPER_DIR/portalis-privilege-setup"
        log "installed $POLICY_DIR/io.github.md2sa.portalis.policy"
    else
        log "note: skipping the polkit policy and helpers; polkit needs system paths ($SYSTEM_HELPER_DIR and $SYSTEM_POLICY_DIR)"
    fi

    if [ "$MODE" = system ]; then
        log "run 'portalis' or launch portalis from the application menu"
    else
        case ":${PATH:-}:" in
        *":$BIN_DIR:"*) ;;
        *)
            warn "$BIN_DIR is not in PATH; add it to launch 'portalis' from a terminal"
            ;;
        esac
        log "run '$BIN_DIR/portalis' or launch portalis from the application menu"
        log "if the menu entry does not launch, make sure $BIN_DIR is in your session PATH"
    fi
}

uninstall_all() {
    local paths=(
        "$BIN_DIR/$BIN_NAME"
        "$APP_DIR/$APP_NAME.desktop"
        "$ICON_DIR/$APP_NAME.svg"
    )
    if [ "$MODE" = system ]; then
        paths+=(
            "$HELPER_DIR/portalis-helper"
            "$HELPER_DIR/portalis-privilege-setup"
            "$POLICY_DIR/io.github.md2sa.portalis.policy"
        )
    fi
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
    if [ "$MODE" != system ]; then
        log "note: the system polkit policy and helpers are left untouched in user mode"
    fi
    log "configuration in ~/.config/portalis was left untouched"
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
