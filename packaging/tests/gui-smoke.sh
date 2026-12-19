#!/usr/bin/env bash
#
# gui-smoke.sh - install an artifact in a clean container and start the GUI
# against a headless Wayland compositor (sway) with Mesa's lavapipe software
# Vulkan driver. An X11 attempt with Xvfb is informational only.
#
# Usage (as root, inside a fresh distribution image):
#   gui-smoke.sh deb|rpm|tarball ARTIFACT_DIR [LABEL]
#
# Screenshots are written to ARTIFACT_DIR/smoke-LABEL-wayland.png.
#
set -euo pipefail

FORMAT="${1:?format: deb|rpm|tarball}"
DIR="${2:?artifact directory}"
LABEL="${3:-$FORMAT}"

LOG=/tmp/portalis-smoke-logs
XDG_DIR=/tmp/portalis-smoke-xdg
HOME_DIR=/tmp/portalis-smoke-home
SWAY_PID=""
APP_PID=""
XVFB_PID=""
XAPP_PID=""

pass() { printf 'PASS %s\n' "$*"; }
fail() {
    printf 'FAIL %s\n' "$*" >&2
    exit 1
}
warn() { printf 'WARN %s\n' "$*"; }
skip() { printf 'SKIP %s\n' "$*"; }

stop_pid() {
    local pid="${1:-}" i
    [ -n "$pid" ] || return 0
    if kill -0 "$pid" 2>/dev/null; then
        kill "$pid" 2>/dev/null || true
        for ((i = 0; i < 50; i++)); do
            kill -0 "$pid" 2>/dev/null || break
            sleep 0.1
        done
        kill -9 "$pid" 2>/dev/null || true
    fi
    wait "$pid" 2>/dev/null || true
}

cleanup() {
    stop_pid "$APP_PID"
    stop_pid "$XAPP_PID"
    stop_pid "$SWAY_PID"
    stop_pid "$XVFB_PID"
}
trap cleanup EXIT HUP INT TERM

PKG_REFRESHED=0
pkg_refresh() {
    [ "$PKG_REFRESHED" -eq 0 ] || return 0
    if command -v apt-get >/dev/null 2>&1; then
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq >/dev/null
    elif command -v pacman >/dev/null 2>&1; then
        pacman -Sy --noconfirm >/dev/null
    elif command -v xbps-install >/dev/null 2>&1; then
        xbps-install -S >/dev/null
    fi
    PKG_REFRESHED=1
}

pkg_install() {
    pkg_refresh
    if command -v apt-get >/dev/null 2>&1; then
        export DEBIAN_FRONTEND=noninteractive
        apt-get install -y -qq --no-install-recommends "$@" >/dev/null
    elif command -v dnf >/dev/null 2>&1; then
        dnf install -y -q --setopt=install_weak_deps=False "$@" >/dev/null
    elif command -v zypper >/dev/null 2>&1; then
        zypper --non-interactive --quiet install --no-recommends --allow-unsigned-rpm "$@" >/dev/null
    elif command -v pacman >/dev/null 2>&1; then
        pacman -S --noconfirm --needed "$@" >/dev/null
    elif command -v xbps-install >/dev/null 2>&1; then
        xbps-install -y "$@" >/dev/null
    else
        return 1
    fi
}

one() {
    # shellcheck disable=SC2206 # $1 is a glob pattern
    local matches=("$DIR"/$1)
    [ "${#matches[@]}" -eq 1 ] && [ -f "${matches[0]}" ] || fail "expected exactly one $1 in $DIR"
    printf '%s\n' "${matches[0]}"
}

