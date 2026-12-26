#!/usr/bin/env bash
#
# build.sh - build and test the distribution packages in containers.
#
# Usage: packaging/build.sh [--no-test] [--no-image] [--only LIST] [--list] [STEP...]
#
# Steps (default: build test):
#   build      build the builder image (Rocky Linux 9 + rustup) and produce the
#              tarball, .deb, .rpm and SHA256SUMS in target/packages/
#   test       install each artifact in clean containers across the distribution
#              matrix (deb on Debian/Ubuntu/Linux Mint, rpm on Fedora/openSUSE/
#              Rocky, tarball on Debian/Fedora/Arch/Void/Alpine). Targets marked
#              expected-unsupported are reported as XFAIL instead of FAIL.
#   smoke      install the artifact plus sway + Mesa lavapipe in clean containers
#              and start `portalis --settings` against a headless compositor
#              (Wayland; an X11 attempt with Xvfb is informational)
#   installer  run installers/install.sh against the built artifacts in clean
#              containers and check that it brings or asks for a Vulkan driver
#              (the arch target needs the `arch` step first)
#   arch       build packaging/aur/portalis/PKGBUILD from a `git archive` of HEAD
#              (or PORTALIS_ARCH_REF) in an archlinux container, then namcap and
#              pacman -U the result and refresh SHA256SUMS
#
# Options:
#   --no-test    same as giving only `build`
#   --no-image   reuse the existing builder image
#   --only LIST  limit `test`/`smoke`/`installer` to comma-separated targets, e.g.
#                deb:debian,rpm:fedora,tarball:arch
#   --list       print the install-test, smoke and installer matrices and exit
#
# Environment: CONTAINER_RUNTIME (podman|docker; auto-detected).
# Cargo downloads and build output are cached in the portalis-packaging-cargo-home
# and portalis-packaging-target-el9 volumes. Nothing is installed on the host.
#
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd -- "$HERE/.." && pwd)"
OUT="$ROOT/target/packages"
BUILDER=localhost/portalis-packaging-builder

STEPS=()
BUILD_IMAGE=1
ONLY=""
LIST=0
while [ "$#" -gt 0 ]; do
    case "$1" in
    --no-test) STEPS=(build) ;;
    --no-image) BUILD_IMAGE=0 ;;
    --list) LIST=1 ;;
    --only)
        ONLY="${2:?--only needs a list}"
        shift
        ;;
    -h | --help)
        sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/d;s/^# \{0,1\}//;p}' "${BASH_SOURCE[0]}"
        exit 0
        ;;
    build | test | smoke | installer | arch) STEPS+=("$1") ;;
    *)
        echo "unknown argument: $1 (try --help)" >&2
        exit 2
        ;;
    esac
    shift
done

# format:name:image (optionally :expected-unsupported)
TEST_TARGETS=(
    deb:debian:docker.io/library/debian:stable-slim
    deb:debian-oldstable:docker.io/library/debian:oldstable-slim
    deb:debian-testing:docker.io/library/debian:testing-slim
    deb:ubuntu-22.04:docker.io/library/ubuntu:22.04
    deb:ubuntu-24.04:docker.io/library/ubuntu:24.04
    deb:ubuntu-26.04:docker.io/library/ubuntu:26.04
    deb:linuxmint-22:docker.io/linuxmintd/mint22-amd64:latest
    rpm:fedora:registry.fedoraproject.org/fedora:latest
    rpm:fedora-44:registry.fedoraproject.org/fedora:44
    rpm:tumbleweed:registry.opensuse.org/opensuse/tumbleweed:latest
    rpm:leap-16:registry.opensuse.org/opensuse/leap:16.0
    rpm:rocky-9:docker.io/library/rockylinux:9
    rpm:rocky-10:docker.io/library/rockylinux:10
    tarball:debian:docker.io/library/debian:stable-slim
    tarball:fedora:registry.fedoraproject.org/fedora:latest
    tarball:arch:docker.io/library/archlinux:latest
    tarball:void-glibc:ghcr.io/void-linux/void-glibc-full:latest
    tarball:alpine:docker.io/library/alpine:latest:expected-unsupported
)

SMOKE_TARGETS=(
    deb:debian:docker.io/library/debian:stable-slim
    rpm:fedora:registry.fedoraproject.org/fedora:latest
    tarball:debian:docker.io/library/debian:stable-slim
)

INSTALLER_TARGETS=(
    deb:debian:docker.io/library/debian:stable-slim
    deb:ubuntu-24.04:docker.io/library/ubuntu:24.04
    rpm:fedora:registry.fedoraproject.org/fedora:latest
    rpm:tumbleweed:registry.opensuse.org/opensuse/tumbleweed:latest
    rpm:leap-16:registry.opensuse.org/opensuse/leap:16.0
    rpm:rocky-9:docker.io/library/rockylinux:9
    rpm:rocky-10:docker.io/library/rockylinux:10
    arch:arch:docker.io/library/archlinux:latest
    tarball:void-glibc:ghcr.io/void-linux/void-glibc-full:latest
)

