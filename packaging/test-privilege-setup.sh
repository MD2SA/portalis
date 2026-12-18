#!/bin/sh
#
# test-privilege-setup.sh - exercise installers/gui/portalis-privilege-setup
# without root, using PORTALIS_SKIP_ROOT_CHECK and PORTALIS_SUDOERS_DIR.
#
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
HELPER="$HERE/../installers/gui/portalis-privilege-setup"
TMP=""

cleanup() {
    if [ -n "${TMP:-}" ]; then
        rm -rf "$TMP"
    fi
}
trap cleanup EXIT HUP INT TERM

fail() {
    printf 'FAIL: %s\n' "$*" >&2
    exit 1
}

pass() {
    printf 'PASS: %s\n' "$*"
}

[ -f "$HELPER" ] || fail "helper not found: $HELPER"

TMP=$(mktemp -d "${TMPDIR:-/tmp}/portalis-privilege-test.XXXXXX")
SUDOERS_DIR="$TMP/sudoers.d"
mkdir -p "$SUDOERS_DIR"

# Pick an existing non-root username to exercise disable/status/enable.
if [ "$(id -u)" -ne 0 ]; then
    TEST_USER=$(id -un)
else
    TEST_USER=$(awk -F: '$3 > 0 && $1 ~ /^[a-z_][a-z0-9_-]*$/ { print $1; exit }' /etc/passwd) ||
        TEST_USER=""
    [ -n "$TEST_USER" ] || TEST_USER=nobody
fi

case "$TEST_USER" in
    '' | *[!a-z0-9_-]*) fail "could not find a non-root test username (got: $TEST_USER)" ;;
esac

MISSING_USER="portalis_no_such_user_$$"
while id -u "$MISSING_USER" >/dev/null 2>&1; do
    MISSING_USER="${MISSING_USER}_x"
done

# Find an executable owned by root and not group/world-writable to build the
# legacy rule contents exactly as the old enable command wrote them.
ROOT_EXEC=""
for candidate in /usr/bin/true /bin/true /usr/bin/env /bin/ls; do
    [ -f "$candidate" ] && [ -x "$candidate" ] || continue
    resolved=$(readlink -f "$candidate" 2>/dev/null) || continue
    meta=$(stat -c '%u %a' "$resolved" 2>/dev/null) || continue
    owner=${meta%% *}
    mode=${meta#* }
    [ "$owner" = 0 ] || continue
    case "$mode" in
        '' | *[!0-7]*) continue ;;
    esac
    if [ $((0$mode & 0022)) -ne 0 ]; then
        continue
    fi
    ROOT_EXEC=$resolved
    break
done
[ -n "$ROOT_EXEC" ] || fail "could not find a root-owned, non-writable executable"

LINK_PATH="$TMP/gpclient"
ln -s "$ROOT_EXEC" "$LINK_PATH"
DEST="$SUDOERS_DIR/portalis-$TEST_USER"

run_helper() {
    env -u PKEXEC_UID \
        PORTALIS_SUDOERS_DIR="$SUDOERS_DIR" \
        PORTALIS_SKIP_ROOT_CHECK=1 \
        "$HELPER" "$@"
}

assert_fails() {
    label=$1
    shift
    out="$TMP/out"
    err="$TMP/err"
    set +e
    run_helper "$@" >"$out" 2>"$err"
    rc=$?
    set -e
    [ "$rc" -eq 1 ] || fail "$label: expected exit 1, got $rc ($(cat "$err"))"
    [ -s "$err" ] || fail "$label: expected an error message on stderr"
}

# --- validation failures ---------------------------------------------------
assert_fails "no arguments"
assert_fails "unknown command" bogus "$TEST_USER"
assert_fails "disable missing user" disable
assert_fails "status extra argument" status "$TEST_USER" extra
assert_fails "invalid uppercase username" status "BadUser"
assert_fails "invalid leading dash username" status "-bad"
assert_fails "invalid dotted username" status "bad.user"
assert_fails "invalid long username" status "abcdefghijklmnopqrstuvwxyzabcdefg"
assert_fails "nonexistent username" status "$MISSING_USER"
assert_fails "root username" status root
assert_fails "disable nonexistent username" disable "$MISSING_USER"
assert_fails "disable root username" disable root

# When PKEXEC_UID is set, the test overrides must be ignored (so the
# unprivileged test runner is rejected by the root check).
if [ "$(id -u)" -ne 0 ]; then
    set +e
    PKEXEC_UID="$(id -u)" PORTALIS_SUDOERS_DIR="$SUDOERS_DIR" \
        PORTALIS_SKIP_ROOT_CHECK=1 "$HELPER" status "$TEST_USER" \
        >"$TMP/out" 2>"$TMP/err"
    rc=$?
    set -e
    [ "$rc" -eq 1 ] || fail "PKEXEC_UID must ignore test overrides: expected exit 1, got $rc"
fi
pass "validation failures rejected"

# --- enable is retired -----------------------------------------------------
assert_enable_retired() {
    label=$1
    shift
    out="$TMP/out"
    err="$TMP/err"
    set +e
    run_helper "$@" >"$out" 2>"$err"
    rc=$?
    set -e
    [ "$rc" -eq 2 ] || fail "$label: expected exit 2, got $rc ($(cat "$err"))"
    expected="portalis-privilege-setup: the sudoers rule is retired; Portalis connects through portalis-helper (polkit)"
    actual=$(cat "$err")
    [ "$actual" = "$expected" ] ||
        fail "$label: expected '$expected', got '$actual'"
}

assert_enable_retired "enable" enable "$TEST_USER" "$LINK_PATH"
[ ! -e "$DEST" ] || fail "enable created $DEST"
leftovers=$(find "$SUDOERS_DIR" -mindepth 1 -print)
[ -z "$leftovers" ] || fail "enable left files behind: $leftovers"
assert_enable_retired "enable extra argument" enable "$TEST_USER" "$LINK_PATH" extra
leftovers=$(find "$SUDOERS_DIR" -mindepth 1 -print)
[ -z "$leftovers" ] || fail "enable extra argument left files behind: $leftovers"
pass "enable fails with exit 2 and creates nothing"

# --- status before any rule ------------------------------------------------
expected="disabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status before rule: expected '$expected', got '$actual'"
pass "status reports disabled without a rule"

# --- disable removes a pre-existing legacy rule ----------------------------
printf '%s\n' \
    "# Managed by Portalis (portalis-privilege-setup). Remove with: portalis-privilege-setup disable $TEST_USER" \
    "$TEST_USER ALL=(root) NOPASSWD: $ROOT_EXEC connect *, $ROOT_EXEC --fix-openssl connect *, $ROOT_EXEC --ignore-tls-errors connect *, $ROOT_EXEC --ignore-tls-errors --fix-openssl connect *, $ROOT_EXEC disconnect, $ROOT_EXEC disconnect *" \
    >"$DEST"
chmod 0440 "$DEST"

expected="enabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status with legacy rule: expected '$expected', got '$actual'"

run_helper disable "$TEST_USER"
[ ! -e "$DEST" ] || fail "disable did not remove $DEST"

expected="disabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status after disable: expected '$expected', got '$actual'"
pass "disable removes the legacy rule and status reports disabled"

# --- disable is idempotent -------------------------------------------------
run_helper disable "$TEST_USER"
[ ! -e "$DEST" ] || fail "second disable created $DEST"
expected="disabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status after second disable: expected '$expected', got '$actual'"
pass "disable is idempotent"

printf 'ALL PASS\n'