install_gui_deps() {
    if apt-get --version >/dev/null 2>&1; then
        pkg_install sway grim mesa-vulkan-drivers ||
            fail "could not install sway, grim and mesa-vulkan-drivers with apt"
    elif command -v dnf >/dev/null 2>&1; then
        pkg_install sway grim mesa-vulkan-drivers ||
            fail "could not install sway, grim and mesa-vulkan-drivers with dnf"
    elif command -v zypper >/dev/null 2>&1; then
        pkg_install sway grim Mesa-vulkan-device-select ||
            fail "could not install sway, grim and Mesa Vulkan drivers with zypper"
    else
        fail "no supported package manager for GUI test dependencies"
    fi
}

install_optional_x11() {
    if ! command -v Xvfb >/dev/null 2>&1; then
        if command -v apt-get >/dev/null 2>&1; then
            pkg_install xvfb x11-utils xdotool >/dev/null 2>&1 || true
        elif command -v dnf >/dev/null 2>&1; then
            pkg_install xorg-x11-server-Xvfb xwininfo xdotool >/dev/null 2>&1 || true
        fi
    fi
}

# shellcheck disable=SC1091
. /etc/os-release
printf '=== smoke %s: %s %s ===\n' "$FORMAT" "${ID:-?}" "${VERSION_ID:-rolling}"
mkdir -p "$LOG"
rm -rf "$XDG_DIR" "$HOME_DIR"
mkdir -p "$XDG_DIR" "$HOME_DIR"
chmod 700 "$XDG_DIR"

PREFIX=/usr
artifact_installed=0
case "$FORMAT" in
deb)
    pkg="$(one 'portalis_*.deb')"
    pkg_install "$pkg" || fail "apt could not install $(basename "$pkg")"
    pass "installed $(basename "$pkg")"
    artifact_installed=1
    ;;
rpm)
    pkg="$(one 'portalis-*.rpm')"
    if command -v dnf >/dev/null 2>&1; then
        pkg_install "$pkg" || fail "dnf could not install $(basename "$pkg")"
    elif command -v zypper >/dev/null 2>&1; then
        pkg_install "$pkg" || fail "zypper could not install $(basename "$pkg")"
    else
        fail "no dnf or zypper to install $(basename "$pkg")"
    fi
    pass "installed $(basename "$pkg")"
    artifact_installed=1
    ;;
tarball)
    tgz="$(one 'portalis-*-linux-gnu.tar.gz')"
    if command -v apt-get >/dev/null 2>&1; then
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 ||
            fail "could not install tarball runtime libraries with apt"
    elif command -v dnf >/dev/null 2>&1; then
        pkg_install libxcb libxkbcommon libxkbcommon-x11 libwayland-client vulkan-loader ||
            fail "could not install tarball runtime libraries with dnf"
    elif command -v zypper >/dev/null 2>&1; then
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 ||
            fail "could not install tarball runtime libraries with zypper"
    else
        pkg_install libxcb libxkbcommon libxkbcommon-x11 wayland vulkan-loader ||
            fail "could not install tarball runtime libraries"
    fi
    work="$(mktemp -d)"
    tar -xzf "$tgz" -C "$work"
    root="$(echo "$work"/portalis-*)"
    "$root/install.sh" || fail "install.sh (system)"
    PREFIX=/usr/local
    pass "installed tarball via install.sh into /usr/local"
    artifact_installed=1
    ;;
*) fail "unknown format: $FORMAT" ;;
esac
[ "$artifact_installed" -eq 1 ] || fail "artifact was not installed"
[ -x "$PREFIX/bin/portalis" ] || fail "$PREFIX/bin/portalis missing after install"

install_gui_deps
pass "GUI dependencies installed (sway, grim, mesa-vulkan-drivers)"

install_optional_x11

# ---------------------------------------------------------------- Wayland ---
export XDG_RUNTIME_DIR="$XDG_DIR"
export HOME="$HOME_DIR"
export XDG_CONFIG_HOME="$HOME_DIR/.config"
export XDG_CACHE_HOME="$HOME_DIR/.cache"
export XDG_DATA_HOME="$HOME_DIR/.local/share"
mkdir -p "$XDG_CONFIG_HOME/sway" "$XDG_CACHE_HOME" "$XDG_DATA_HOME"
printf 'output * bg #1b1b1b solid_color\n' >"$XDG_CONFIG_HOME/sway/config"

