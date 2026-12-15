# GPUI desktop installer

Source-build packaging for the GPUI desktop app in `crates/gp-gui`.
This installs the binary, a desktop entry and an icon. It does not install the
GlobalProtect backend, a Rust toolchain or GPU drivers, and there is no
distribution package or prebuilt desktop binary yet.

The desktop app stores its configuration in `~/.config/portalis/config.toml`.
Installing or removing it does not touch that file.

## Files

| File | Purpose |
|---|---|
| `install-gui.sh` | Build and install or uninstall the desktop app. |
| `portalis.desktop` | Desktop entry (`Exec=portalis`, `StartupWMClass=portalis`). |
| `portalis.svg` | Original shield + terminal icon; no GP Connect artwork. |

## Dependencies

Install a recent stable Rust toolchain (`rustup` if your distribution package
is older), a C compiler, `pkg-config`, fontconfig and the Wayland/X11/Vulkan
development libraries. Package names vary:

| Distribution | Example packages |
|---|---|
| Arch Linux | `rust gcc pkgconf fontconfig wayland libxkbcommon libxcb libxkbcommon-x11 vulkan-icd-loader` |
| Debian / Ubuntu | `build-essential pkg-config rustc cargo libfontconfig1-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1` |
| Fedora | `rust cargo gcc pkgconf-pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel vulkan-loader` |
| openSUSE | `rust cargo gcc pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel libvulkan1` |
| Alpine (musl; builds, not runtime-tested) | `bash build-base pkgconf rust cargo fontconfig-dev wayland-dev libxkbcommon-dev libxcb-dev libxkbcommon-x11 vulkan-loader` |

Building `portalis` needs rustc 1.95 or newer. The distribution `rustc` packages
are recent enough on Fedora, openSUSE, Arch and Alpine (1.99 to 1.100 in
December 2026), but not on Debian stable (1.85) or Ubuntu LTS (24.04 ships
1.75, 26.04 ships 1.93); use `rustup` there. The core library alone builds with Debian stable's 1.85 but not
Ubuntu 24.04's 1.75 (it cannot read the version 4 `Cargo.lock`). Alpine is
verified with `cargo test` and `cargo check` only, no release link or
runtime test (see [`docs/PORTABILITY.md`](../../docs/PORTABILITY.md)); the installer needs
`bash`, which Alpine does not ship by default.

GPUI also needs a working Vulkan driver (Mesa `vulkan-radeon`/`vulkan-intel`,
`mesa-vulkan-drivers`, or the NVIDIA driver), a Wayland or X11 session, a
browser for SSO/MFA, and one supported backend:

- `globalprotect-openconnect` (free backend), providing `gpclient` and
  `gpauth`, or
- the official GlobalProtect CLI, providing `globalprotect`. On Arch Linux the
  optional helper [`../arch/gp_install_arch.sh`](../arch/gp_install_arch.sh)
  installs it from the vendor tarball; on Debian/Ubuntu, Fedora and openSUSE use
  the vendor `.deb`/`.rpm` with your package manager.

The app runs as your user. Only the free backend's `gpclient` commands need
elevation. The desktop app asks for a sudo password itself, or uses `doas -n`
with a passwordless rule when `PORTALIS_PRIVILEGE=doas` is set.

The installer never installs packages. It stops if `cargo` is missing and only
warns when `pkg-config`, a C compiler or `vulkaninfo` is missing from `PATH`;
package and dependency names differ by distribution.

## Install

The default is a system-wide install under `/usr/local`:

```bash
./installers/gui/install-gui.sh
```

The release build runs as your user and honours `CARGO_TARGET_DIR` (otherwise
it uses the repository's `target/`). The final copy uses `sudo`, or `doas` when
sudo is not installed, only for:

```text
/usr/local/bin/portalis
/usr/local/share/applications/portalis.desktop
/usr/local/share/icons/hicolor/scalable/apps/portalis.svg
```

Select a helper explicitly with `SUDO` or `DOAS`:

```bash
SUDO=/usr/bin/sudo ./installers/gui/install-gui.sh
DOAS=/usr/bin/doas ./installers/gui/install-gui.sh
```

If neither helper is available and you are not root, the installer stops with
an error and suggests `--user`. A system install never runs package-manager
commands.

For a per-user install under `~/.local`:

```bash
./installers/gui/install-gui.sh --user
```

This writes:

```text
~/.local/bin/portalis
~/.local/share/applications/portalis.desktop
~/.local/share/icons/hicolor/scalable/apps/portalis.svg
```

`--user` refuses to run as root and needs no privilege helper. If
`~/.local/bin` is not in your PATH, add it before launching the app or the
desktop entry's `Exec=portalis` may not resolve.

To use a shared target directory:

```bash
CARGO_TARGET_DIR=/path/to/gp-arch/target ./installers/gui/install-gui.sh
```

The copies are atomic: each file is staged as a temporary file in its
destination directory and renamed into place, so an interrupted install cannot
leave a truncated `portalis`.

## Uninstall

Use the same mode that was installed:

```bash
./installers/gui/install-gui.sh --uninstall
./installers/gui/install-gui.sh --uninstall --user
```

Uninstall removes only the binary, desktop entry and icon. It leaves
`~/.config/portalis/config.toml`, logs and the backend untouched. System-mode
uninstall uses the same `sudo`/`doas` selection as install.

## Limitations

- **Source build only.** There is no prebuilt `portalis` release, distribution
  package or automatic updater yet. Rebuild and reinstall after pulling
  changes. GPUI is pinned to 0.3.0 and newer versions are not supported by this
  code.
- **Linux on x86_64 is the current target.** The installer does not require
  systemd; the shared platform layer probes systemd, OpenRC and runit, with
  best-effort service support where the backend provides it.
- **GPU and display server required.** GPUI renders through Vulkan and needs a
  Wayland or X11 session. It cannot start from a TTY or an SSH shell. A black
  window usually means a missing or broken Vulkan driver; see
  [`../../docs/gpui.md`](../../docs/gpui.md#troubleshooting).
- **Incomplete desktop app.** Some features are not exposed yet, including
  tray integration, notifications, a light theme and per-profile settings
  beyond Connection; see [`../../docs/gpui-migration.md`](../../docs/gpui-migration.md).
- **No desktop integration beyond the entry.** The installer does not register
  a MIME handler, autostart entry, systemd user unit or package-manager
  integration.
- **Icon.** `portalis.svg` is an original geometric mark created for this
  repository under the project's MIT licence. No GP Connect or Palo Alto
  Networks artwork is copied, so no third-party icon attribution is needed.

## Checks

```bash
bash -n installers/gui/install-gui.sh
shellcheck installers/gui/install-gui.sh   # if installed
```

See [`../../docs/gpui.md`](../../docs/gpui.md) for the app guide and
[`../../docs/gpui-migration.md`](../../docs/gpui-migration.md) for the porting
status.
