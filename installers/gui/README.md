# Desktop installer

Source-build installer for the GPUI desktop app in `crates/portalis-gui`. It installs
the binary, a desktop entry, an icon and, in system mode, the polkit helper and
policy. It does not install the GlobalProtect backend, a Rust toolchain or GPU
drivers.

Release packages (`.deb`, `.rpm`, tarball and AUR) are also available on the
[GitHub Releases](https://github.com/MD2SA/portalis/releases) page. See
[`docs/INSTALL.md`](../../docs/INSTALL.md) for per-distribution package
instructions.

The desktop app stores its configuration in `~/.config/portalis/config.toml`.
Installing or removing it does not touch that file.

## Files

| File | Purpose |
|---|---|
| `install-gui.sh` | Build and install or uninstall the desktop app. |
| `portalis.desktop` | Desktop entry (`Exec=portalis`, `StartupWMClass=portalis`). |
| `portalis.svg` | Original shield and power icon, no GP Connect artwork. |
| `portalis-privilege-setup` | Removes an old sudoers rule from previous versions. It cannot create one. |
| `io.github.md2sa.portalis.policy` | Polkit actions for the VPN helper and the old-rule cleanup. |

## Requirements

Install a recent stable Rust toolchain (`rustup` if your distribution package
is older), a C compiler, `pkg-config`, fontconfig and the Wayland/X11/Vulkan
development libraries. Package names vary:

| Distribution | Example packages |
|---|---|
| Arch Linux | `rust gcc pkgconf fontconfig wayland libxkbcommon libxcb libxkbcommon-x11 vulkan-icd-loader` |
| Debian / Ubuntu | `build-essential pkg-config rustc cargo libfontconfig1-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1` |
| Fedora | `rust cargo gcc pkgconf-pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel vulkan-loader` |
| openSUSE | `rust cargo gcc pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel libvulkan1` |
| Alpine (musl, builds but not runtime-tested) | `bash build-base pkgconf rust cargo fontconfig-dev wayland-dev libxkbcommon-dev libxcb-dev libxkbcommon-x11 vulkan-loader` |

Building `portalis` needs rustc 1.95 or newer. The distribution `rustc`
packages are recent enough on Fedora, openSUSE, Arch and Alpine, but not on
Debian stable (1.85) or Ubuntu LTS (24.04 ships 1.75, 26.04 ships 1.93). Use
`rustup` there. Alpine is verified with `cargo test` and `cargo check` only,
with no release link or runtime test (see
[`docs/PORTABILITY.md`](../../docs/PORTABILITY.md)). The installer needs `bash`,
which Alpine does not ship by default.

GPUI also needs a working Vulkan driver (Mesa `vulkan-radeon` or
`vulkan-intel`, `mesa-vulkan-drivers`, or the NVIDIA driver), a Wayland or X11
session, a browser for SSO/MFA, and one supported backend:

- `globalprotect-openconnect` (free backend), providing `gpclient` and
  `gpauth`. Install it from your distribution, the AUR or the
  [upstream releases](https://github.com/yuezk/GlobalProtect-openconnect/releases).
- the official GlobalProtect CLI, providing `globalprotect`, from your
  organisation's vendor packages.

For the free backend, packaged and system installs connect without a password
through the polkit-launched `/usr/libexec/portalis/portalis-helper`. The
`io.github.md2sa.portalis.helper` action has `allow_active=yes`, so an active
local desktop session needs no password. Without `pkexec` or polkit, or in a
remote or inactive session, Portalis falls back to `sudo` or `doas` and asks
for the password. `doas` must be configured for noninteractive use.

The installer never installs packages. It stops if `cargo` is missing and only
warns when `pkg-config`, a C compiler, `vulkaninfo`, `pkexec`, or a backend is
missing from `PATH`. Package and dependency names differ by distribution.

## Install

The default is a system-wide install under `/usr/local` plus the polkit files
under `/usr`:

```bash
./installers/gui/install-gui.sh
```

The release build runs as your user and honours `CARGO_TARGET_DIR` (otherwise
it uses the repository's `target/`). The final copy uses `sudo`, or `doas` when
sudo is not installed, only for:

```text
/usr/local/bin/portalis
/usr/libexec/portalis/portalis-helper
/usr/libexec/portalis/portalis-privilege-setup
/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy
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

`--user` refuses to run as root and needs no privilege helper. It skips the
polkit policy and helpers because polkit needs system paths. Without the
helper Portalis falls back to asking for a sudo or doas password. If
`~/.local/bin` is not in your PATH, add it before launching the app or the
desktop entry's `Exec=portalis` may not resolve.

To use a shared target directory:

```bash
CARGO_TARGET_DIR=/path/to/portalis/target ./installers/gui/install-gui.sh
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

Uninstall removes only the binary, desktop entry, icon and, in system mode, the
polkit policy and helpers. It leaves `~/.config/portalis/config.toml`, logs and
the backend untouched. System-mode uninstall uses the same `sudo`/`doas`
selection as install. Remove an old sudoers rule from previous versions with
**Remove old sudo rule** in Settings > Privileges & diagnostics.

## Limitations

- **Source build only for this script.** Release packages are available from
  GitHub Releases, but there is no automatic updater. Rebuild and reinstall
  after pulling changes. GPUI is pinned to 0.3.0 and newer versions are not
  supported by this code.
- **Linux on x86_64 is the current target.** The installer does not require
  systemd. The shared platform layer probes systemd, OpenRC and runit, with
  best-effort service support where the backend provides it.
- **GPU and display server required.** GPUI renders through Vulkan and needs a
  Wayland or X11 session. It cannot start from a TTY or an SSH shell. A blank
  window usually means a missing or broken Vulkan driver. See
  [`docs/TROUBLESHOOTING.md`](../../docs/TROUBLESHOOTING.md).
- **Desktop integration needs a session bus.** Tray, notifications and theme
  following use the session D-Bus. A StatusNotifier host is needed for the tray
  icon. Without one, closing the window quits the app.
- **No file association.** The installer does not register a MIME handler or a
  systemd user unit. Autostart is configured in Settings > General.

## Checks

```bash
bash -n installers/gui/install-gui.sh
shellcheck installers/gui/install-gui.sh   # if installed
```

See [`docs/gpui.md`](../../docs/gpui.md) for the app guide and
[`docs/INSTALL.md`](../../docs/INSTALL.md) for packaged installs.
