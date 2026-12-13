# GPUI desktop installer

Source-build packaging for the optional GPUI desktop app in `crates/gp-gui`.
This installs the binary, a desktop entry and an icon. It does not install the
GlobalProtect backend, a Rust toolchain or GPU drivers, and there is no Arch
package or prebuilt desktop binary yet.

The desktop app shares `~/.config/gp-tui/config.toml` with the TUI. Installing
or removing it does not touch that file or the TUI installation.

## Files

| File | Purpose |
|---|---|
| `install-gui.sh` | Build and install or uninstall the desktop app. |
| `gp-tui.desktop` | Desktop entry (`Exec=gp-gui`, `StartupWMClass=gp-tui`). |
| `gp-tui.svg` | Original shield + terminal icon; no GP Connect artwork. |

## Build dependencies

On Arch Linux or an Arch-based distribution:

```bash
sudo pacman -S --needed rust gcc pkgconf fontconfig wayland libxkbcommon \
    libxcb libxkbcommon-x11 vulkan-icd-loader
```

`rust` provides `cargo`; a rustup toolchain works too. GPUI also needs a working
Vulkan driver (Mesa `vulkan-radeon`/`vulkan-intel`, or the NVIDIA driver), a
Wayland or X11 session, a browser for SSO/MFA, and one supported backend:

- `globalprotect-openconnect` (free backend), or
- the official GlobalProtect CLI installed with
  [`../arch/gp_install_arch.sh`](../arch/gp_install_arch.sh).

The app runs as your user. Only the backend commands need `sudo`, and the
desktop app asks for the password itself.

The installer checks for these Arch packages and prints a `pacman` command when
one is missing. It never installs packages or runs `pacman` automatically.

## Install

The default is a system-wide install under `/usr/local`:

```bash
./installers/gui/install-gui.sh
```

The release build runs as your user and honours `CARGO_TARGET_DIR` (otherwise
it uses the repository's `target/`). `sudo` is used only for the final copy of:

```text
/usr/local/bin/gp-gui
/usr/local/share/applications/gp-tui.desktop
/usr/local/share/icons/hicolor/scalable/apps/gp-tui.svg
```

For a per-user install under `~/.local`:

```bash
./installers/gui/install-gui.sh --user
```

This writes:

```text
~/.local/bin/gp-gui
~/.local/share/applications/gp-tui.desktop
~/.local/share/icons/hicolor/scalable/apps/gp-tui.svg
```

`--user` refuses to run as root. If `~/.local/bin` is not in your PATH, add it
before launching the app or the desktop entry's `Exec=gp-gui` may not resolve.

To use a shared target directory:

```bash
CARGO_TARGET_DIR=/path/to/gp-arch/target ./installers/gui/install-gui.sh
```

The copies are atomic: each file is staged as a temporary file in its
destination directory and renamed into place, so an interrupted install cannot
leave a truncated `gp-gui`.

## Uninstall

Use the same mode that was installed:

```bash
./installers/gui/install-gui.sh --uninstall
./installers/gui/install-gui.sh --uninstall --user
```

Uninstall removes only the binary, desktop entry and icon. It leaves
`~/.config/gp-tui/config.toml`, logs, the backend and the TUI untouched.

## Limitations

- **Source build only.** There is no prebuilt `gp-gui` release, Arch package or
  automatic updater yet. Rebuild and reinstall after pulling changes. GPUI is
  pinned to 0.3.0 and newer versions are not supported by this code.
- **Arch Linux, x86_64 and systemd** are the supported platform. Other Linux
  distributions are best-effort.
- **GPU and display server required.** GPUI renders through Vulkan and needs a
  Wayland or X11 session. It cannot start from a TTY or an SSH shell. A black
  window usually means a missing or broken Vulkan driver; see
  [`../../docs/gpui.md`](../../docs/gpui.md#troubleshooting).
- **Incomplete desktop app.** The TUI remains the complete interface. The
  desktop app has no tray icon, notifications or light theme yet; see
  [`../../docs/gpui-migration.md`](../../docs/gpui-migration.md).
- **No desktop integration beyond the entry.** The installer does not register
  a MIME handler, autostart entry, systemd user unit or package-manager
  integration.
- **Icon.** `gp-tui.svg` is an original geometric mark created for this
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
