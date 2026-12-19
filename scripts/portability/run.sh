#!/usr/bin/env bash
# Portability harness: build one image per distribution and run the checks in
# in-container.sh inside it.
#
# Usage: scripts/portability/run.sh [--gui] [--gui-only] [--no-build] [--list] [DISTRO...]
#
#   --gui        also run `cargo check -p portalis` (GPUI; adds roughly a minute
#                per distribution once the cargo registry volume is warm)
#   --gui-only   only the portalis check (overwrites that distro's other results)
#   --no-build   reuse existing images
#   --list       print the available DISTRO names
#
# DISTRO is a Containerfile.<name> suffix (default: all, plus ubuntu-24.04).
# A DISTRO of ubuntu-<tag> (e.g. ubuntu-24.04) selects another Ubuntu release.
# Environment: CONTAINER_RUNTIME (podman|docker; auto-detected), UBUNTU_TAG
# (default 26.04), PORTABILITY_RESULTS (default <repo>/target/portability).
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd -- "$HERE/../.." && pwd)"
RESULTS_ROOT="${PORTABILITY_RESULTS:-$ROOT/target/portability}"

WITH_GUI=0 GUI_ONLY=0 BUILD=1
DISTROS=()
for arg in "$@"; do
    case "$arg" in
    --gui) WITH_GUI=1 ;;
    --gui-only) GUI_ONLY=1 ;;
    --no-build) BUILD=0 ;;
    --list)
        ls "$HERE" | sed -n 's/^Containerfile\.//p'
        exit 0
        ;;
    -h | --help)
        sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    -*) echo "unknown option: $arg" >&2; exit 2 ;;
    *) DISTROS+=("$arg") ;;
    esac
done
if [ "${#DISTROS[@]}" -eq 0 ]; then
    mapfile -t DISTROS < <(ls "$HERE" | sed -n 's/^Containerfile\.//p')
    DISTROS+=(ubuntu-24.04) # previous LTS: its distro rustc is much older
fi

RT="${CONTAINER_RUNTIME:-}"
if [ -z "$RT" ]; then
    for candidate in podman docker; do
        if command -v "$candidate" >/dev/null 2>&1; then RT="$candidate"; break; fi
    done
fi
[ -n "$RT" ] || { echo "no container runtime (podman/docker) found; nothing to run" >&2; exit 3; }

mkdir -p "$RESULTS_ROOT"
for distro in "${DISTROS[@]}"; do
    ubuntu_tag="${UBUNTU_TAG:-26.04}"
    file="$HERE/Containerfile.$distro"
    case "$distro" in # ubuntu-<tag> selects another Ubuntu release
    ubuntu-*) file="$HERE/Containerfile.ubuntu" ubuntu_tag="${distro#ubuntu-}" ;;
    esac
    [ -f "$file" ] || { echo "no Containerfile for $distro" >&2; exit 2; }
    image="localhost/portalis-portability-$distro"
    out="$RESULTS_ROOT/$distro"
    mkdir -p "$out"
    rm -f "$out"/*.log "$out"/*.txt "$out"/*.assert "$out"/steps.tsv
    echo "=== $distro ($RT) ==="
    if [ "$BUILD" -eq 1 ]; then
        if ! "$RT" build -q -t "$image" -f "$file" --build-arg "UBUNTU_TAG=$ubuntu_tag" "$HERE" \
            >"$out/image-build.log" 2>&1; then
            printf 'image-build\tFAIL\tREADME package set did not install; see image-build.log: %s\n' \
                "$(tail -n 2 "$out/image-build.log" | tr '\n\t' '  ' | cut -c1-200)" >"$out/steps.tsv"
            tail -n 5 "$out/image-build.log"
            continue
        fi
    fi
    # Cargo registry is shared across distributions; build output is per
    # distribution because libc and compiler versions differ.
    "$RT" run --rm \
        -v "$ROOT:/src:ro" \
        -v "$HERE/in-container.sh:/harness/in-container.sh:ro" \
        -v "$out:/results" \
        -v portalis-portability-cargo-home:/cargo-home \
        -v "portalis-portability-target-$distro:/target" \
        -e WITH_GUI="$WITH_GUI" -e GUI_ONLY="$GUI_ONLY" \
        "$image" bash /harness/in-container.sh
done
"$HERE/matrix.sh" "$RESULTS_ROOT"
