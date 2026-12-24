#!/usr/bin/env bash
#
# run.sh - run the real gpclient end-to-end compatibility test in containers.
#
# Usage: packaging/tests/e2e/run.sh [--variant NAME]... [--no-build] [--list]
#
# Variants (default: all):
#   arch-extra  Arch Linux extra/globalprotect-openconnect
#   ubuntu-deb  latest upstream .deb on Ubuntu 24.04
#   gui         the app window on Ubuntu 24.04 with the latest upstream .deb
#
# Environment: CONTAINER_RUNTIME (podman|docker; auto-detected).
# Test binaries are built in the portalis-e2e-builder image and reused through
# the portalis-e2e-cargo-home and portalis-e2e-target volumes. Logs land in
# target/e2e/logs/. Nothing is installed on the host.
#
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd -- "$HERE/../../.." && pwd)"
OUT="$ROOT/target/e2e"
BIN_DIR="$OUT/bin"
LOGS="$OUT/logs"
BUILDER=localhost/portalis-e2e-builder

VARIANTS=()
DO_BUILD=1
LIST=0
while [ "$#" -gt 0 ]; do
    case "$1" in
    --variant)
        VARIANTS+=("${2:?--variant needs a name}")
        shift
        ;;
    --no-build) DO_BUILD=0 ;;
    --list) LIST=1 ;;
    -h | --help)
        sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
        exit 0
        ;;
    *)
        echo "unknown argument: $1 (try --help)" >&2
        exit 2
        ;;
    esac
    shift
done

if [ "$LIST" -eq 1 ]; then
    printf 'E2E variants:\n'
    printf '  %-12s %s\n' arch-extra 'Arch Linux extra/globalprotect-openconnect'
    printf '  %-12s %s\n' ubuntu-deb 'latest upstream .deb on Ubuntu 24.04'
    printf '  %-12s %s\n' gui 'the app window on Ubuntu 24.04 with the latest upstream .deb'
    exit 0
fi

[ "${#VARIANTS[@]}" -gt 0 ] || VARIANTS=(arch-extra ubuntu-deb gui)

RT="${CONTAINER_RUNTIME:-}"
if [ -z "$RT" ]; then
    for candidate in podman docker; do
        if command -v "$candidate" >/dev/null 2>&1; then
            RT="$candidate"
            break
        fi
    done
fi
[ -n "$RT" ] || {
    echo "no container runtime (podman/docker) found" >&2
    exit 3
}

BINARIES=(portalis-helper)
for variant in "${VARIANTS[@]}"; do
    case "$variant" in
    gui) binary=portalis ;;
    *) binary=gpclient_e2e ;;
    esac
    [[ " ${BINARIES[*]} " == *" $binary "* ]] || BINARIES+=("$binary")
done

DECLARED_CONTAINERS=()
cleanup() {
    if [ "${#DECLARED_CONTAINERS[@]}" -gt 0 ]; then
        local name
        for name in "${DECLARED_CONTAINERS[@]}"; do
            "$RT" rm -f "$name" >/dev/null 2>&1 || true
        done
    fi
}
trap cleanup EXIT INT TERM

log() { printf '\n##### %s\n' "$*"; }

build_binaries() {
    log "builder image ($BUILDER)"
    "$RT" build -t "$BUILDER" -f "$HERE/Containerfile.builder" "$HERE"
    log "build ${BINARIES[*]}"
    mkdir -p "$BIN_DIR"
    local name="portalis-e2e-build-$$"
    DECLARED_CONTAINERS+=("$name")
    "$RT" run --rm --name "$name" --memory=4g \
        -v "$ROOT:/src:ro" \
        -v "$BIN_DIR:/out" \
        -v portalis-e2e-cargo-home:/cargo-home \
        -v portalis-e2e-target:/target \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/target \
        -e CARGO_BUILD_JOBS=3 \
        "$BUILDER" bash -euo pipefail -c '
            cd /src
            export CARGO_PROFILE_DEV_DEBUG=line-tables-only
            for binary in "$@"; do
                if [ "$binary" = gpclient_e2e ]; then
                    build=(cargo test -p portalis-core --test gpclient_e2e --no-run)
                else
                    build=(cargo build -p "$binary")
                fi
                messages="$("${build[@]}" --message-format=json-render-diagnostics)"
                exe="$(printf "%s\n" "$messages" | sed -n "s/.*\"executable\":\"\([^\"]*\/$binary[^\"\/]*\)\".*/\1/p" | tail -n 1)"
                test -n "$exe"
                install -m 0755 "$exe" "/out/$binary"
            done
        ' build "${BINARIES[@]}"
}

variant_image() {
    case "$1" in
    arch-extra) printf '%s' docker.io/library/archlinux:latest ;;
    ubuntu-deb | gui) printf '%s' docker.io/library/ubuntu:24.04 ;;
    *)
        echo "unknown variant: $1" >&2
        return 2
        ;;
    esac
}

if [ "$DO_BUILD" -eq 1 ]; then
    build_binaries
else
    for binary in "${BINARIES[@]}"; do
        [ -x "$BIN_DIR/$binary" ] || {
            echo "no built $binary in $BIN_DIR; run without --no-build first" >&2
            exit 1
        }
    done
fi

mkdir -p "$LOGS"

RESULTS=()
FAILED=0
for variant in "${VARIANTS[@]}"; do
    image="$(variant_image "$variant")"
    log "e2e $variant ($image)"
    name="portalis-e2e-$variant-$$"
    DECLARED_CONTAINERS+=("$name")
    log_file="$LOGS/$variant.log"
    rm -f "$log_file"
    if "$RT" run --rm --name "$name" --memory=4g \
        --cap-add NET_ADMIN --device /dev/net/tun \
        -v "$ROOT:/src:ro" \
        -v "$BIN_DIR:/e2e-bin:ro" \
        -v "$LOGS:/logs:rw" \
        "$image" bash /src/packaging/tests/e2e/container.sh "$variant" 2>&1 | tee "$log_file"; then
        status=PASS
    else
        status=FAIL
        FAILED=1
    fi
    version="$(sed -n 's/^GPCLIENT_VERSION=//p' "$log_file" | tail -n 1)"
    RESULTS+=("$(printf '%-12s %-5s %s' "$variant" "$status" "${version:-unknown}")")
done

log "e2e summary"
printf '%s\n' "${RESULTS[@]}"
exit "$FAILED"
