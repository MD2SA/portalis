#!/bin/sh
#
# test-release-installer.sh - run installers/install.sh in a clean container
# and check that a Vulkan driver is installed or asked for.
#
# Usage (as root, inside a fresh distribution image):
#   test-release-installer.sh INSTALL_SH ARTIFACT_DIR
set -eu

INSTALLER="${1:?path to installers/install.sh}"
DIR="${2:?artifact directory}"
WARNING='warning: no Vulkan driver found'
ICD_DIR=/usr/share/vulkan/icd.d
OUT=/tmp/installer.out

pass() { printf 'PASS %s\n' "$*"; }
fail() {
    printf 'FAIL %s\n' "$*" >&2
    exit 1
}

# shellcheck disable=SC1091
. /etc/os-release
printf '=== installer: %s %s ===\n' "${ID:-?}" "${VERSION_ID:-rolling}"

export DEBIAN_FRONTEND=noninteractive
if command -v apt-get >/dev/null 2>&1; then
    MANAGER=apt
    apt-get update -qq >/dev/null
    apt-get install -y -qq --no-install-recommends bash curl ca-certificates libvulkan1 >/dev/null
    ADVICE='sudo apt-get install mesa-vulkan-drivers'
elif command -v zypper >/dev/null 2>&1; then
    MANAGER=zypper
    zypper --non-interactive --quiet install --no-recommends bash curl gawk libvulkan1 >/dev/null
    ADVICE='sudo zypper install libvulkan_radeon
sudo zypper install libvulkan_intel'
elif command -v dnf >/dev/null 2>&1; then
    MANAGER=dnf
    dnf install -y -q --setopt=install_weak_deps=False gawk >/dev/null
    ADVICE='sudo dnf install mesa-vulkan-drivers'
elif command -v pacman >/dev/null 2>&1; then
    MANAGER=pacman
    pacman -Syu --noconfirm >/dev/null
    ADVICE='sudo pacman -S vulkan-radeon
sudo pacman -S vulkan-intel
sudo pacman -S nvidia-utils'
elif command -v xbps-install >/dev/null 2>&1; then
    MANAGER=xbps
    xbps-install -Syu xbps >/dev/null
    xbps-install -Sy bash curl vulkan-loader >/dev/null
    ADVICE='sudo xbps-install -S mesa-vulkan-radeon
sudo xbps-install -S mesa-vulkan-intel'
else
    fail "no supported package manager"
fi
# dnf must not have the loader yet: it skips drivers that an installed package
# already recommends without having (exclude_from_weak_autodetect).

mkdir -p /tmp/release/releases/latest
ln -s "$DIR" /tmp/release/releases/latest/download
export PORTALIS_REPO_URL=file:///tmp/release

zypper_only_requires() {
    printf '[main]\nsolver.onlyRequires = %s\n' "$1" >/tmp/zypp.conf
    export ZYPP_CONF=/tmp/zypp.conf
}

recommends() {
    case "$MANAGER:$1" in
    apt:off) echo 'APT::Install-Recommends "false";' >/etc/apt/apt.conf.d/99-no-recommends ;;
    apt:on) rm /etc/apt/apt.conf.d/99-no-recommends ;;
    dnf:off)
        cp /etc/dnf/dnf.conf /tmp/dnf.conf
        echo 'install_weak_deps=False' >>/etc/dnf/dnf.conf
        ;;
    dnf:on) cp /tmp/dnf.conf /etc/dnf/dnf.conf ;;
    # The openSUSE images may turn recommended packages off, so set both states.
    zypper:off) zypper_only_requires true ;;
    zypper:on) zypper_only_requires false ;;
    esac
}

run_installer() {
    if ! bash -s -- "$@" <"$INSTALLER" >"$OUT" 2>&1; then
        cat "$OUT" >&2
        fail "install.sh $* exited non-zero"
    fi
}

expect_warning() {
    count="$(grep -c "$WARNING" "$OUT" || true)"
    if [ "$count" -ne 1 ]; then
        cat "$OUT" >&2
        fail "$1: expected one Vulkan driver warning, found $count"
    fi
    printf '%s\n' "$ADVICE" | while IFS= read -r line; do
        grep -qF "$line" "$OUT" || fail "$1: warning does not say: $line"
    done
}

expect_no_warning() {
    if grep -q "$WARNING" "$OUT"; then
        cat "$OUT" >&2
        fail "$1: unexpected Vulkan driver warning"
    fi
}

manifests() { find "$ICD_DIR" -name '*.json' 2>/dev/null | sort; }

[ -z "$(manifests)" ] || fail "the image already has a Vulkan driver"

recommends off
run_installer --dry-run
grep -q 'dry run complete' "$OUT" || fail "dry run did not complete"
expect_no_warning "dry run"
pass "dry run prints no driver warning"

run_installer
[ -z "$(manifests)" ] || fail "a driver was installed with recommended packages off"
expect_warning "no driver"
sed -n "/$WARNING/,/NVIDIA graphics/p" "$OUT"
pass "no driver: exit 0 and advice for $MANAGER"

run_installer --uninstall
expect_no_warning "uninstall"
pass "uninstall prints no driver warning"

mkdir -p "$ICD_DIR"
: >"$ICD_DIR/test_icd.i686.json"
run_installer
expect_warning "32-bit manifest only"
rm "$ICD_DIR/test_icd.i686.json"
pass "a 32-bit manifest does not count as a driver"

for dir in "$ICD_DIR" /etc/vulkan/icd.d /usr/local/share/vulkan/icd.d \
    "$HOME/.config/vulkan/icd.d" "$HOME/.local/share/vulkan/icd.d"; do
    mkdir -p "$dir"
    : >"$dir/test_icd.json"
    run_installer
    expect_no_warning "manifest in $dir"
    rm "$dir/test_icd.json"
done
: >/tmp/test_icd.json
export VK_DRIVER_FILES=/nonexistent.json:/tmp/test_icd.json
run_installer
unset VK_DRIVER_FILES
expect_no_warning "VK_DRIVER_FILES"
export VK_ICD_FILENAMES=/tmp/test_icd.json
run_installer
unset VK_ICD_FILENAMES
expect_no_warning "VK_ICD_FILENAMES"
export VK_ADD_DRIVER_FILES=/tmp/test_icd.json
run_installer
unset VK_ADD_DRIVER_FILES
expect_no_warning "VK_ADD_DRIVER_FILES"
pass "a driver manifest silences the warning"

: >"$ICD_DIR/test_icd.json"
export VK_DRIVER_FILES=/nonexistent.json
run_installer
unset VK_DRIVER_FILES
expect_warning "stale VK_DRIVER_FILES"
rm "$ICD_DIR/test_icd.json"
pass "a stale override warns although a system manifest exists"

if [ "$MANAGER" = dnf ]; then
    # Fedora's and RHEL's loader recommends the same driver, so check ours too.
    rpm -q --recommends portalis | grep -qxF 'mesa-vulkan-drivers(x86-64)' ||
        fail "the package does not recommend mesa-vulkan-drivers(x86-64)"
fi

run_installer --uninstall
case "$MANAGER" in
apt | dnf | zypper)
    recommends on
    run_installer
    [ -n "$(manifests)" ] || fail "$MANAGER did not install a Vulkan driver by default"
    ! manifests | grep -q i686 || fail "$MANAGER also installed a 32-bit Vulkan driver"
    expect_no_warning "default settings"
    manifests | sed 's/^/  /'
    pass "$MANAGER installs a Vulkan driver by default"
    ;;
esac
