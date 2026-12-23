#!/bin/sh
set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH

# A no-op handler keeps the package manager running when pkexec (polkit 128)
# sends SIGTERM after Portalis closes. Children reset the default signal.
trap : HUP INT TERM

fail() {
    printf 'portalis-install: %s\n' "$1" >&2
    exit 1
}

if [ "$#" -ne 1 ]; then
    fail "Invalid install arguments."
fi

method=$1
case "$method" in
    arch|ubuntu|fedora) ;;
    *) fail "Unknown install method." ;;
esac

log=$(mktemp /var/tmp/portalis-install.XXXXXX)
cleanup() {
    exit_status=$?
    rm -f -- "$log" || :
    if [ "$exit_status" -eq 126 ] || [ "$exit_status" -eq 127 ]; then
        exit_status=1
    fi
    exit "$exit_status"
}
trap cleanup EXIT

umask 022
status=0

install_ubuntu() {
    export DEBIAN_FRONTEND=noninteractive
    apt-get update || return 1
    if ! command -v add-apt-repository >/dev/null 2>&1; then
        apt-get install -y software-properties-common || return 1
    fi
    add-apt-repository -y ppa:yuezk/globalprotect-openconnect || return 1
    apt-get update || return 1
    apt-get install -y globalprotect-openconnect
}

install_fedora() {
    dnf -y copr enable yuezk/globalprotect-openconnect || return 1
    dnf -y install globalprotect-openconnect
}

run_logged() {
    if "$@" >"$log" 2>&1; then
        status=0
    else
        status=$?
    fi
}

case "$method" in
    arch) run_logged pacman -S --needed --noconfirm globalprotect-openconnect ;;
    ubuntu) run_logged install_ubuntu ;;
    fedora) run_logged install_fedora ;;
esac

if [ "$status" -ne 0 ]; then
    if [ -s "$log" ]; then
        tail -n 20 "$log" >&2 || :
    fi
fi
exit "$status"
