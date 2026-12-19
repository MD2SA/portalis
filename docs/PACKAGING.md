# Packaging

Formats: portable tarball, `.deb`, `.rpm` (x86_64, built once in a Rocky
Linux 9 container, glibc 2.34, so the artifacts run on that or newer), and Arch
`PKGBUILD` / `PKGBUILD-git`. All install the GUI binary `portalis`, the desktop
entry, icons and licenses. System package installs also install:

- `/usr/libexec/portalis/portalis-helper` (mode 0755), the polkit-launched
  helper that runs the validated `gpclient` connect and disconnect commands. It
  is built from `crates/portalis-helper` as `-p portalis-helper --bin portalis-helper`.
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
when `pkexec` or a backend is missing from `PATH`. Nothing in `crates/portalis-core/src/` or
`crates/portalis-gui/src` is touched by packaging.

## Dependencies

Passwordless connect uses `pkexec` and polkit. `sudo` and `doas` are kept as a
fallback for systems without polkit or outside an active local session. The
`gpclient` backend is not packaged in most distributions, so it is suggested or
optional rather than required.

- Debian and Ubuntu (`crates/portalis-gui/Cargo.toml` `[package.metadata.deb]`):
  depends on `libc6 (>= 2.34)`, `libgcc-s1`, `libxcb1`, `libxkbcommon0`,
  `libxkbcommon-x11-0`, `libvulkan1` and `libwayland-client0`, recommends
  `pkexec | policykit-1`, `sudo | doas`, a Vulkan driver, fontconfig, `curl` and
  `libglib2.0-bin` (for `gdbus`), and
  suggests `globalprotect-openconnect` and `libegl1`. The explicit list
  replaces `$auto` because the RPM-based builder has no `dpkg-shlibdeps`.
- RPM (`[package.metadata.generate-rpm.requires]` and `.recommends`): requires
  the Vulkan and Wayland client sonames, recommends `polkit`, `sudo`, `doas`,
  `fontconfig`, `curl` and the file `/usr/bin/gdbus`, which resolves to the
  right glib package on Fedora, RHEL and openSUSE.
- Arch (`packaging/arch/PKGBUILD` and `PKGBUILD-git`): depends on `polkit` in
  addition to the GPUI libraries. `optdepends` list the AUR
  `globalprotect-openconnect` backend, a Vulkan driver, `sudo`, `doas`, `curl`
  and `glib2`.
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
(`packaging/containers/Containerfile.builder`, Rocky Linux 9 with rustup,
cargo-deb and cargo-generate-rpm). It can also run on any Linux host with
rustup, cargo-deb and cargo-generate-rpm. Package metadata is in
`crates/portalis-gui/Cargo.toml` (`[package.metadata.deb]`,
`[package.metadata.generate-rpm]`). The build fails if either binary requires a
GLIBC symbol above `MAX_GLIBC` (default 2.34), keeping the glibc baseline from
regressing. The first build compiles GPUI and takes several minutes.

## Arch

- `packaging/arch/PKGBUILD`: builds from the GitHub tag tarball `v$pkgver`.
  After tagging, run `updpkgsums` because the checksum is `SKIP` until then.
- `packaging/arch/PKGBUILD-git`: AUR `portalis-git`, builds from `main`. Copy it
  as `PKGBUILD` into the AUR repo and run
  `makepkg --printsrcinfo > .SRCINFO`.

## Release

1. On `develop`, bump `version` in `[workspace.package]` of the root
   `Cargo.toml` (every crate inherits it) and `pkgver` in
   `packaging/arch/PKGBUILD`. Move the `Unreleased` section of `CHANGELOG.md`
   under the new version and date it.
2. Create `release/X.Y.Z` from `develop` and push it. That push runs the full CI:
   `portalis`, package builds, the install matrix and the smoke test. You can
   also run the `CI` workflow manually from the Actions tab.
3. When CI passes, merge `release/X.Y.Z` into `main` with `--no-ff` to record
   the release merge, tag `vX.Y.Z` on that merge commit, and push `main` and the
   tag. Repository rulesets protect `develop`, `main` and `v*` tags from
   deletion and force pushes. `develop` and `release/**` require linear
   history, while `main` allows merge commits for releases.
4. `.github/workflows/release.yml` checks the tag against the workspace version,
   builds the three artifacts in the builder image, verifies `SHA256SUMS`, and
   publishes the GitHub release with the matching `CHANGELOG.md` section as
   notes. It does not run the install matrix again.
5. Run `updpkgsums` on the PKGBUILD and push it to the AUR.
6. Delete `release/X.Y.Z` after the release if you no longer need it.

Install results for every target are kept in
[TESTING.md](TESTING.md#current-matrix-status).