export WLR_BACKENDS=headless
export WLR_LIBINPUT_NO_DEVICES=1
export WLR_RENDERER=pixman
export WLR_HEADLESS_OUTPUTS=1
export XDG_SESSION_TYPE=wayland

SWAY_BIN="$(command -v sway)"
# Fedora's sway carries file capability cap_sys_nice=ep, which a rootless
# container cannot execute (EPERM). A plain copy drops the xattr.
if ! "$SWAY_BIN" --version >/dev/null 2>&1; then
    cp -- "$SWAY_BIN" /tmp/portalis-smoke-sway
    chmod 755 /tmp/portalis-smoke-sway
    SWAY_BIN=/tmp/portalis-smoke-sway
fi
"$SWAY_BIN" --unsupported-gpu >"$LOG/sway.log" 2>&1 &
SWAY_PID=$!

wayland_sock=""
for ((i = 0; i < 100; i++)); do
    for cand in "$XDG_RUNTIME_DIR"/wayland-*; do
        if [ -S "$cand" ]; then
            wayland_sock="$cand"
            break
        fi
    done
    [ -z "$wayland_sock" ] || break
    if ! kill -0 "$SWAY_PID" 2>/dev/null; then
        cat "$LOG/sway.log" >&2
        fail "sway exited before creating a Wayland socket"
    fi
    sleep 0.1
done
if [ -z "$wayland_sock" ]; then
    cat "$LOG/sway.log" >&2
    fail "sway did not create a Wayland socket within 10s"
fi
export WAYLAND_DISPLAY
WAYLAND_DISPLAY="$(basename "$wayland_sock")"

SWAYSOCK=""
for cand in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do
    if [ -S "$cand" ]; then
        SWAYSOCK="$cand"
        break
    fi
done
if [ -z "$SWAYSOCK" ]; then
    cat "$LOG/sway.log" >&2
    fail "sway IPC socket not found"
fi
export SWAYSOCK

for ((i = 0; i < 50; i++)); do
    if swaymsg -t get_tree >/dev/null 2>&1; then
        break
    fi
    sleep 0.1
done
swaymsg -t get_tree >/dev/null 2>&1 || {
    cat "$LOG/sway.log" >&2
    fail "swaymsg cannot talk to sway"
}
pass "sway headless running (WAYLAND_DISPLAY=$WAYLAND_DISPLAY)"

"$PREFIX/bin/portalis" --settings >"$LOG/app-wayland.out" 2>"$LOG/app-wayland.err" &
APP_PID=$!

found_home=0
found_settings=0
for ((i = 0; i < 40; i++)); do
    tree="$(swaymsg -t get_tree 2>/dev/null || true)"
    if grep -Eq '"name": *"portalis"' <<<"$tree"; then
        found_home=1
    fi
    if grep -Eq '"name": *"portalis Settings"' <<<"$tree"; then
        found_settings=1
    fi
    if [ "$found_home" -eq 1 ] && [ "$found_settings" -eq 1 ]; then
        break
    fi
    if ! kill -0 "$APP_PID" 2>/dev/null; then
        break
    fi
    sleep 0.5
done

if [ "$found_home" -ne 1 ] || [ "$found_settings" -ne 1 ]; then
    printf '%s\n' "--- portalis stderr ---" >&2
    cat "$LOG/app-wayland.err" >&2 || true
    printf '%s\n' "--- portalis stdout ---" >&2
    cat "$LOG/app-wayland.out" >&2 || true
    printf '%s\n' "--- sway log ---" >&2
    cat "$LOG/sway.log" >&2 || true
    printf '%s\n' "--- sway tree ---" >&2
    swaymsg -t get_tree >&2 2>&1 || true
    fail "Wayland smoke: expected windows 'portalis' and 'portalis Settings' (home=$found_home settings=$found_settings)"
