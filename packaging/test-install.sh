#!/usr/bin/env bash
#
# test-install.sh - install one built artifact in a clean container and check it.
#
# Usage (as root, inside a fresh distribution image):
#   test-install.sh deb|rpm|tarball ARTIFACT_DIR
#
# Checks: the package manager resolves every dependency from the distribution
# repositories, the expected files land in place with safe ownership and modes,
# the root helper's refusal paths work, the desktop entry validates when
# desktop-file-validate is installable, `ldd` reports no missing library, the
# runtime-loaded libraries (Vulkan loader, Wayland client) are present, the
# binary starts far enough to reach GPUI (no loader error), and removal deletes
# the files again. No display is available, so the app itself is expected to
# exit without a window.
#
# On systems without glibc (for example Alpine/musl) the prebuilt binary is
# expected to fail; the script exits non-zero with a clear message so the
# caller can mark the target expected-unsupported.
#
set -euo pipefail

FORMAT="${1:?format: deb|rpm|tarball}"
DIR="${2:?artifact directory}"

pass() { printf 'PASS %s\n' "$*"; }
fail() {
    printf 'FAIL %s\n' "$*" >&2
    exit 1
}
warn() { printf 'WARN %s\n' "$*"; }
skip() { printf 'SKIP %s\n' "$*"; }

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

# shellcheck disable=SC1091
. /etc/os-release
printf '=== %s: %s %s ===\n' "$FORMAT" "${ID:-?}" "${VERSION_ID:-rolling}"

# Describe the C library without assuming ldd works (Void's ldd is a bash
# script and the base image has no bash; musl ldd reports musl).
detect_libc() {
    local out=""
    if command -v ldd >/dev/null 2>&1 && out="$(ldd --version 2>&1 | head -n1)" && [ -n "$out" ]; then
        printf '%s\n' "$out"
        return 0
    fi
    if command -v getconf >/dev/null 2>&1 && out="$(getconf GNU_LIBC_VERSION 2>/dev/null)" && [ -n "$out" ]; then
        printf '%s\n' "$out"
        return 0
    fi
    if [ -x /lib/x86_64-linux-gnu/libc.so.6 ]; then
        /lib/x86_64-linux-gnu/libc.so.6 2>&1 | head -n1 || true
        return 0
    fi
    if [ -x /lib64/libc.so.6 ]; then
        /lib64/libc.so.6 2>&1 | head -n1 || true
        return 0
    fi
    if [ -x /lib/libc.so.6 ]; then
        /lib/libc.so.6 2>&1 | head -n1 || true
        return 0
    fi
    if [ -e /lib/ld-musl-x86_64.so.1 ]; then
        printf 'musl libc\n'
        return 0
    fi
    printf 'unknown libc\n'
}
LIBC_DESC="$(detect_libc)"
printf 'glibc: %s\n' "$LIBC_DESC"
if grep -Eqi 'musl' <<<"$LIBC_DESC" || ! grep -Eqi 'glibc|gnu c library|gnu libc' <<<"$LIBC_DESC"; then
    fail "unsupported C library ($LIBC_DESC): the prebuilt binary links against glibc"
fi

PREFIX=/usr
case "$FORMAT" in
deb)
    pkg="$(one 'portalis_*.deb')"
    pkg_install "$pkg" || fail "apt could not install $(basename "$pkg")"
    pass "apt install ./$(basename "$pkg") resolved all dependencies"
    dpkg -s portalis | sed -n 's/^\(Version\|Depends\|Recommends\): /  \1: /p'
    ;;
rpm)
    pkg="$(one 'portalis-*.rpm')"
    if command -v dnf >/dev/null 2>&1; then
        pkg_install "$pkg" || fail "dnf could not install $(basename "$pkg")"
        pass "dnf install ./$(basename "$pkg") resolved all dependencies"
    elif command -v zypper >/dev/null 2>&1; then
        pkg_install "$pkg" || fail "zypper could not install $(basename "$pkg")"
        pass "zypper install ./$(basename "$pkg") resolved all dependencies"
    else
        fail "no dnf or zypper to install $(basename "$pkg")"
    fi
    rpm -q portalis
    rpm -qR portalis | sed 's/^/  requires: /'
    ;;
