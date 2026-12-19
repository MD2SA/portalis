# Packaging

Formats: portable tarball, `.deb`, `.rpm` (x86_64, built once in a Debian stable
container so glibc is the lowest of the tested set), and Arch `PKGBUILD` /
`PKGBUILD-git`. All install the GUI binary `portalis`, the desktop entry, icons
and licenses. System package installs also install:

- `/usr/libexec/portalis/portalis-helper` (mode 0755), the polkit-launched
  helper that runs the validated `gpclient` connect and disconnect commands. It
  is built from the root crate as `-p portalis-vpn --bin portalis-helper`.
- `/usr/libexec/portalis/portalis-privilege-setup` (mode 0755), the
  polkit-launched helper that removes a legacy `/etc/sudoers.d/portalis-<user>`
  rule left by previous versions. It cannot create rules.
- `/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy` (mode 0644),
  which defines the `io.github.md2sa.portalis.helper` action used to run the VPN
  helper and the `io.github.md2sa.portalis.privilege-setup` action used to
  authenticate removal of old sudoers rules. The helper action has
  `allow_active=yes`.

The portable tarball's system install (`sudo ./install.sh`) installs these three
files at the fixed `/usr` paths too. `--user` and `--prefix` installs skip them
with a note because polkit requires system paths. The tarball installer warns
when `pkexec` or a backend is missing from `PATH`. Nothing in `src/` or
`crates/gp-gui/src` is touched by packaging.

## Dependencies

Passwordless connect uses `pkexec` and polkit. `sudo` and `doas` are kept as a
fallback for systems without polkit or outside an active local session. The
`gpclient` backend is not packaged in most distributions, so it is suggested or
optional rather than required.

- Debian and Ubuntu (`crates/gp-gui/Cargo.toml` `[package.metadata.deb]`):
  depends on `libvulkan1` and `libwayland-client0`, recommends
  `pkexec | policykit-1`, `sudo | doas`, a Vulkan driver and fontconfig, and
  suggests `globalprotect-openconnect` and `libegl1`.
- RPM (`[package.metadata.generate-rpm.requires]` and `.recommends`): requires
  the Vulkan and Wayland client sonames, recommends `polkit`, `sudo`, `doas`
  and `fontconfig`.
- Arch (`packaging/arch/PKGBUILD` and `PKGBUILD-git`): depends on `polkit` in
  addition to the GPUI libraries. `optdepends` list the AUR
  `globalprotect-openconnect` backend, a Vulkan driver, `sudo` and `doas`.
- Tarball (`packaging/tarball/install.sh`): never installs packages. It warns
  when `pkexec`, a GlobalProtect backend or a shared library is missing.

## Build

```bash
packaging/build.sh                 # build image + tarball, .deb, .rpm, SHA256SUMS in target/packages/, then test
packaging/build.sh build           # build only (add --no-image to reuse the builder image)
packaging/build.sh test --only deb:debian,rpm:fedora   # limit install tests
packaging/build.sh arch            # makepkg PKGBUILD in an archlinux container, namcap, pacman -U
```

`packaging/build-artifacts.sh` does the actual work inside the builder image
(`packaging/containers/Containerfile.builder`). It can also run on any Debian
host with rustup, cargo-deb and cargo-generate-rpm. Package metadata is in
`crates/gp-gui/Cargo.toml` (`[package.metadata.deb]`,
`[package.metadata.generate-rpm]`). The first build compiles GPUI and takes
several minutes.

## Arch

- `packaging/arch/PKGBUILD`: builds from the GitHub tag tarball `v$pkgver`.
  After tagging, run `updpkgsums` because the checksum is `SKIP` until then.
- `packaging/arch/PKGBUILD-git`: AUR `portalis-git`, builds from `main`. Copy it
  as `PKGBUILD` into the AUR repo and run
  `makepkg --printsrcinfo > .SRCINFO`.

## Release

1. Bump `version` in `[workspace.package]` of the root `Cargo.toml` (every crate
   inherits it, and bump `pkgver` in `packaging/arch/PKGBUILD`), then commit.
2. Tag `vX.Y.Z` and push the tag.
3. `.github/workflows/release.yml` checks the tag matches the workspace version
   in `Cargo.toml`, builds the three artifacts in the builder image, runs the
   install tests (deb on Debian, rpm on Fedora, tarball on Debian), verifies
   `SHA256SUMS` and attaches everything to the GitHub release.
4. Run `updpkgsums` on the PKGBUILD and push to the AUR.

## Tested (local, podman)

| Artifact | Result |
|---|---|
| `.deb` | PASS on debian:stable (13) and ubuntu:24.04 (v0.12.2): `apt install ./x.deb`, files present, `ldd` clean, Vulkan/Wayland libs pulled in, starts headless without loader error, removal clean |
| `.deb` | PASS on ubuntu:26.04 (glibc 2.43, v0.13.0): same checks with `apt install ./x.deb`, removal clean |
| `.rpm` | PASS on fedora:latest (45) (v0.12.2): same checks with `dnf install ./x.rpm` |
| `.rpm` | PASS on opensuse/tumbleweed (glibc 2.44, v0.13.0) and opensuse/leap:16.0 (glibc 2.40, v0.13.0): same checks with `zypper install ./x.rpm`, removal clean |
| tarball | PASS on debian:stable and fedora:latest via `install.sh` (and `--uninstall`) |
| PKGBUILD / -git | `makepkg --printsrcinfo` parses. The full `build.sh arch` build was not run. |

Not run: the full `build.sh arch` makepkg build, `updpkgsums` without a tag, the
first real tag run of the release workflow, the GitHub workflow itself, or a
real display and GPU launch.