expected_reason() {
    case "$1" in
    tarball:alpine) printf '%s' 'musl libc: prebuilt binary links against glibc' ;;
    *) printf '%s' 'expected unsupported' ;;
    esac
}

parse_target() {
    local rest="${1#*:}" image_part
    T_FORMAT="${1%%:*}"
    T_NAME="${rest%%:*}"
    image_part="${rest#*:}"
    T_EXPECTED=0
    case "$image_part" in
    *:expected-unsupported)
        T_EXPECTED=1
        T_IMAGE="${image_part%:expected-unsupported}"
        ;;
    *) T_IMAGE="$image_part" ;;
    esac
    T_ID="$T_FORMAT:$T_NAME"
}

print_matrix() {
    local entry
    printf 'Install test targets (format:name:image):\n'
    for entry in "${TEST_TARGETS[@]}"; do
        parse_target "$entry"
        if [ "$T_EXPECTED" -eq 1 ]; then
            printf '  %-8s %-18s %-58s [expected-unsupported: %s]\n' \
                "$T_FORMAT" "$T_NAME" "$T_IMAGE" "$(expected_reason "$T_ID")"
        else
            printf '  %-8s %-18s %s\n' "$T_FORMAT" "$T_NAME" "$T_IMAGE"
        fi
    done
    printf '\nSmoke test targets (format:name:image):\n'
    for entry in "${SMOKE_TARGETS[@]}"; do
        parse_target "$entry"
        printf '  %-8s %-18s %s\n' "$T_FORMAT" "$T_NAME" "$T_IMAGE"
    done
    printf '\nRelease installer targets (format:name:image):\n'
    for entry in "${INSTALLER_TARGETS[@]}"; do
        parse_target "$entry"
        printf '  %-8s %-18s %s\n' "$T_FORMAT" "$T_NAME" "$T_IMAGE"
    done
}

if [ "$LIST" -eq 1 ]; then
    print_matrix
    exit 0
fi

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
        -v portalis-packaging-cargo-home:/cargo-home \
        -v portalis-packaging-target-el9:/target \
        -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/target \
        "$BUILDER" bash /src/packaging/build-artifacts.sh /out
}

step_test() {
    local results=() entry format name image status ok id log_file detail
    local fail_line glibc_line summary
    [ -d "$OUT" ] || {
        echo "no $OUT; run the build step first" >&2
        exit 1
    }
    mkdir -p "$ROOT/target/test-logs"
    for entry in "${TEST_TARGETS[@]}"; do
        parse_target "$entry"
        format="$T_FORMAT"
        name="$T_NAME"
        image="$T_IMAGE"
        id="$T_ID"
        if [ -n "$ONLY" ] && [[ ",$ONLY," != *",$id,"* ]]; then
            continue
        fi
        log "test $format on $name ($image)"
        log_file="$ROOT/target/test-logs/$format-$name.log"
        if "$RT" run --rm \
            -v "$OUT:/artifacts:ro" \
            -v "$HERE/test-install.sh:/test-install.sh:ro" \
            "$image" sh -c '
                if ! command -v bash >/dev/null 2>&1; then
                    if command -v apk >/dev/null 2>&1; then
                        apk add --no-cache bash >/dev/null
                    elif command -v xbps-install >/dev/null 2>&1; then
                        xbps-install -Sy -y bash >/dev/null
                    fi
                fi
                exec bash /test-install.sh "$@"
            ' _ "$format" /artifacts 2>&1 | tee "$log_file"; then
            ok=1
        else
            ok=0
        fi
        detail=""
        if [ "$ok" -eq 1 ]; then
            if [ "$T_EXPECTED" -eq 1 ]; then
                status=XPASS
                detail="unexpectedly passed; remove expected-unsupported marker"
            else
                status=PASS
            fi
        else
            if [ "$T_EXPECTED" -eq 1 ]; then
                status=XFAIL
                detail="$(expected_reason "$id")"
            else
                status=FAIL
                fail_line="$(grep -m1 '^FAIL ' "$log_file" 2>/dev/null | sed 's/^FAIL //' || true)"
                glibc_line="$(grep -m1 '^glibc: ' "$log_file" 2>/dev/null | sed 's/^glibc: //' || true)"
                detail="glibc=${glibc_line:-unknown}: ${fail_line:-container exited non-zero}"
            fi
        fi
        results+=("$(printf '%-8s %-18s %-5s %s' "$format" "$name" "$status" "$detail")")
    done
    summary="$OUT/install-summary.txt"
    {
        log "install test summary"
        if [ "${#results[@]}" -eq 0 ]; then
            echo "no test targets matched --only $ONLY"
        else
            printf '%s\n' "${results[@]}"
        fi
    } | tee "$summary"
    case "${results[*]:-}" in *" FAIL "* | *" XPASS "*) return 1 ;; esac
    return 0
}