tarball)
    tgz="$(one 'portalis-*-linux-gnu.tar.gz')"
    # The tarball does not pull in libraries; install the documented runtime
    # set the way a user would, then run its install.sh.
    if command -v apt-get >/dev/null 2>&1; then
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 ||
            fail "could not install tarball runtime libraries with apt"
    elif command -v dnf >/dev/null 2>&1; then
        pkg_install libxcb libxkbcommon libxkbcommon-x11 libwayland-client vulkan-loader ||
            fail "could not install tarball runtime libraries with dnf"
    elif command -v zypper >/dev/null 2>&1; then
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 ||
            fail "could not install tarball runtime libraries with zypper"
    elif command -v pacman >/dev/null 2>&1; then
        pkg_install libxcb libxkbcommon libxkbcommon-x11 wayland vulkan-icd-loader ||
            fail "could not install tarball runtime libraries with pacman"
    elif command -v xbps-install >/dev/null 2>&1; then
        pkg_install libxcb libxkbcommon libxkbcommon-x11 wayland vulkan-loader ||
            fail "could not install tarball runtime libraries with xbps"
    else
        fail "no supported package manager for tarball runtime libraries"
    fi
    work="$(mktemp -d)"
    tar -xzf "$tgz" -C "$work"
    root="$(echo "$work"/portalis-*)"
    "$root/install.sh" --help >/dev/null || fail "install.sh --help"
    "$root/install.sh" || fail "install.sh (system)"
    pass "install.sh installed into /usr/local"
    PREFIX=/usr/local
    ;;
*) fail "unknown format: $FORMAT" ;;
esac

# The polkit policy and privilege helper always live at fixed system paths
# so the policy's exec.path annotation resolves, even for a tarball that
# installs the app itself under /usr/local.
SYSTEM_PREFIX=/usr
VPN_HELPER="$SYSTEM_PREFIX/libexec/portalis/portalis-helper"
HELPER="$SYSTEM_PREFIX/libexec/portalis/portalis-privilege-setup"
POLICY="$SYSTEM_PREFIX/share/polkit-1/actions/io.github.md2sa.portalis.policy"

for f in \
    "$PREFIX/bin/portalis" \
    "$PREFIX/share/applications/portalis.desktop" \
    "$PREFIX/share/icons/hicolor/scalable/apps/portalis.svg" \
    "$PREFIX/share/icons/hicolor/256x256/apps/portalis.png" \
    "$VPN_HELPER" \
    "$HELPER" \
    "$POLICY"; do
    [ -f "$f" ] || fail "missing $f"
done
[ -x "$PREFIX/bin/portalis" ] || fail "$PREFIX/bin/portalis is not executable"
[ -x "$VPN_HELPER" ] || fail "$VPN_HELPER is not executable"
[ "$(stat -c '%a' "$VPN_HELPER")" = 755 ] || fail "$VPN_HELPER mode is not 755"
[ -x "$HELPER" ] || fail "$HELPER is not executable"
[ "$(stat -c '%a' "$HELPER")" = 755 ] || fail "$HELPER mode is not 755"
[ "$(stat -c '%a' "$POLICY")" = 644 ] || fail "$POLICY mode is not 644"
for action in io.github.md2sa.portalis.privilege-setup io.github.md2sa.portalis.helper; do
    grep -q "id=\"$action\"" "$POLICY" || fail "policy missing action $action"
done
for f in "$VPN_HELPER" "$HELPER" "$POLICY"; do
    uid="$(stat -c '%u' "$f")"
    [ "$uid" = 0 ] || fail "$f is owned by uid $uid, not root"
    mode="$(stat -c '%a' "$f")"
    if [ $((0$mode & 0022)) -ne 0 ]; then
        fail "$f mode $mode is group- or world-writable"
    fi
done
pass "binary, desktop entry, icons, helpers and polkit policy (both actions) installed under $PREFIX; root-owned, safe modes"

# Inspect the dynamic dependencies. Void's base image has no bash for ldd, so
# fall back to the glibc dynamic loader directly.
dynamic_deps() {
    local bin="$1" out loader
    if command -v ldd >/dev/null 2>&1 && ldd --version >/dev/null 2>&1; then
        ldd "$bin" 2>&1 || true
        return 0
    fi
    for loader in /lib64/ld-linux-x86-64.so.2 /lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 /lib/ld-linux-x86-64.so.2; do
        if [ -x "$loader" ]; then
            "$loader" --list "$bin" 2>&1 || true
            return 0
        fi
    done
    return 1
}
deps="$(dynamic_deps "$PREFIX/bin/portalis")" || fail "cannot inspect dynamic dependencies (no working ldd or loader)"
if grep -Eq 'not found|error while loading shared libraries|version .GLIBC_[0-9.]+. not found|symbol lookup error' <<<"$deps"; then
    printf '%s\n' "$deps" | head -n 8 >&2
    fail "ldd reports missing libraries or glibc symbols"
fi
pass "ldd: no missing libraries"

