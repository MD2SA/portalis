# Packaging

Formats: portable tarball, `.deb`, `.rpm` (x86_64, built once in a Rocky
Linux 9 container, glibc 2.34, so the artifacts run on that or newer), Arch
`.pkg.tar.zst` (built in an Arch Linux container), and AUR PKGBUILDs in
`packaging/aur/` (`portalis` and `portalis-git`). All install the GUI binary
`portalis`, the desktop entry, icons and licenses. System package installs
also install:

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
when `pkexec` or a backend is missing from `PATH`, or when no Vulkan driver is
installed. Nothing in `crates/portalis-core/src/` or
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
  right glib package on Fedora, RHEL and openSUSE. It also recommends the Mesa
  Vulkan drivers: `mesa-vulkan-drivers(x86-64)` on Fedora and RHEL, and
  `libvulkan_intel`, `libvulkan_radeon`, `libvulkan_nouveau` and `libvulkan_lvp`
  on openSUSE. One RPM serves all of them because `dnf` and `zypper` skip
  recommended names that the distribution does not have. A driver is never
  required, because NVIDIA users may have their own. If the Vulkan loader is
  already installed without a driver, `dnf` treats that as the user's choice and
  does not add one. The release installer warns in that case.
- Arch (`packaging/aur/portalis/PKGBUILD` and
  `packaging/aur/portalis-git/PKGBUILD`): depends on `polkit` in addition to the
  GPUI libraries. `optdepends` list the `globalprotect-openconnect` backend,
  a Vulkan driver, `sudo`, `doas`, `curl` and `glib2`. The driver stays optional
  because the right package depends on the graphics card and `pacman` would
  otherwise pick one without knowing it.
- Tarball (`packaging/tarball/install.sh`): never installs packages. It warns
  when `pkexec`, a GlobalProtect backend, a shared library or a Vulkan driver is
  missing.

`installers/install.sh` looks for a Vulkan driver manifest after an install, in
the places the Vulkan loader searches, and prints the install command for the
package manager when there is none. The install still succeeds. A manifest shows
that a driver is installed, not that it works. It also does this check for the
tarball, because `sudo` drops the variables the loader reads. The tarball's own
`install.sh` checks only when it is run directly.

## Build

```bash
packaging/build.sh                 # build image + tarball, .deb, .rpm, SHA256SUMS in target/packages/, then test
packaging/build.sh build           # build only (add --no-image to reuse the builder image)
packaging/build.sh test --only deb:debian,rpm:fedora   # limit install tests
packaging/build.sh installer       # run installers/install.sh against the artifacts, including the Vulkan driver check
packaging/build.sh arch            # makepkg the Arch PKGBUILD in an archlinux container, namcap, pacman -U
PORTALIS_ARCH_REF=vX.Y.Z packaging/build.sh arch  # build the Arch package from a release tag
```

`packaging/build.sh arch` also adds the resulting `.pkg.tar.zst` to
`target/packages/SHA256SUMS`. The release workflow runs it with
`PORTALIS_ARCH_REF` set to the tag so the package is built from the tagged
source.

`packaging/build-artifacts.sh` does the actual work inside the builder image
(`packaging/containers/Containerfile.builder`, Rocky Linux 9 with rustup,
cargo-deb and cargo-generate-rpm). It can also run on any Linux host with
rustup, cargo-deb and cargo-generate-rpm. Package metadata is in
`crates/portalis-gui/Cargo.toml` (`[package.metadata.deb]`,
`[package.metadata.generate-rpm]`). The build fails if either binary requires a
GLIBC symbol above `MAX_GLIBC` (default 2.34), keeping the glibc baseline from
regressing. The first build compiles GPUI and takes several minutes.

## Arch and AUR

The release also publishes `portalis-$version-1-x86_64.pkg.tar.zst`, built in an
Arch Linux container from the tagged source. The AUR packages are prepared in
`packaging/aur/` but are not published yet. Publishing is on hold because the
AUR does not accept new maintainers, so the packages cannot be published. Upload
instructions are in [`packaging/aur/README.md`](../packaging/aur/README.md).

- `packaging/aur/portalis/PKGBUILD`: AUR `portalis`, builds from the GitHub tag
  tarball `v$pkgver`. After the tag exists, run `updpkgsums` to replace the
  placeholder checksum and regenerate `.SRCINFO` with
  `makepkg --printsrcinfo > .SRCINFO`.
- `packaging/aur/portalis-git/PKGBUILD`: AUR `portalis-git`, builds from the
  latest commit on `develop` through `#branch=develop`. Regenerate `.SRCINFO`
  only when the PKGBUILD metadata changes.
- `packaging/aur/README.md`: first-upload steps, validation and release updates.

## Release

1. On a branch from `develop`, bump `version` in `[workspace.package]` of the root
   `Cargo.toml` (every crate inherits it) and `pkgver` in
   `packaging/aur/portalis/PKGBUILD`. Move the `Unreleased` section of
   `CHANGELOG.md` under the new version and date it. Open a
   pull request to `develop` and merge it when `portalis` passes.
2. Open a pull request from `develop` to `main`:

   ```bash
   gh pr create --base main --head develop --title "Release X.Y.Z"
   ```

   It runs the full CI: `portalis`, package builds, the install matrix and the
   smoke test. Fix failures through a pull request to `develop`. The release
   pull request then updates and CI runs again.
3. When CI passes, merge the pull request with **Create a merge commit**.
4. Tag the merge commit and push the tag:

   ```bash
   git switch main && git pull
   git tag -a vX.Y.Z -m "Portalis X.Y.Z"
   git push origin vX.Y.Z
   ```

5. `.github/workflows/release.yml` checks the tag against the workspace version,
   builds the Rocky Linux artifacts and the Arch `.pkg.tar.zst` (with
   `PORTALIS_ARCH_REF` set to the tag), verifies `SHA256SUMS`, and creates the
   GitHub release as a draft with the matching `CHANGELOG.md` section as notes.
   It uploads all assets, the universal `install.sh` and `SHA256SUMS`. It then
   creates keyless signed build provenance attestations for every asset with
   `actions/attest`, including `install.sh` and `SHA256SUMS`, before it
   publishes the release. A failed attestation leaves the release as a draft.
   Re-runs update the assets of a draft or published release without turning a
   published release back into a draft, and attest the updated assets again.
   The in-app updater still checks `SHA256SUMS` only and does not verify
   attestations.
6. Update `packaging/aur/portalis` when AUR publishing can resume: run
   `updpkgsums`, regenerate `.SRCINFO` with
   `makepkg --printsrcinfo > .SRCINFO`, and push `PKGBUILD` and `.SRCINFO` to
   the AUR `portalis` repository. This step is on hold because the AUR does not
   accept new maintainers, so the AUR packages cannot be published. See
   [`packaging/aur/README.md`](../packaging/aur/README.md).

Install results for every target are kept in
[TESTING.md](TESTING.md#current-matrix-status).
