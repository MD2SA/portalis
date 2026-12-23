#!/bin/sh
set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH

# A no-op handler keeps the package manager running when pkexec (polkit 128)
# sends SIGTERM after Portalis closes. Children reset the default signal.
trap : HUP INT TERM

dir=
cleanup() {
    status=$?
    if [ -n "$dir" ]; then
        rm -rf -- "$dir" || :
    fi
    case "$status" in
        126|127) exit 1 ;;
        *) exit "$status" ;;
    esac
}
trap cleanup EXIT

fail() {
    printf 'portalis-update: %s\n' "$1" >&2
    exit 1
}

method=${1-}
expected=${2-}
asset=${3-}
source=${4-}
top_dir=${5-}

case "$method" in
    deb|dnf|zypper|pacman|tarball) ;;
    *) fail "Unknown update method." ;;
esac

case "$asset" in
    ''|-*|.*|*/*) fail "Invalid asset name." ;;
esac

if [ "$method" = tarball ]; then
    case "$top_dir" in
        ''|-*|.*|*/*) fail "Invalid update directory." ;;
    esac
fi

dir=$(mktemp -d /var/tmp/portalis-update.XXXXXX)

if [ -L "$source" ] || [ ! -f "$source" ]; then
    fail "The update file is not a regular file."
fi

target="$dir/$asset"
cp -- "$source" "$target"

# Keep the root-owned copy private until its contents are verified. The
# source could have been swapped for a symlink to a root-only file.
if ! printf '%s  %s\n' "$expected" "$target" | sha256sum -c - >/dev/null 2>&1; then
    fail "Checksum mismatch for $asset."
fi

chmod 0755 "$dir"
chmod 0644 "$target"
umask 022

log="$dir/install.log"
status=0

install_tarball() {
    tar --no-same-owner -xzf "$target" -C "$dir" || return 1
    installer="$dir/$top_dir/install.sh"
    if [ -L "$installer" ] || [ ! -f "$installer" ]; then
        printf 'portalis-update: The update archive does not contain install.sh.\n'
        return 1
    fi
    sh "$installer"
}

run_logged() {
    if "$@" >"$log" 2>&1; then
        status=0
    else
        status=$?
    fi
}

case "$method" in
    deb) run_logged apt-get install -y "$target" ;;
    dnf) run_logged dnf install -y "$target" ;;
    zypper) run_logged zypper --non-interactive install --allow-unsigned-rpm "$target" ;;
    pacman) run_logged pacman -U --noconfirm "$target" ;;
    tarball) run_logged install_tarball ;;
esac

if [ -s "$log" ]; then
    tail -n 40 "$log" >&2 || :
fi

if [ "$status" -eq 126 ] || [ "$status" -eq 127 ]; then
    status=1
fi
exit "$status"
