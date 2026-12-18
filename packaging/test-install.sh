#!/usr/bin/env bash
#
# test-install.sh - install one built artifact in a clean container and check it.
#
# Usage (as root, inside a fresh distribution image):
#   test-install.sh deb|rpm|tarball ARTIFACT_DIR
#
# Checks: the package manager resolves every dependency from the distribution
# repositories, the expected files land in place, `ldd` reports no missing
# library, the runtime-loaded libraries (Vulkan loader, Wayland client) are
# present, the binary starts far enough to reach GPUI (no loader error), and
# removal deletes the files again. No display is available, so the app itself
# is expected to exit without a window.
#
set -euo pipefail

FORMAT="${1:?format: deb|rpm|tarball}"
DIR="${2:?artifact directory}"

pass() { printf 'PASS %s\n' "$*"; }
fail() {
    printf 'FAIL %s\n' "$*" >&2
    exit 1
}

pkg_install() {
    if command -v apt-get >/dev/null 2>&1; then
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends "$@" >/dev/null
    elif command -v dnf >/dev/null 2>&1; then
        dnf install -y -q --setopt=install_weak_deps=False "$@" >/dev/null
    elif command -v zypper >/dev/null 2>&1; then
        zypper --non-interactive --quiet install --no-recommends --allow-unsigned-rpm "$@" >/dev/null
    else
        fail "no supported package manager"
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
printf 'glibc: %s\n' "$(ldd --version 2>&1 | head -n1)"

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
        dnf install -y -q --setopt=install_weak_deps=False "$pkg" >/dev/null ||
            fail "dnf could not install $(basename "$pkg")"
        pass "dnf install ./$(basename "$pkg") resolved all dependencies"
    else
        pkg_install "$pkg" || fail "zypper could not install $(basename "$pkg")"
        pass "zypper install ./$(basename "$pkg") resolved all dependencies"
    fi
    rpm -q portalis
    rpm -qR portalis | sed 's/^/  requires: /'
    ;;
tarball)
    tgz="$(one 'portalis-*-linux-gnu.tar.gz')"
    # The tarball does not pull in libraries; install the documented runtime
    # set the way a user would, then run its install.sh.
    if command -v apt-get >/dev/null 2>&1; then
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1
    elif command -v dnf >/dev/null 2>&1; then
        pkg_install libxcb libxkbcommon libxkbcommon-x11 libwayland-client vulkan-loader
    else
        pkg_install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1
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
pass "binary, desktop entry, icons, helpers and polkit policy (both actions) installed under $PREFIX"

if ldd "$PREFIX/bin/portalis" | grep 'not found'; then
    fail "ldd reports missing libraries"
fi
pass "ldd: no missing libraries"

# GPUI dlopens these; the package must have pulled them in.
for soname in libvulkan.so.1 libwayland-client.so.0; do
    grep -q "$soname" <<<"$(ldconfig -p)" || fail "$soname not installed (runtime-loaded by GPUI)"
done
pass "runtime-loaded libraries present (libvulkan.so.1, libwayland-client.so.0)"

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
