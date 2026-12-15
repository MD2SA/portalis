#!/usr/bin/env bash
#
# build.sh - build and test the distribution packages in containers.
#
# Usage: packaging/build.sh [--no-test] [--no-image] [STEP...]
#
# Steps (default: build test):
#   build      build the builder image (Debian stable + rustup) and produce the
#              tarball, .deb, .rpm and SHA256SUMS in target/packages/
#   test       install each artifact in clean containers:
#                .deb     debian:stable-slim, ubuntu:24.04, ubuntu:26.04
#                .rpm     fedora:latest, opensuse/tumbleweed, opensuse/leap:16.0
#                tarball  debian:stable-slim, fedora:latest
#   arch       build packaging/arch/PKGBUILD from a `git archive` of HEAD in an
#              archlinux container, then namcap and pacman -U the result
#
# Options:
#   --no-test    same as giving only `build`
#   --no-image   reuse the existing builder image
#   --only LIST  limit `test` to comma-separated targets, e.g. deb:debian,rpm:fedora
#
# Environment: CONTAINER_RUNTIME (podman|docker; auto-detected).
# Cargo downloads and build output are cached in the gp-packaging-cargo-home
# and gp-packaging-target-debian volumes. Nothing is installed on the host.
#
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd -- "$HERE/.." && pwd)"
OUT="$ROOT/target/packages"
BUILDER=localhost/gp-packaging-builder

STEPS=()
BUILD_IMAGE=1
ONLY=""
while [ "$#" -gt 0 ]; do
    case "$1" in
    --no-test) STEPS=(build) ;;
    --no-image) BUILD_IMAGE=0 ;;
    --only)
        ONLY="${2:?--only needs a list}"
        shift
        ;;
    -h | --help)
        sed -n '2,26p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    build | test | arch) STEPS+=("$1") ;;
    *)
        echo "unknown argument: $1 (try --help)" >&2
        exit 2
        ;;
    esac
    shift
done
[ "${#STEPS[@]}" -gt 0 ] || STEPS=(build test)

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

log() { printf '\n##### %s\n' "$*"; }

step_build() {
    if [ "$BUILD_IMAGE" -eq 1 ] || ! "$RT" image exists "$BUILDER" 2>/dev/null; then
        log "builder image ($BUILDER)"
        "$RT" build -t "$BUILDER" -f "$HERE/containers/Containerfile.builder" "$HERE/containers"
    fi
    log "build artifacts"
    mkdir -p "$OUT"
    "$RT" run --rm \
        -v "$ROOT:/src:ro" \
        -v "$OUT:/out" \
        -v gp-packaging-cargo-home:/cargo-home \
        -v gp-packaging-target-debian:/target \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/target \
        "$BUILDER" bash /src/packaging/build-artifacts.sh /out
}

# format:name:image
TEST_TARGETS=(
    deb:debian:docker.io/library/debian:stable-slim
    deb:ubuntu-24.04:docker.io/library/ubuntu:24.04
    deb:ubuntu-26.04:docker.io/library/ubuntu:26.04
    rpm:fedora:registry.fedoraproject.org/fedora:latest
    rpm:tumbleweed:registry.opensuse.org/opensuse/tumbleweed:latest
    rpm:leap-16:registry.opensuse.org/opensuse/leap:16.0
    tarball:debian:docker.io/library/debian:stable-slim
    tarball:fedora:registry.fedoraproject.org/fedora:latest
)

step_test() {
    local results=() entry format name image status
    [ -d "$OUT" ] || {
        echo "no $OUT; run the build step first" >&2
        exit 1
    }
    for entry in "${TEST_TARGETS[@]}"; do
        format="${entry%%:*}"
        name="${entry#*:}"
        image="${name#*:}"
        name="${name%%:*}"
        if [ -n "$ONLY" ] && [[ ",$ONLY," != *",$format:$name,"* ]]; then
            continue
        fi
        log "test $format on $name ($image)"
        if "$RT" run --rm \
            -v "$OUT:/artifacts:ro" \
            -v "$HERE/test-install.sh:/test-install.sh:ro" \
            "$image" bash /test-install.sh "$format" /artifacts; then
            status=PASS
        else
            status=FAIL
        fi
        results+=("$(printf '%-8s %-14s %s' "$format" "$name" "$status")")
    done
    log "install test summary"
    printf '%s\n' "${results[@]}"
    case "${results[*]}" in *FAIL*) return 1 ;; esac
    return 0
}

step_arch() {
    local version work
    version="$(sed -n 's/^pkgver=//p' "$HERE/arch/PKGBUILD")"
    work="$ROOT/target/packaging-arch"
    rm -rf "$work"
    mkdir -p "$work"
    log "arch: PKGBUILD $version from git archive of HEAD (local stand-in for the v$version tag)"
    cp "$HERE/arch/PKGBUILD" "$work/PKGBUILD"
    # Same layout and file name as the GitHub tag archive the PKGBUILD downloads;
    # makepkg uses an existing source file instead of fetching it.
    git -C "$ROOT" archive --format=tar.gz --prefix="portalis-$version/" \
        -o "$work/portalis-$version.tar.gz" HEAD
    # shellcheck disable=SC2016 # the script is expanded by the container shell
    "$RT" run --rm \
        -v "$work:/build" \
        -v gp-packaging-cargo-home-arch:/cargo-home \
        docker.io/library/archlinux:latest bash -euo pipefail -c '
            pacman -Syu --noconfirm --needed base-devel namcap git >/dev/null
            useradd -m builder
            chown -R builder /build /cargo-home
            . /build/PKGBUILD
            pacman -S --noconfirm --needed --asdeps "${depends[@]}" "${makedepends[@]}" >/dev/null
            su builder -c "cd /build && CARGO_HOME=/cargo-home makepkg --noconfirm --nodeps -f"
            makepkg --printsrcinfo -p /build/PKGBUILD >/dev/null 2>&1 || true
            echo "--- namcap PKGBUILD"; namcap /build/PKGBUILD || true
            echo "--- namcap package";  namcap /build/portalis-*.pkg.tar.zst || true
            pacman -U --noconfirm /build/portalis-*.pkg.tar.zst >/dev/null
            pacman -Ql portalis | grep -E "bin/portalis|applications|scalable|licenses"
            if ldd /usr/bin/portalis | grep "not found"; then echo "FAIL ldd"; exit 1; fi
            echo "PASS arch: makepkg, pacman -U, ldd clean"
        '
    mkdir -p "$OUT"
    cp "$work"/portalis-*.pkg.tar.zst "$OUT/"
}

for step in "${STEPS[@]}"; do
    "step_$step"
done
