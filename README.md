# gp-tui

An unofficial desktop app for GlobalProtect on Arch Linux, built with GPUI. It
manages the installed client; it is not a VPN implementation.

- Connect and disconnect using the official CLI or the free
  [`globalprotect-openconnect`](https://archlinux.org/packages/extra/x86_64/globalprotect-openconnect/)
  backend.
- Complete SSO/MFA in your browser; the app never stores passwords or session
  cookies.
- Home, Settings, Servers, Logs and Connection Details windows for connection
  status, saved profiles and client logs.

## Quick start: free backend

Arch Linux (or an Arch-based distribution), x86_64, systemd, a Wayland or X11
desktop session with Vulkan, and `sudo` access for the tunnel are required.
Install the backend and build dependencies, then build and install the desktop
app from source:

```bash
sudo pacman -S --needed globalprotect-openconnect gcc pkgconf fontconfig \
    wayland libxkbcommon libxcb libxkbcommon-x11 vulkan-icd-loader
git clone https://github.com/MD2SA/gp-arch.git
cd gp-arch
./installers/gui/install-gui.sh --user
~/.local/bin/gp-gui
```

`./installers/gui/install-gui.sh --user` installs the binary, desktop entry and
icon for your account under `~/.local`. Use `./installers/gui/install-gui.sh`
without `--user` for a system-wide install under `/usr/local` (it uses `sudo`
only for the final copy). See [`installers/gui/README.md`](installers/gui/README.md)
for uninstall and dependency details.

On first launch, enter your VPN portal, finish SSO/MFA in the browser, and enter
your sudo password when prompted. Settings › Connection edits the current
connection, Servers manages saved profiles, and Logs shows live engine events
and a one-shot `gpclient.log` tail.

To run a debug build from the repository root instead of installing:

```bash
cargo run -p gp-gui
```

## Optional: official GlobalProtect CLI

If your organisation provides the vendor tarball, the Arch-specific installer is
in [`installers/arch/`](installers/arch/). It does not redistribute vendor
binaries:

```bash
sudo ./installers/arch/gp_install_arch.sh ~/Downloads/PanGPLinux-*.tgz
./installers/gui/install-gui.sh --user
~/.local/bin/gp-gui
```

NetworkManager is optional. When installed, the script configures it to leave
GlobalProtect's `gpd0` tunnel interface alone. See
[`installers/arch/README.md`](installers/arch/README.md) for staging and
uninstall instructions.

## Current status

The desktop app is still being ported. Home, Settings › Connection, Servers,
Connection Details and Logs are usable. Tray integration, a light theme and
per-profile settings beyond Connection are not implemented yet. The former
terminal UI has been removed; features that are not exposed in the desktop app
are not available yet.

- Home shows live backend status, the active profile or No profile and a tunnel
  summary. While disconnected or idle it can edit the server address, switch
  mode (Portal or Gateway) and choose No profile or a saved profile; editing
  while a saved profile is active detaches to No profile without changing the
  saved profile. It can connect, disconnect, cancel browser sign-in, cancel
  Connecting startup and accept the sudo password.
- Settings › Connection edits the current connection (portal, user, gateway,
  mode, client OS and backend), saves it and reloads it. The other Settings
  categories are marked as planned.
- The Servers window lists, adds, renames, deletes and activates saved
  profiles; the last remaining profile is protected. Per-profile settings
  beyond Connection are not editable yet.
- Connection Details and a separate Logs window are available from Home.
  Logs include live engine events, copy/clear, pause/follow and a one-shot
  `gpclient.log` tail. Connected Home shows a compact Gateway/Server card with
  full tunnel details in Connection Details.

Settings › Connection writes the current connection (the active saved profile
or the ad-hoc No profile settings) to the shared config file at
`~/.config/gp-tui/config.toml`, and Settings › Reload re-reads it from disk.
Fresh configs start in No profile, so no saved profile is needed to connect.
Passwords and session cookies are never stored there.

GPUI is pinned to 0.3 in `crates/gp-gui/Cargo.toml`. There is no prebuilt
desktop binary or Arch package yet. See [`docs/gpui.md`](docs/gpui.md) for the
user guide and [`docs/gpui-migration.md`](docs/gpui-migration.md) for the
migration status.

## Safety and support

- Arch Linux, x86_64 and systemd are the supported platform. A graphical
  desktop session with a browser is required for SSO/MFA.
- The app does not change routes, DNS or tunnel interfaces itself.
- Closing the window or choosing Quit while connected or busy asks before
  exiting. If the sudo timestamp has expired, run `sudo gpclient disconnect`
  manually.
- This is an unofficial project, not endorsed by Palo Alto Networks.

See [`docs/TESTING.md`](docs/TESTING.md) for test commands and manual
validation.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo clippy -p gp-gui --all-targets -- -D warnings
cargo test -p gp-gui
cargo build -p gp-gui
bash installers/arch/tests/test_installer.sh
```

## License

MIT for this repository. The GlobalProtect client remains proprietary and is
provided under its own terms.
