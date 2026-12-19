#!/usr/bin/env bash
# Runs inside a portability image. Do not run on the host; use run.sh.
#
# Mounts expected: /src (repo, read-only), /results (output), /cargo-home and
# /target (cache volumes). Appends "<step>\t<PASS|FAIL|SKIP>\t<detail>" lines to
# /results/steps.tsv and keeps one log per step in /results/<step>.log.
set -u

RESULTS=/results
STEPS="$RESULTS/steps.tsv"
WITH_GUI="${WITH_GUI:-0}"
GUI_ONLY="${GUI_ONLY:-0}"
: >"$STEPS"

export CARGO_HOME=/cargo-home
export CARGO_TERM_COLOR=never
export CARGO_INCREMENTAL=0
RUSTUP_BIN=/opt/rustup-cargo/bin

record() { printf '%s\t%s\t%s\n' "$1" "$2" "$3" >>"$STEPS"; printf '%-34s %-4s %s\n' "$1" "$2" "$3"; }
skip() { record "$1" SKIP "$2"; }

# step NAME CMD...: run CMD in /src, log output, record PASS/FAIL.
step() {
    local name="$1"
    shift
    if "$@" >"$RESULTS/$name.log" 2>&1; then
        record "$name" PASS ""
    else
        record "$name" FAIL "see $name.log: $(tail -n 3 "$RESULTS/$name.log" | tr '\n\t' '  ' | cut -c1-200)"
    fi
}

cd /src || exit 2

# --- toolchains -----------------------------------------------------------
distro_rust="$(rustc --version 2>/dev/null || echo missing)"
stable_rust="$(PATH="$RUSTUP_BIN:$PATH" rustc --version 2>/dev/null || echo missing)"
printf 'distro rustc: %s\nrustup rustc: %s\n' "$distro_rust" "$stable_rust" >"$RESULTS/toolchains.txt"
cat "$RESULTS/toolchains.txt"

distro_cargo() { env CARGO_TARGET_DIR=/target/distro "$@"; }
stable_cargo() { env PATH="$RUSTUP_BIN:$PATH" CARGO_TARGET_DIR=/target/stable "$@"; }

if [ "$GUI_ONLY" != 1 ]; then
    # --- core library -----------------------------------------------------
    step core-test-distro-rust distro_cargo cargo test --locked
    step core-test-rustup-stable stable_cargo cargo test --locked
    stable_cargo cargo build --locked -p portalis-core --example capability_report >"$RESULTS/build-example.log" 2>&1
fi
REPORT_BIN=/target/stable/debug/examples/capability_report

if [ "$WITH_GUI" = 1 ] || [ "$GUI_ONLY" = 1 ]; then
    step gui-check-rustup-stable stable_cargo cargo check --locked -p portalis
else
    skip gui-check-rustup-stable "not requested (run.sh --gui)"
fi
[ "$GUI_ONLY" = 1 ] && exit 0

# --- installer --------------------------------------------------------------
INSTALLER=/src/installers/gui/install-gui.sh
step installer-bash-n bash -n "$INSTALLER"

installer_help() {
    out="$(bash "$INSTALLER" --help)" || return 1
    case "$out" in *"Usage:"*"--user"*) ;; *) echo "help text missing usage"; return 1 ;; esac
}
step installer-help installer_help

installer_bad_args() {
    bash "$INSTALLER" --bogus >/dev/null 2>&1 && return 1
    bash "$INSTALLER" --user --system >/dev/null 2>&1 && return 1
    return 0
}
step installer-bad-args installer_bad_args

# Unprivileged flows. A fake cargo "builds" a stub binary so the install and
# uninstall paths can be exercised without compiling GPUI. Each farm_* directory
# is the entire PATH of a scenario: symlinks to every executable in the usual
# bin directories, minus sudo/doas, plus the fakes under test.
FAKE=/tmp/fake
mkdir -p "$FAKE/home" "$FAKE/target"
cat >"$FAKE/cargo" <<'CARGO'
#!/bin/sh
mkdir -p "$CARGO_TARGET_DIR/release" || exit 1
printf '#!/bin/sh\nexit 0\n' >"$CARGO_TARGET_DIR/release/portalis"
chmod +x "$CARGO_TARGET_DIR/release/portalis"
CARGO
chmod +x "$FAKE/cargo"
make_farm() { # make_farm NAME [stub-helper-name]
    local dir="$FAKE/$1" bin f
    mkdir -p "$dir"
    for bin in /usr/local/bin /usr/bin /bin /usr/sbin /sbin; do
        [ -d "$bin" ] || continue
        for f in "$bin"/*; do
            case "${f##*/}" in sudo | doas | cargo) continue ;; esac
            [ -e "$dir/${f##*/}" ] || ln -s "$f" "$dir/${f##*/}"
        done
    done
    cp "$FAKE/cargo" "$dir/cargo"
    if [ -n "${2:-}" ]; then
        printf '#!/bin/sh\nexec "$@"\n' >"$dir/$2"
        chmod +x "$dir/$2"
    fi
}
make_farm farm-none
make_farm farm-sudo sudo
make_farm farm-doas doas
for v in old:1.85.1 new:1.100.1 min:1.95.0; do # fake rustc versions for the version check
    make_farm "farm-${v%%:*}rust"
    rm -f "$FAKE/farm-${v%%:*}rust/rustc"
    printf '#!/bin/sh\necho "rustc %s (abcdef 2026-01-01)"\n' "${v#*:}" >"$FAKE/farm-${v%%:*}rust/rustc"
    chmod +x "$FAKE/farm-${v%%:*}rust/rustc"
