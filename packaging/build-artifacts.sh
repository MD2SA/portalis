#!/usr/bin/env bash
#
# build-artifacts.sh - build the portalis release binary once and wrap it as a
# portable tarball, a .deb and an .rpm, plus SHA256SUMS.
#
# Runs inside the builder image (packaging/containers/Containerfile.builder) or
# any Linux host with rustup stable, cargo-deb and cargo-generate-rpm.
# packaging/build.sh and .github/workflows/release.yml both call it.
#
# Usage: packaging/build-artifacts.sh [OUT_DIR]   (default: <repo>/target/packages)
#
# Environment:
#   CARGO_TARGET_DIR   Cargo build directory (default: <repo>/target)
#   FORMATS            Space-separated subset of "tarball deb rpm" (default: all)
#   MAX_GLIBC          Highest allowed GLIBC symbol version (default: 2.34)
#
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/target/packages}"
FORMATS="${FORMATS:-tarball deb rpm}"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
case "$TARGET_DIR" in /*) ;; *) TARGET_DIR="$ROOT/$TARGET_DIR" ;; esac
export CARGO_TARGET_DIR="$TARGET_DIR"

log() { printf '==> %s\n' "$*"; }
die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}
want() { case " $FORMATS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# The release version is the workspace version (the tag is v$VERSION); every
# crate inherits it.
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\([^"]*\)".*/\1/p}' "$ROOT/Cargo.toml" | head -n1)"
[ -n "$VERSION" ] || die "cannot read [workspace.package] version from $ROOT/Cargo.toml"
ARCH="$(uname -m)"
[ "$ARCH" = x86_64 ] || die "only x86_64 is packaged (this host is $ARCH)"

mkdir -p "$OUT"
rm -f "$OUT"/portalis[-_]* "$OUT/SHA256SUMS"

log "building portalis $VERSION (release, stripped) in $TARGET_DIR"
(
    cd -- "$ROOT"
    CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --locked --release -p portalis
)
BIN="$TARGET_DIR/release/portalis"
[ -x "$BIN" ] || die "build finished but $BIN is missing"

log "building portalis-helper $VERSION (release, stripped) in $TARGET_DIR"
(
    cd -- "$ROOT"
    CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --locked --release -p portalis-helper --bin portalis-helper
)
HELPER_BIN="$TARGET_DIR/release/portalis-helper"
[ -x "$HELPER_BIN" ] || die "build finished but $HELPER_BIN is missing"

MAX_GLIBC="${MAX_GLIBC:-2.34}"
[[ "$MAX_GLIBC" =~ ^[0-9]+(\.[0-9]+)+$ ]] ||
    die "MAX_GLIBC must be a version like 2.34 (got $MAX_GLIBC)"

highest_glibc() {
    local out
    out="$(objdump -T "$1" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n1 || true)"
    printf '%s' "${out#GLIBC_}"
}

check_glibc() {
    local label="$1" bin="$2" max
    max="$(highest_glibc "$bin")"
    [ -n "$max" ] || die "cannot find a GLIBC symbol version in $label"
    log "$label highest glibc symbol version: $max"
    if [ "$max" != "$MAX_GLIBC" ] &&
        [ "$(printf '%s\n%s\n' "$max" "$MAX_GLIBC" | sort -V | tail -n1)" = "$max" ]; then
        die "$label needs GLIBC_$max, above MAX_GLIBC $MAX_GLIBC"
    fi
}

check_glibc "portalis" "$BIN"
check_glibc "portalis-helper" "$HELPER_BIN"

if want tarball; then
    name="portalis-$VERSION-$ARCH-linux-gnu"
    stage="$TARGET_DIR/packaging/$name"
    log "assembling $name.tar.gz"
    rm -rf "$stage"
    install -Dm755 "$BIN" "$stage/bin/portalis"
    install -Dm755 "$HELPER_BIN" "$stage/libexec/portalis/portalis-helper"
    install -Dm755 "$ROOT/installers/gui/portalis-privilege-setup" "$stage/libexec/portalis/portalis-privilege-setup"
    install -Dm644 "$ROOT/installers/gui/io.github.md2sa.portalis.policy" "$stage/share/polkit-1/actions/io.github.md2sa.portalis.policy"
    install -Dm644 "$ROOT/installers/gui/portalis.desktop" "$stage/share/applications/portalis.desktop"
    install -Dm644 "$ROOT/installers/gui/portalis.svg" "$stage/share/icons/hicolor/scalable/apps/portalis.svg"
    for size in 32 48 64 128 256 512; do
        install -Dm644 "$ROOT/packaging/icons/hicolor/${size}x${size}/apps/portalis.png" \
            "$stage/share/icons/hicolor/${size}x${size}/apps/portalis.png"
    done
    install -Dm755 "$ROOT/packaging/tarball/install.sh" "$stage/install.sh"
    install -Dm644 "$ROOT/packaging/tarball/README.txt" "$stage/README.txt"
    install -Dm644 "$ROOT/LICENSE" "$stage/LICENSE"
    install -Dm644 "$ROOT/crates/portalis-gui/assets/fonts/LICENSE-Inter.txt" "$stage/LICENSE-Inter.txt"
    install -Dm644 "$ROOT/crates/portalis-gui/assets/icons/LICENSE-Lucide.txt" "$stage/LICENSE-Lucide.txt"
    printf '%s\n' "$VERSION" >"$stage/VERSION"
    # Reproducible-ish archive: fixed owner and sorted names.
    tar --sort=name --owner=0 --group=0 --numeric-owner \
        -C "$TARGET_DIR/packaging" -czf "$OUT/$name.tar.gz" "$name"
fi

if want deb; then
    log "building .deb with cargo-deb"
    (
        cd -- "$ROOT"
        cargo deb -p portalis --no-build --no-strip --deb-version "$VERSION-1" \
            --output "$OUT/portalis_${VERSION}-1_amd64.deb"
    )
fi

if want rpm; then
    log "building .rpm with cargo-generate-rpm"
    (
        cd -- "$ROOT"
        cargo generate-rpm -p crates/portalis-gui \
            --set-metadata "version = \"$VERSION\"" \
            --set-metadata 'release = "1"' \
            --output "$OUT/portalis-$VERSION-1.$ARCH.rpm"
    )
fi

(
    cd -- "$OUT"
    sha256sum portalis[-_]* >SHA256SUMS
)
log "artifacts in $OUT:"
cat "$OUT/SHA256SUMS"