fi
pass "Wayland smoke: windows 'portalis' and 'portalis Settings' appeared"

if command -v grim >/dev/null 2>&1; then
    shot="$DIR/smoke-$LABEL-wayland.png"
    if grim "$shot" >/dev/null 2>"$LOG/grim.err"; then
        pass "Wayland screenshot saved to $shot"
    else
        cat "$LOG/grim.err" >&2 || true
        fail "grim could not capture the Wayland output"
    fi
else
    skip "grim is not available; no Wayland screenshot taken"
fi

stop_pid "$APP_PID"
APP_PID=""
stop_pid "$SWAY_PID"
SWAY_PID=""

# ------------------------------------------------------------------- X11 ---
# GPUI is built with X11 support; exercise it when Xvfb and a window lister
# are available. This path is informational and never fails the smoke step.
if ! command -v Xvfb >/dev/null 2>&1; then
    warn "X11 smoke skipped (informational): Xvfb is not available"
elif ! command -v xwininfo >/dev/null 2>&1 && ! command -v xdotool >/dev/null 2>&1; then
    warn "X11 smoke skipped (informational): no xwininfo or xdotool to list windows"
else
    DISPLAY_NUM=":97"
    Xvfb "$DISPLAY_NUM" -screen 0 1280x800x24 -nolisten tcp >"$LOG/xvfb.log" 2>&1 &
    XVFB_PID=$!
    x_ready=0
    for ((i = 0; i < 100; i++)); do
        if [ -S /tmp/.X11-unix/X97 ]; then
            x_ready=1
            break
        fi
        if ! kill -0 "$XVFB_PID" 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
    if [ "$x_ready" -ne 1 ]; then
        warn "X11 smoke skipped (informational): Xvfb did not start"
        cat "$LOG/xvfb.log" >&2 || true
        stop_pid "$XVFB_PID"
        XVFB_PID=""
    else
        env -u WAYLAND_DISPLAY -u SWAYSOCK DISPLAY="$DISPLAY_NUM" \
            XDG_SESSION_TYPE=x11 HOME="$HOME" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" \
            "$PREFIX/bin/portalis" --settings \
            >"$LOG/app-x11.out" 2>"$LOG/app-x11.err" &
        XAPP_PID=$!
        x_home=0
        x_settings=0
        for ((i = 0; i < 40; i++)); do
            if command -v xwininfo >/dev/null 2>&1; then
                xtree="$(xwininfo -root -tree -display "$DISPLAY_NUM" 2>/dev/null || true)"
                if grep -Fq '"portalis"' <<<"$xtree"; then x_home=1; fi
                if grep -Fq '"portalis Settings"' <<<"$xtree"; then x_settings=1; fi
            else
                if DISPLAY="$DISPLAY_NUM" xdotool search --name '^portalis$' >/dev/null 2>&1; then x_home=1; fi
                if DISPLAY="$DISPLAY_NUM" xdotool search --name '^portalis Settings$' >/dev/null 2>&1; then x_settings=1; fi
            fi
            if [ "$x_home" -eq 1 ] && [ "$x_settings" -eq 1 ]; then
                break
            fi
            if ! kill -0 "$XAPP_PID" 2>/dev/null; then
                break
            fi
            sleep 0.5
        done
        if [ "$x_home" -eq 1 ] && [ "$x_settings" -eq 1 ]; then
            pass "X11 smoke (informational): windows 'portalis' and 'portalis Settings' appeared"
        else
            warn "X11 smoke failed (informational, not fatal): home=$x_home settings=$x_settings"
            sed -n '1,20p' "$LOG/app-x11.err" >&2 || true
        fi
        stop_pid "$XAPP_PID"
        XAPP_PID=""
        stop_pid "$XVFB_PID"
        XVFB_PID=""
    fi
fi

pass "GUI smoke test completed ($FORMAT on $LABEL)"