step_smoke() {
    local results=() entry format name image status ok id log_file detail fail_line summary
    [ -d "$OUT" ] || {
        echo "no $OUT; run the build step first" >&2
        exit 1
    }
    mkdir -p "$ROOT/target/smoke-logs"
    for entry in "${SMOKE_TARGETS[@]}"; do
        parse_target "$entry"
        format="$T_FORMAT"
        name="$T_NAME"
        image="$T_IMAGE"
        id="$T_ID"
        if [ -n "$ONLY" ] && [[ ",$ONLY," != *",$id,"* ]]; then
            continue
        fi
        log "smoke $format on $name ($image)"
        log_file="$ROOT/target/smoke-logs/$format-$name.log"
        if "$RT" run --rm \
            -v "$OUT:/artifacts:rw" \
            -v "$HERE/tests/gui-smoke.sh:/gui-smoke.sh:ro" \
            "$image" sh -c '
                if ! command -v bash >/dev/null 2>&1; then
                    if command -v apk >/dev/null 2>&1; then
                        apk add --no-cache bash >/dev/null
                    elif command -v xbps-install >/dev/null 2>&1; then
                        xbps-install -Sy -y bash >/dev/null
                    fi
                fi
                exec bash /gui-smoke.sh "$@"
            ' _ "$format" /artifacts "$format-$name" 2>&1 | tee "$log_file"; then
            ok=1
        else
            ok=0
        fi
        detail=""
        if [ "$ok" -eq 1 ]; then
            status=PASS
        else
            status=FAIL
            fail_line="$(grep -m1 '^FAIL ' "$log_file" 2>/dev/null | sed 's/^FAIL //' || true)"
            detail="${fail_line:-container exited non-zero}"
        fi
        results+=("$(printf '%-8s %-18s %-5s %s' "$format" "$name" "$status" "$detail")")
    done
    summary="$OUT/smoke-summary.txt"
    {
        log "smoke test summary"
        if [ "${#results[@]}" -eq 0 ]; then
            echo "no smoke targets matched --only $ONLY"
        else
            printf '%s\n' "${results[@]}"
        fi
    } | tee "$summary"
    case "${results[*]:-}" in *FAIL*) return 1 ;; esac
    return 0
}

step_installer() {
    local results=() entry status log_file summary
    [ -d "$OUT" ] || {
        echo "no $OUT; run the build step first" >&2
        exit 1
    }
    mkdir -p "$ROOT/target/installer-logs"
    for entry in "${INSTALLER_TARGETS[@]}"; do
        parse_target "$entry"
        if [ -n "$ONLY" ] && [[ ",$ONLY," != *",$T_ID,"* ]]; then
            continue
        fi
        log "installer $T_FORMAT on $T_NAME ($T_IMAGE)"
        log_file="$ROOT/target/installer-logs/$T_FORMAT-$T_NAME.log"
        status=FAIL
        if "$RT" run --rm \
            -v "$OUT:/artifacts:ro" \
            -v "$ROOT/installers/install.sh:/install.sh:ro" \
            -v "$HERE/test-release-installer.sh:/test-release-installer.sh:ro" \
            "$T_IMAGE" sh /test-release-installer.sh /install.sh /artifacts 2>&1 | tee "$log_file"; then
            status=PASS
        fi
        results+=("$(printf '%-8s %-18s %s' "$T_FORMAT" "$T_NAME" "$status")")
    done
    summary="$OUT/installer-summary.txt"
    {
        log "release installer test summary"
        if [ "${#results[@]}" -eq 0 ]; then
            echo "no installer targets matched --only $ONLY"
        else
            printf '%s\n' "${results[@]}"
        fi
    } | tee "$summary"
    case "${results[*]:-}" in *FAIL*) return 1 ;; esac
    return 0
}

step_arch() {
    local version work sum ref
    version="$(sed -n 's/^pkgver=//p' "$HERE/aur/portalis/PKGBUILD")"
    ref="${PORTALIS_ARCH_REF:-HEAD}"
    work="$ROOT/target/packaging-arch"
    rm -rf "$work"
    mkdir -p "$work"
    log "arch: PKGBUILD $version from git archive of $ref (local stand-in for the tag archive)"
    cp "$HERE/aur/portalis/PKGBUILD" "$work/PKGBUILD"
    # Same layout and file name as the GitHub tag archive the PKGBUILD downloads;
    # makepkg uses an existing source file instead of fetching it.
    git -C "$ROOT" archive --format=tar.gz --prefix="portalis-$version/" \
        -o "$work/portalis-$version.tar.gz" "$ref"
    sum="$(sha256sum "$work/portalis-$version.tar.gz" | awk '{print $1}')"
    sed -i "s/^sha256sums=.*/sha256sums=('$sum')/" "$work/PKGBUILD"
    # shellcheck disable=SC2016 # the script is expanded by the container shell
    "$RT" run --rm \
        -v "$work:/build" \
        -v portalis-packaging-cargo-home-arch:/cargo-home \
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
    rm -f "$OUT"/portalis-*.pkg.tar.zst
    cp "$work"/portalis-"$version"-*.pkg.tar.zst "$OUT/"
    (
        cd "$OUT"
        rm -f SHA256SUMS
        sha256sum portalis[-_]* > SHA256SUMS
    )
}

for step in "${STEPS[@]}"; do
    "step_$step"
done
