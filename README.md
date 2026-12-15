# Portalis

An unofficial GlobalProtect desktop app for Linux, built with GPUI. It manages
an installed client; it is not a VPN implementation.

- Connect and disconnect using the official CLI or the free
  [`globalprotect-openconnect`](https://github.com/yuezk/GlobalProtect-openconnect)
  backend (`gpclient` + `gpauth`).
- Complete SSO/MFA in your browser; the app never stores passwords or session
  cookies.
- Home, Settings, Servers, Logs and Connection Details windows for connection
  status, saved profiles and client logs.
- The shared core includes a Linux platform layer for procfs process checks,
  `getifaddrs` tunnel probing, native signals, bounded command timeouts,
  `sudo`/`doas`, service manager detection, tool discovery and lock-file
  candidates without assuming a particular distribution.

## Requirements

- Linux on x86_64, with a Wayland or X11 desktop session and a working Vulkan
  driver.
- A recent stable Rust toolchain to build from source.
- A desktop browser for SSO/MFA.
- One supported backend:
  - the free `globalprotect-openconnect` package or upstream build, providing
    `gpclient` and `gpauth`, or
  - the official GlobalProtect CLI from your organisation's vendor tarball,
    providing `globalprotect`.
- For the free backend, `sudo` or `doas`. `doas` must be configured for
  noninteractive use because the app cannot validate a `doas` password.

The installer does not require systemd. The platform layer probes systemd,
OpenRC and runit at runtime; service management is best-effort where the
backend supports it.

### Build and GPUI dependencies

Install a recent stable Rust toolchain (`rustup` if your distribution package
is older) and the GPUI build/runtime libraries. Package names vary:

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
runtime test (see [`docs/PORTABILITY.md`](docs/PORTABILITY.md)); the installer needs
`bash`, which Alpine does not ship by default.

Install the Vulkan driver for your GPU separately (for example Mesa's
`vulkan-radeon`/`vulkan-intel` on Arch, `mesa-vulkan-drivers` on Debian/Ubuntu
and Fedora, or the appropriate NVIDIA driver). `vulkaninfo` from `vulkan-tools`
helps verify the runtime.

The tray icon, notifications and theme following use the session D-Bus through
pure-Rust `zbus`, so they add no system library. They need a StatusNotifier
host (KDE, waybar, GNOME AppIndicator extension) and a notification daemon at
runtime; without a tray host, closing the window quits the app.

### Backend

Install one backend before connecting:

- **Free backend:** install `globalprotect-openconnect` from your distribution
  repositories, your distribution's user repository/PPA/COPR where available,
  or the upstream project. It is not packaged everywhere; building it from
  source is supported upstream. Confirm both `gpclient` and `gpauth` are on
  `PATH`.
- **Official backend:** on Debian/Ubuntu and Fedora/openSUSE, install the
  vendor-provided `.deb` or `.rpm` from the GlobalProtect tarball with your
  package manager, or use the vendor installer. On Arch Linux, the optional
  Arch helper in [`installers/arch/`](installers/arch/) installs the vendor CLI
  and its units from the tarball. Confirm `globalprotect` is on `PATH`.

## Install the desktop app

From this checkout:

```bash
./installers/gui/install-gui.sh --user
~/.local/bin/portalis
```

Use `./installers/gui/install-gui.sh` without `--user` for a system-wide
install under `/usr/local`. The build runs as your user; the final copy uses
`sudo` or `doas` only when needed. Set `SUDO=/path/to/sudo` or
`DOAS=/path/to/doas` to select a helper explicitly. See
[`installers/gui/README.md`](installers/gui/README.md) for uninstall and
dependency details.

On first launch, enter your VPN portal, finish SSO/MFA in the browser, and enter
your sudo password when prompted. Settings › Connection edits the current
connection, Servers manages saved profiles, and Logs shows live engine events
and a one-shot `gpclient.log` tail.

To run a debug build from the repository root instead of installing:

```bash
cargo run -p portalis
```

## Optional: official GlobalProtect CLI

If your organisation provides the vendor tarball, install the vendor `.deb` or
`.rpm` with your distribution's package manager, or use the vendor installer.
On Arch Linux only, the optional helper in [`installers/arch/`](installers/arch/)
installs the CLI and systemd units from the tarball:

```bash
sudo ./installers/arch/gp_install_arch.sh ~/Downloads/PanGPLinux-*.tgz
./installers/gui/install-gui.sh --user
~/.local/bin/portalis
```

On Arch, NetworkManager is optional. When installed, that Arch helper can
configure NetworkManager to leave GlobalProtect's `gpd0` tunnel interface
alone. See [`installers/arch/README.md`](installers/arch/README.md) for staging
and uninstall instructions.

## Linux platform layer

The shared core includes a Linux platform foundation under `src/platform/**`:

- native `/proc` process inspection, `getifaddrs` tunnel probing, `libc` signals
  and Rust-enforced command deadlines;
- `sudo`/`doas` privilege adapters, with `doas` limited to noninteractive use;
- systemd, OpenRC and runit service adapters, with systemd `gpa.service` and
  `gpd.service` support and best-effort `gpd` support on OpenRC/runit;
- tool discovery with absolute-path overrides and common directory fallbacks;
- gpclient lock candidates `/run/gpclient.lock` and `/var/run/gpclient.lock`,
  plus `PORTALIS_GPCLIENT_LOCK`;
- a cached capability report used by diagnostics and error reports.

Backend/client/connection now use the platform layer (`src/backend/**` adapter
abstraction with official/gpclient/fake backends, `src/client.rs` compatibility
facade, and process control wired through platform inspectors/signals). Engine
still consumes the `client` facade (not a direct `Arc<dyn VpnBackend>` yet);
see [`docs/gpui.md`](docs/gpui.md#linux-platform-layer) for overrides and
current limitations.

## Current status

The desktop app is still being ported. Home, Settings › Connection, Servers,
Connection Details and Logs are usable. Tray integration, a light theme and
per-profile settings beyond Connection are not implemented yet. The former
terminal UI has been removed; features that are not exposed in the desktop app
are not available yet.

- Home shows live backend status, the active profile or No profile and a tunnel
  summary. The status orb and main button share the same primary action, and
  failures appear as a floating notification with contextual **Copy error**.
  While disconnected or idle it can edit the server address, switch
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
`~/.config/portalis/config.toml`, and Settings › Reload re-reads it from disk.
Fresh configs start in No profile, so no saved profile is needed to connect.
Passwords and session cookies are never stored there.

GPUI is pinned to 0.3 in `crates/gp-gui/Cargo.toml`. There is no prebuilt
desktop binary or distribution package yet. See [`docs/gpui.md`](docs/gpui.md)
for the user guide and [`docs/gpui-migration.md`](docs/gpui-migration.md) for
the migration status.

## Safety and support

- Linux on x86_64 is the current target. A graphical desktop session with a
  browser is required for SSO/MFA. A particular init system is not required by
  the installer; service integration is detected at runtime.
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
cargo clippy -p portalis --all-targets -- -D warnings
cargo test -p portalis
cargo build -p portalis
bash -n installers/gui/install-gui.sh
bash installers/arch/tests/test_installer.sh
```

The root `cargo test` covers the shared core, including the Linux platform
unit tests and fake-adapter paths. The Arch installer suite is optional and
Arch-specific.

## License

MIT for this repository. The GlobalProtect client remains proprietary and is
provided under its own terms.
