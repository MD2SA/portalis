<p align="center">
  <img src="packaging/icons/hicolor/128x128/apps/portalis.png" width="96" height="96" alt="Portalis icon">
</p>

<h1 align="center">Portalis</h1>

<p align="center">
  A native GlobalProtect VPN app for the Linux desktop.
</p>

<p align="center">
  <a href="https://github.com/MD2SA/portalis/releases/latest"><img src="https://img.shields.io/github/v/release/MD2SA/portalis?label=release&color=3b82f6" alt="Latest release"></a>
  <a href="https://md2sa.github.io/portalis/"><img src="https://img.shields.io/badge/website-md2sa.github.io%2Fportalis-2563eb" alt="Website"></a>
  <a href="https://github.com/MD2SA/portalis/actions/workflows/ci.yml"><img src="https://github.com/MD2SA/portalis/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20x86__64-444" alt="Linux x86_64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-22c55e" alt="MIT license"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.png">
    <img src="docs/images/hero-light.png" width="820" alt="Portalis Home and Settings windows">
  </picture>
</p>

Portalis gives GlobalProtect a clean desktop app on Linux. Connect with one
click, sign in through your browser, and keep the VPN in your tray. It drives a
GlobalProtect client you already have and is not a VPN implementation itself.

> [!NOTE]
> Portalis is an unofficial project. It is not affiliated with or endorsed by
> Palo Alto Networks.

## Highlights

- **One-click connect.** Enter your portal, press Connect and finish sign-in in
  the browser. Username and password sign-in is also supported.