done
chmod -R a+rX "$FAKE"
chmod a+rwx "$FAKE/home" "$FAKE/target"
# Let the unprivileged test user own the system install prefix (throwaway container).
mkdir -p /usr/local/bin /usr/local/share/applications /usr/local/share/icons/hicolor/scalable/apps
chown -R nobody /usr/local/bin /usr/local/share

# Run a command as the unprivileged "nobody" user. Minimal images may lack su,
# runuser and setpriv, so use a tiny setuid-dropping exec helper (every image
# has a C compiler for the Rust build).
cat >"$FAKE/drop.c" <<'DROP'
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc < 2) return 2;
    if (setgroups(0, 0) != 0 || setgid(65534) != 0 || setuid(65534) != 0) return 3;
    execvp(argv[1], argv + 1);
    return 127;
}
DROP
sed -i '1i #include <grp.h>' "$FAKE/drop.c"
cc -o "$FAKE/drop" "$FAKE/drop.c" || exit 2
chmod a+rx "$FAKE/drop"
drop_priv() { "$FAKE/drop" "$@"; }
as_nobody() { # as_nobody FARM [ENV=VAL...] -- args...
    local farm="$1" extra=()
    shift
    while [ "$#" -gt 0 ] && [ "$1" != -- ]; do extra+=("$1"); shift; done
    shift
    drop_priv env -i HOME="$FAKE/home" PATH="$FAKE/$farm" CARGO_TARGET_DIR="$FAKE/target" \
        "${extra[@]}" bash "$INSTALLER" "$@"
}

installer_user_roundtrip() {
    as_nobody farm-none -- --user || return 1
    for f in bin/portalis share/applications/portalis.desktop share/icons/hicolor/scalable/apps/portalis.svg; do
        [ -e "$FAKE/home/.local/$f" ] || { echo "missing $f"; return 1; }
    done
    as_nobody farm-none -- --uninstall --user || return 1
    [ ! -e "$FAKE/home/.local/bin/portalis" ] || { echo "binary left behind"; return 1; }
}
step installer-user-roundtrip installer_user_roundtrip

installer_warns_old_rustc() {
    out="$(as_nobody farm-oldrust -- --user 2>&1)" || { echo "$out"; return 1; }
    case "$out" in *"rustc 1.85.1 is older than"*) ;; *) echo "no old-rustc warning: $out"; return 1 ;; esac
    for farm in farm-newrust farm-minrust; do # 1.100 and exactly 1.95 must not warn
        out="$(as_nobody "$farm" -- --user 2>&1)" || { echo "$out"; return 1; }
        case "$out" in *"is older than"*) echo "spurious warning in $farm"; return 1 ;; esac
    done
    as_nobody farm-none -- --uninstall --user
}
step installer-warns-old-rustc installer_warns_old_rustc

installer_user_refuses_root() {
    out="$(env -i HOME=/root PATH="$FAKE/farm-none" bash "$INSTALLER" --user 2>&1)" && return 1
    case "$out" in *"not root"*) ;; *) echo "unexpected: $out"; return 1 ;; esac
}
step installer-user-refuses-root installer_user_refuses_root

installer_system_no_helper() {
    out="$(as_nobody farm-none -- --system 2>&1)" && return 1
    case "$out" in *"sudo/doas"*"--user"*) ;; *) echo "unexpected message: $out"; return 1 ;; esac
}
step installer-system-no-helper installer_system_no_helper

installer_system_via() { # installer_system_via FARM NAME [ENV=VAL...]
    local farm="$1" name="$2" out
    shift 2
    out="$(as_nobody "$farm" "$@" -- --system 2>&1)" || { echo "$out"; return 1; }
    case "$out" in *"using $name for"*) ;; *) echo "helper not selected: $out"; return 1 ;; esac
    [ -x /usr/local/bin/portalis ] || { echo "no /usr/local/bin/portalis"; return 1; }
    as_nobody "$farm" "$@" -- --uninstall --system || return 1
    [ ! -e /usr/local/bin/portalis ] || return 1
}
step installer-system-sudo-autodetect installer_system_via farm-sudo sudo
step installer-system-doas-autodetect installer_system_via farm-doas doas
step installer-system-doas-override installer_system_via farm-none "$FAKE/farm-doas/doas" "DOAS=$FAKE/farm-doas/doas"