# GPUI dlopens these; the package must have pulled them in. Some distros
# (Void glibc) keep an empty ld.so.conf, so also look in the standard dirs.
present="$(ldconfig -p 2>/dev/null || true)"
for soname in libvulkan.so.1 libwayland-client.so.0; do
    if grep -q "$soname" <<<"$present"; then
        continue
    fi
    found=0
    for libdir in /lib /usr/lib /lib64 /usr/lib64 \
        /lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu /usr/local/lib; do
        if [ -e "$libdir/$soname" ]; then
            found=1
            break
        fi
    done
    [ "$found" -eq 1 ] || fail "$soname not installed (runtime-loaded by GPUI)"
done
pass "runtime-loaded libraries present (libvulkan.so.1, libwayland-client.so.0)"

# The helper must refuse a direct root invocation without PKEXEC_UID and must
# not die from a signal. check with PKEXEC_UID=0 must succeed.
set +e
helper_out="$(env -u PKEXEC_UID "$VPN_HELPER" check 2>&1 </dev/null)"
helper_rc=$?
set -e
if [ "$helper_rc" -eq 0 ]; then
    fail "portalis-helper without PKEXEC_UID exited 0"
fi
if [ "$helper_rc" -ge 128 ]; then
    printf '%s\n' "$helper_out" >&2
    fail "portalis-helper without PKEXEC_UID died from a signal (exit $helper_rc)"
fi
set +e
check_out="$(env -u PKEXEC_UID PKEXEC_UID=0 "$VPN_HELPER" check 2>&1 </dev/null)"
check_rc=$?
set -e
if [ "$check_rc" -ne 0 ]; then
    printf '%s\n' "$check_out" >&2
    fail "PKEXEC_UID=0 portalis-helper check exited $check_rc"
fi
pass "helper refusal paths: missing PKEXEC_UID exits $helper_rc cleanly; PKEXEC_UID=0 check exits 0"

# pkexec should come in with the package (or be recommended). Missing pkexec
# is a WARN, not a failure, so packages can fix their metadata separately.
if command -v pkexec >/dev/null 2>&1; then
    pass "pkexec is available ($(command -v pkexec))"
else
    meta=""
    case "$FORMAT" in
    deb) meta="$(dpkg -s portalis 2>/dev/null | sed -n 's/^\(Depends\|Recommends\): /\1: /p' || true)" ;;
    rpm) meta="$(rpm -qR portalis 2>/dev/null || true; rpm -q --recommends portalis 2>/dev/null || true)" ;;
    esac
    if grep -Eqi 'polkit|pkexec' <<<"$meta"; then
        warn "pkexec not installed after dependency resolution (package metadata mentions polkit)"
    else
        warn "pkexec not installed after dependency resolution (package metadata does not mention polkit)"
    fi
fi

# desktop-file-validate is a nice-to-have; install it when the distro has it.
if ! command -v desktop-file-validate >/dev/null 2>&1; then
    pkg_install desktop-file-utils >/dev/null 2>&1 || true
fi
if command -v desktop-file-validate >/dev/null 2>&1; then
    if ! desktop-file-validate "$PREFIX/share/applications/portalis.desktop" >/tmp/dfv.out 2>&1; then
        cat /tmp/dfv.out >&2
        fail "desktop-file-validate rejected portalis.desktop"
    fi
    pass "desktop-file-validate passed"
else
    skip "desktop-file-validate (desktop-file-utils not installable here)"
fi

# No display here: the app must start (dynamic loader OK) and then fail on
# the missing display, not on a missing library or symbol version.
set +e
out="$(env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR=/tmp HOME=/tmp \
    timeout 20 "$PREFIX/bin/portalis" 2>&1)"
rc=$?
set -e
if grep -Eq 'error while loading shared libraries|version .GLIBC_[0-9.]+. not found|symbol lookup error' <<<"$out"; then
    printf '%s\n' "$out" | head -n 5 >&2
    fail "portalis failed in the dynamic loader"
fi
[ "$rc" -ne 127 ] || fail "portalis exit 127"
pass "portalis starts headless and exits without a loader error (exit $rc: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-120))"

case "$FORMAT" in
deb) apt-get remove -y -qq portalis >/dev/null ;;
rpm)
    if command -v dnf >/dev/null 2>&1; then dnf remove -y -q portalis >/dev/null; else rpm -e portalis; fi
    ;;
tarball) "$root/install.sh" --uninstall >/dev/null ;;
esac
[ ! -e "$PREFIX/bin/portalis" ] || fail "binary still present after removal"
[ ! -e "$PREFIX/share/applications/portalis.desktop" ] || fail "desktop entry still present after removal"
[ ! -e "$VPN_HELPER" ] || fail "VPN helper still present after removal"
[ ! -e "$HELPER" ] || fail "privilege helper still present after removal"
[ ! -e "$POLICY" ] || fail "polkit policy still present after removal"
pass "removal deletes the installed files"