- **No password prompts.** Packaged installs connect through a small polkit
  helper, so a signed-in desktop session needs no `sudo` password. See
  [what this allows](docs/gpui.md#what-passwordless-connect-allows).
- **Saved servers.** Keep several portals and gateways with their own
  connection, sign-in, HIP and TLS settings.
- **Stays connected.** Reconnects after Wi-Fi drops, network changes and resume
  from sleep.
- **Lives in your tray.** Tray menu, desktop notifications, start at login, and
  light or dark theme.
- **Readable logs.** Live backend logs with search and filters. Copy and export
  redact secrets.
- **Two backends.** Works with the free
  [`globalprotect-openconnect`](https://github.com/yuezk/GlobalProtect-openconnect)
  tools or the official GlobalProtect CLI.

## Install

Portalis needs x86_64 Linux with glibc 2.34 or newer, a Vulkan driver and one
GlobalProtect backend. Packages pull in everything else. The
[full list](docs/INSTALL.md#requirements) covers optional tools such as polkit
for passwordless connect.

**1. Install Portalis** from the
[latest release](https://github.com/MD2SA/portalis/releases/latest):

```bash
curl -fsSL https://github.com/MD2SA/portalis/releases/latest/download/install.sh | sudo bash
```

The installer detects Debian, Ubuntu and Mint (`apt-get`), Fedora, RHEL and
Rocky (`dnf`), openSUSE (`zypper`), Arch (`pacman`) and other glibc
distributions, verifies the release checksum and installs the matching `.deb`,
`.rpm`, `.pkg.tar.zst` or portable tarball. Download `install.sh` and read it
first if you prefer not to run it directly.

<details>
<summary>Manual package install</summary>

| Distribution | Command |
|---|---|
| Debian, Ubuntu, Mint | `sudo apt install ./portalis_*_amd64.deb` |
| Fedora, RHEL, Rocky | `sudo dnf install ./portalis-*.x86_64.rpm` |
| openSUSE | `sudo zypper install ./portalis-*.x86_64.rpm` |
| Arch, Manjaro, EndeavourOS | `sudo pacman -U portalis-*.pkg.tar.zst` |
| Any other glibc distribution | extract the tarball and run `sudo ./install.sh` |

</details>

AUR PKGBUILDs are prepared in [`packaging/aur/`](packaging/aur/), but the AUR
packages are on hold because the AUR does not accept new maintainers. Use the
release `.pkg.tar.zst`, the local PKGBUILD or the installer until then.

To uninstall later:

```bash
curl -fsSL https://github.com/MD2SA/portalis/releases/latest/download/install.sh | sudo bash -s -- --uninstall
```

This removes the package through the system package manager and leaves
`~/.config/portalis` and `~/.cache/portalis` untouched.

**2. Install a backend.** Most people use the free one. On Ubuntu, Mint, Fedora,
Arch and similar systems, open Portalis and press **Install**. Or use the
terminal:

```bash
# Ubuntu (PPA)
sudo add-apt-repository ppa:yuezk/globalprotect-openconnect
sudo apt update
sudo apt install globalprotect-openconnect

# Arch and Manjaro (Extra repository)
sudo pacman -S globalprotect-openconnect

# Fedora (COPR)
sudo dnf copr enable yuezk/globalprotect-openconnect
sudo dnf install globalprotect-openconnect
```

Other distributions can use the packages on the
[upstream releases page](https://github.com/yuezk/GlobalProtect-openconnect/releases).
If your organisation gives you the official GlobalProtect CLI, Portalis uses
that instead.

The [install guide](docs/INSTALL.md) has full steps for every distribution,
uninstalling and building from source.

## Getting started

1. Open **Portalis** from your app menu.
2. Type your portal address, for example `vpn.example.edu`, and pick **Portal**
   or **Gateway**.
3. Press **Connect** and finish sign-in in the browser window that opens.

Save the server in **Settings › Servers** to keep it for next time.

## Supported systems

Any x86_64 Linux with glibc 2.34 or newer, a Wayland or X11 desktop and a
working Vulkan driver. CI installs and launches Portalis in clean containers of
these distributions:

| Family | Tested versions |
|---|---|
| Debian | 12, 13, testing |
| Ubuntu | 22.04, 24.04, 26.04 |
| Linux Mint | 22, through its Ubuntu 24.04 base |
| Fedora | 44, 45 |
| openSUSE | Leap 16, Tumbleweed |
| Rocky Linux | 9, 10 |
| Arch Linux, Void Linux | tarball |

musl distributions such as Alpine are not supported. Full results are in
[TESTING.md](docs/TESTING.md).

## How it works

```mermaid
flowchart LR
    app["Portalis app<br/>(your user)"] -- pkexec --> helper["portalis-helper<br/>(root, validated)"]
    helper --> gpclient["gpclient"]
    app --> gpauth["gpauth<br/>(browser sign-in)"]
    gpclient --> vpn(("VPN tunnel"))
```

The app runs as your user and never as root. To start the tunnel it asks the
small `portalis-helper` program through polkit. The helper checks every
request, starts `gpclient`, and stops it when the app quits. Without polkit,
Portalis falls back to `sudo` or `doas` and asks for your password. See
[ARCHITECTURE.md](docs/ARCHITECTURE.md) for the security model.

## Documentation

| Guide | What it covers |
|---|---|
| [Install](docs/INSTALL.md) | Per-distribution install, uninstall and backends |
| [User guide](docs/gpui.md) | Every window and setting, configuration file and overrides |
| [Privacy](PRIVACY.md) | What Portalis stores locally, what it sends to GitHub and how to remove it |
| [Troubleshooting](docs/TROUBLESHOOTING.md) | Common problems, logs and bug reports |
| [Architecture](docs/ARCHITECTURE.md) | Crates, connect flow and helper security model |
| [Testing](docs/TESTING.md) | Test layers, install matrix and manual checks |
| [Packaging](docs/PACKAGING.md) | Release artifacts and distribution packages |

## Building from source

```bash
git clone https://github.com/MD2SA/portalis.git
cd portalis
cargo build --release -p portalis
```

You need a recent stable Rust toolchain and the GPUI system libraries listed in
the [user guide](docs/gpui.md#requirements).

## Contributing

Contributions are welcome. Branch from `develop` and open pull requests against
it. [CONTRIBUTING.md](CONTRIBUTING.md) explains the checks, the review and the
project conventions.

Report security issues privately as described in [SECURITY.md](SECURITY.md).

## License

Portalis is released under the [MIT license](LICENSE). GlobalProtect is a
trademark of Palo Alto Networks. The official client is proprietary, is not
included in this repository and is provided under its own terms.