# --- capability report degradation ------------------------------------------
# run_report NAME ENV... : run the capability report under `env -i` and keep
# the output in /results/report-NAME.txt. The caller asserts on that file.
run_report() {
    local name="$1"
    shift
    env -i "$@" "$REPORT_BIN" >"$RESULTS/report-$name.txt" 2>&1
}
# expect NAME 'fixed string'... : every string must appear; "panicked" must not.
expect() {
    local name="$1" rc=0 pattern
    shift
    local file="$RESULTS/report-$name.txt"
    [ -s "$file" ] || { echo "no report output"; return 1; }
    if grep -q 'panicked' "$file"; then echo "panic in report"; rc=1; fi
    for pattern in "$@"; do
        grep -qF -- "$pattern" "$file" || { echo "missing: $pattern"; rc=1; }
    done
    return $rc
}
scenario() { # scenario NAME "env..." -- patterns...
    local name="$1" envs="$2"
    shift 2
    # shellcheck disable=SC2086
    if run_report "$name" $envs && expect "$name" "$@" >"$RESULTS/report-$name.assert" 2>&1; then
        record "report-$name" PASS ""
    else
        record "report-$name" FAIL "$(cat "$RESULTS/report-$name.assert" 2>/dev/null | tr '\n' ';' | cut -c1-200) (exit/panic or assertion; see report-$name.txt)"
    fi
}

if [ ! -x "$REPORT_BIN" ]; then
    skip report-all "capability_report example did not build"
else
    STUBS=/tmp/stubs
    mkdir -p "$STUBS/sudo" "$STUBS/doas" "$STUBS/openrc" "$STUBS/runit" "$STUBS/both"
    printf '#!/bin/sh\nexit 0\n' >"$STUBS/sudo/sudo"
    printf '#!/bin/sh\nexit 0\n' >"$STUBS/doas/doas"
    printf '#!/bin/sh\nexit 0\n' >"$STUBS/openrc/rc-service"
    printf '#!/bin/sh\nexit 0\n' >"$STUBS/runit/sv"
    cp "$STUBS/sudo/sudo" "$STUBS/both/sudo"
    cp "$STUBS/doas/doas" "$STUBS/both/doas"
    chmod +x "$STUBS"/*/*
    BASE="HOME=/root PATH=/usr/bin:/bin"

    # Forced absence keeps these scenarios valid on images that ship sudo/doas.
    NO_SUDO="PORTALIS_TOOL_SUDO=/nonexistent/sudo"
    NO_DOAS="PORTALIS_TOOL_DOAS=/nonexistent/doas"
    scenario no-privilege-helper "$BASE $NO_SUDO $NO_DOAS" "privilege: kind=none" "sudo: unavailable" "doas: unavailable"
    scenario doas-only "HOME=/root PATH=$STUBS/doas:/usr/bin:/bin $NO_SUDO" \
        "privilege: kind=doas executable=$STUBS/doas/doas" "sudo: unavailable" "doas: $STUBS/doas/doas (path)"
    scenario sudo-only "HOME=/root PATH=$STUBS/sudo:/usr/bin:/bin $NO_DOAS" \
        "privilege: kind=sudo executable=$STUBS/sudo/sudo"
    scenario sudo-preferred-over-doas "HOME=/root PATH=$STUBS/both:/usr/bin:/bin" \
        "privilege: kind=sudo executable=$STUBS/both/sudo"
    scenario requested-doas-missing "$BASE PORTALIS_PRIVILEGE=doas PORTALIS_TOOL_DOAS=/nonexistent/doas" \
        "privilege: kind=none" "doas: unavailable"
    scenario relative-tool-override "$BASE PORTALIS_TOOL_SUDO=sudo" "sudo: unavailable" "override"
    scenario doas-via-override "HOME=/root PATH=/usr/bin:/bin PORTALIS_PRIVILEGE=doas PORTALIS_TOOL_DOAS=$STUBS/doas/doas" \
        "privilege: kind=doas executable=$STUBS/doas/doas" "doas: $STUBS/doas/doas (override)"

    # No systemd: containers are not booted with it. Whether or not systemctl
    # exists in the image, the user bus is unreachable, so the manager must be
    # a typed "none"/unusable, never a panic.
    scenario no-systemd "$BASE" "service: backend=none usable=false"
    scenario systemd-requested-no-bus "$BASE PORTALIS_SERVICE_MANAGER=systemd" "service: backend=none usable=false"
    scenario systemctl-missing "$BASE PORTALIS_TOOL_SYSTEMCTL=/nonexistent/systemctl" \
        "systemctl: unavailable" "service: backend=none usable=false"
    scenario openrc-stub "HOME=/root PATH=$STUBS/openrc:/usr/bin:/bin" "service: backend=openrc usable=true"
    scenario runit-stub "HOME=/root PATH=$STUBS/runit:/usr/bin:/bin" "service: backend=runit usable=true"

    scenario empty-env "" "os: linux" "config_dir: none" "lock_candidates: /run/gpclient.lock /var/run/gpclient.lock"
    scenario relative-path-entries "HOME=/root PATH=.:bin:/usr/bin" "os: linux"
    scenario custom-lock "$BASE PORTALIS_GPCLIENT_LOCK=/tmp/x.lock" \
        "lock_candidates: /tmp/x.lock /run/gpclient.lock /var/run/gpclient.lock"
fi
exit 0
