# gp-tui

An unofficial terminal UI for GlobalProtect on Arch Linux. It manages the
installed client; it is not a VPN implementation.

- Connect and disconnect using the official CLI or the free
  [`globalprotect-openconnect`](https://archlinux.org/packages/extra/x86_64/globalprotect-openconnect/)
  backend.
- Complete SSO/MFA in your browser; the TUI never stores passwords or session
  cookies.
- A centered Home card with connection status, a Server settings window, and
  Servers/Logs tabs with saved servers and client logs. Press `a` for About.

## Quick start: free backend

Requires Arch Linux (or an Arch-based distribution), x86_64, systemd, a desktop
browser, `/dev/net/tun` and `sudo` access for the tunnel. Install the backend
and prebuilt TUI:

```bash
sudo pacman -S --needed globalprotect-openconnect
mkdir -p ~/.local/bin
curl -fsSL https://github.com/MD2SA/gp-arch/releases/latest/download/gp-tui-x86_64-linux.tar.gz |
    tar -xz -C ~/.local/bin
~/.local/bin/gp-tui
```

`~/.local/bin` installs only for your account and usually needs no `sudo`. To
make `gp-tui` available to all users instead, install the extracted binary to
`/usr/local/bin`:

```bash
sudo install -Dm755 ~/.local/bin/gp-tui /usr/local/bin/gp-tui
gp-tui
```

On first launch, enter your VPN portal. Press `c` (or `Space`), finish SSO/MFA in
the browser, and enter your sudo password in the TUI prompt. Press `d` (or
`Space`) to disconnect. Saved connections live on the Servers tab (`2`); press
`e` there to edit one.

To build from source instead of downloading the binary:

```bash
sudo pacman -S --needed git rust globalprotect-openconnect
git clone https://github.com/MD2SA/gp-arch.git
cd gp-arch
./install.sh
~/.local/bin/gp-tui
```

Use `sudo ./install.sh --system` to install to `/usr/local/bin` instead.

## Optional: official GlobalProtect CLI

If your organisation provides the vendor tarball, the Arch-specific installer is
in [`installers/arch/`](installers/arch/). It does not redistribute vendor
binaries:

```bash
sudo ./installers/arch/gp_install_arch.sh ~/Downloads/PanGPLinux-*.tgz
./install.sh
~/.local/bin/gp-tui
```

NetworkManager is optional. When installed, the script configures it to leave
GlobalProtect's `gpd0` tunnel interface alone. See
[`installers/arch/README.md`](installers/arch/README.md) for staging and
uninstall instructions.

## Optional: desktop app (GPUI)

A native GPUI desktop frontend lives in `crates/gp-gui`. It is optional and
still being ported, so the TUI remains the complete interface. It uses the same
backends and the same `~/.config/gp-tui/config.toml` as the TUI.

On Arch, install the build and runtime dependencies:

```bash
sudo pacman -S --needed gcc pkgconf fontconfig wayland libxkbcommon libxcb \
    libxkbcommon-x11 vulkan-icd-loader
```

A working Wayland or X11 desktop session and a Rust toolchain are also
required. From the repository root:

```bash
cargo run -p gp-gui
```

To build a release binary and install the app menu entry and icon:

```bash
./installers/gui/install-gui.sh          # /usr/local
./installers/gui/install-gui.sh --user   # ~/.local
```

See [`installers/gui/README.md`](installers/gui/README.md) for uninstall and
dependency details.

Settings › Connection writes the current connection (the active saved profile
or the ad-hoc No profile settings) to the shared config file, and Settings ›
Reload re-reads it from disk. The TUI reads the same file at launch. Fresh
configs start in No profile, so no saved profile is needed to connect.
Passwords and session cookies are never stored there.

Current status:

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
  beyond Connection still live in the TUI.
- Connection Details and a separate Logs window are available from Home.
  Logs include live engine events, copy/clear, pause/follow and a one-shot
  `gpclient.log` tail. Connected Home shows a compact Gateway/Server card with
  full tunnel details in Connection Details. Tray integration and a light theme
  are not implemented yet.

GPUI is pinned to 0.3 in `crates/gp-gui/Cargo.toml`. There is no prebuilt
desktop binary or Arch package yet. See [`docs/gpui.md`](docs/gpui.md) for the
user guide and [`docs/gpui-migration.md`](docs/gpui-migration.md) for the
migration status.

## Safety and support

- Arch Linux, x86_64 and systemd are the supported platform. A graphical browser
  session is required for SSO/MFA.
- The TUI does not change routes, DNS or tunnel interfaces itself.
- For the free backend, closing the terminal triggers a best-effort disconnect.
  If the sudo timestamp has expired, run `sudo gpclient disconnect` manually.
- This is an unofficial project, not endorsed by Palo Alto Networks.

See [`docs/tui.md`](docs/tui.md) for configuration and the keymap,
[`docs/screens.md`](docs/screens.md) for every screen and dialog, and
[`docs/TESTING.md`](docs/TESTING.md) for test commands and manual validation.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
bash installers/arch/tests/test_installer.sh
```

## License

MIT for this repository. The GlobalProtect client remains proprietary and is
provided under its own terms.
