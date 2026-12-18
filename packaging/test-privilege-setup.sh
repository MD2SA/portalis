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

# Pick an existing non-root username to exercise enable/disable/status.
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

# Find an executable owned by root and not group/world-writable. Use a symlink
# to it so path resolution is exercised as well.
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
assert_fails "enable missing path" enable "$TEST_USER"
assert_fails "status extra argument" status "$TEST_USER" extra
assert_fails "invalid uppercase username" status "BadUser"
assert_fails "invalid leading dash username" status "-bad"
assert_fails "invalid dotted username" status "bad.user"
assert_fails "invalid long username" status "abcdefghijklmnopqrstuvwxyzabcdefg"
assert_fails "nonexistent username" status "$MISSING_USER"
assert_fails "root username" status root

for bad in "relative/gpclient" "/opt/gp client" "/opt/gp,client" "/opt/gp:client" \
    "/opt/gp\\client" "/opt/gp'client" "/opt/gp\"client" "/opt/gp*client"; do
    assert_fails "invalid gpclient path '$bad'" enable "$TEST_USER" "$bad"
done
assert_fails "nonexistent gpclient" enable "$TEST_USER" "/nonexistent/portalis/gpclient"
assert_fails "directory as gpclient" enable "$TEST_USER" "$TMP"

# A user-owned executable is not acceptable (when running as non-root).
if [ "$(id -u)" -ne 0 ]; then
    USER_EXEC="$TMP/user-gpclient"
    printf '#!/bin/sh\nexit 0\n' >"$USER_EXEC"
    chmod 755 "$USER_EXEC"
    assert_fails "non-root-owned gpclient" enable "$TEST_USER" "$USER_EXEC"
else
    # As root a fresh file is root-owned; make it group/world-writable instead.
    OPEN_EXEC="$TMP/open-gpclient"
    printf '#!/bin/sh\nexit 0\n' >"$OPEN_EXEC"
    chmod 777 "$OPEN_EXEC"
    assert_fails "group/world-writable gpclient" enable "$TEST_USER" "$OPEN_EXEC"
fi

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

# --- status before enable --------------------------------------------------
expected="disabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status before enable: expected '$expected', got '$actual'"
pass "status reports disabled before enable"

# --- visudo handling -------------------------------------------------------
if ! command -v visudo >/dev/null 2>&1; then
    printf 'NOTE: visudo not found; using a no-op visudo stub for the enable test\n'
    STUB_BIN="$TMP/stub-bin"
    mkdir -p "$STUB_BIN"
    printf '#!/bin/sh\nexit 0\n' >"$STUB_BIN/visudo"
    chmod 755 "$STUB_BIN/visudo"
    PATH="$STUB_BIN:$PATH"
    export PATH
fi

# --- enable ----------------------------------------------------------------
run_helper enable "$TEST_USER" "$LINK_PATH"
DEST="$SUDOERS_DIR/portalis-$TEST_USER"
[ -f "$DEST" ] || fail "enable did not create $DEST"

EXPECTED_FILE="$TMP/expected"
printf '%s\n' \
    "# Managed by Portalis (portalis-privilege-setup). Remove with: portalis-privilege-setup disable $TEST_USER" \
    "$TEST_USER ALL=(root) NOPASSWD: $ROOT_EXEC connect *, $ROOT_EXEC --fix-openssl connect *, $ROOT_EXEC --ignore-tls-errors connect *, $ROOT_EXEC --ignore-tls-errors --fix-openssl connect *, $ROOT_EXEC disconnect, $ROOT_EXEC disconnect *" \
    >"$EXPECTED_FILE"
if ! cmp -s "$EXPECTED_FILE" "$DEST"; then
    diff -u "$EXPECTED_FILE" "$DEST" >&2 || true
    fail "enable wrote unexpected sudoers contents"
fi
mode=$(stat -c '%a' "$DEST")
[ "$mode" = 440 ] || fail "sudoers file mode: expected 440, got $mode"
leftovers=$(find "$SUDOERS_DIR" -name '.portalis.*' -print)
[ -z "$leftovers" ] || fail "temporary sudoers files left behind: $leftovers"
pass "enable writes exact sudoers rule (mode 0440, resolved path)"

expected="enabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status after enable: expected '$expected', got '$actual'"
pass "status reports enabled after enable"

# --- visudo failure --------------------------------------------------------
FAIL_BIN="$TMP/fail-bin"
mkdir -p "$FAIL_BIN"
printf '#!/bin/sh\necho "stub visudo: invalid" >&2\nexit 1\n' >"$FAIL_BIN/visudo"
chmod 755 "$FAIL_BIN/visudo"
before=$(cat "$DEST")
set +e
PATH="$FAIL_BIN:$PATH" run_helper enable "$TEST_USER" "$LINK_PATH" \
    >"$TMP/out" 2>"$TMP/err"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "visudo failure: expected exit 2, got $rc"
[ "$(cat "$DEST")" = "$before" ] || fail "visudo failure changed installed rule"
leftovers=$(find "$SUDOERS_DIR" -name '.portalis.*' -print)
[ -z "$leftovers" ] || fail "visudo failure left temporary file behind: $leftovers"
pass "visudo failure exits 2 and installs nothing"

# --- disable ---------------------------------------------------------------
run_helper disable "$TEST_USER"
[ ! -e "$DEST" ] || fail "disable did not remove $DEST"
run_helper disable "$TEST_USER"

expected="disabled"
actual=$(run_helper status "$TEST_USER")
[ "$actual" = "$expected" ] || fail "status after disable: expected '$expected', got '$actual'"
pass "disable removes the rule and status reports disabled"

printf 'ALL PASS\n'
