# Portalis

An unofficial GlobalProtect VPN desktop app for Linux, built with GPUI. It
drives an installed client and is not a VPN implementation. Portalis is not
affiliated with or endorsed by Palo Alto Networks.

![Portalis Home](docs/images/home.png)

## Features

- **Native desktop app**: Home, Settings and a separate Logs window.
- **Home**: connect and disconnect, edit the server address, switch between
  Portal and Gateway mode, and pick a saved profile or No profile.
- **Settings**: per-server editing with Connection, Authentication, Host Profile
  (HIP) and SSL/TLS tabs, plus General desktop preferences, Privileges &
  diagnostics and About.
- **Tray and desktop integration**: tray icon, desktop notifications, start at
  login, System/Light/Dark theme and launch options.
- **Backends**: the free
  [`globalprotect-openconnect`](https://github.com/yuezk/GlobalProtect-openconnect)
  backend (`gpclient` and `gpauth`) or the official GlobalProtect CLI. Auto
  prefers the official CLI when both are installed.
- **Sign-in**: browser SSO, or username and password for the `gpclient`
  backend. Passwords and session cookies are never stored in the config.
- **Passwordless connect**: packaged installs use a polkit helper instead of a
  sudoers rule.
- **Logs**: live backend logs, search and filters, copy and export with secrets
  redacted.
- **Session recovery**: optional auto-reconnect and reconnect on network change
  or resume, plus credential clearing.

## Supported systems

Any glibc-based x86_64 Linux with a Wayland or X11 desktop session and a working
Vulkan driver. glibc 2.34 or newer is required. musl distributions such as
Alpine are not supported. See [`docs/TESTING.md`](docs/TESTING.md) for the
tested distributions and versions and the full results.

Tested on 2026-12-19:

- Debian 12, 13 and testing
- Ubuntu 22.04, 24.04 and 26.04
- Linux Mint 22
- Fedora 44 and 45
- openSUSE Tumbleweed and Leap 16
- Rocky Linux 9 and 10
- Arch Linux and Void Linux (glibc) using the tarball

## Install

Download a package from [GitHub Releases](https://github.com/MD2SA/portalis/releases):

| Distribution | Package |
|---|---|
| Debian, Ubuntu, Mint | `.deb` |
| Fedora, RHEL, Rocky | `.rpm` |
| openSUSE | `.rpm` |
| Arch, Manjaro, EndeavourOS | AUR `portalis` or `portalis-git` |
| Other glibc distributions | portable tarball with `install.sh` |

Then install one backend. For the free backend, install
`globalprotect-openconnect`, which provides `gpclient` and `gpauth`. Use your
distribution package, the AUR, or the
[upstream releases](https://github.com/yuezk/GlobalProtect-openconnect/releases).
For the official backend, install the GlobalProtect CLI from your
organisation's vendor package. Confirm the tools are on `PATH`:

```bash
command -v gpclient gpauth globalprotect
```

See [`docs/INSTALL.md`](docs/INSTALL.md) for per-distribution commands,
including building from source.

## First connection

1. Open Portalis and enter your portal address in Home. You can also add a
   saved server in Settings > Servers.
2. Choose a saved profile if you use one, and pick Portal or Gateway mode.
3. Press **Connect** and finish sign-in in your browser. With the `gpclient`
   backend you can also choose username and password sign-in in the server's
   Authentication tab.

## Passwordless connect

Packaged installs and the tarball system install include
`/usr/libexec/portalis/portalis-helper`, launched through `pkexec`. The polkit
action `io.github.md2sa.portalis.helper` has `allow_active=yes`, so a signed-in
local desktop session connects without a password.

Without polkit or `pkexec`, or outside an active local session such as SSH,
Portalis falls back to `sudo` or `doas` and asks for a password. The old
sudoers rule setup is retired. `portalis-privilege-setup` only removes rules
left by previous versions. You can check the current status in Settings >
Privileges & diagnostics. It shows **Enabled through the Portalis helper** when
passwordless connect is active.

## Documentation

- [`docs/INSTALL.md`](docs/INSTALL.md): install and uninstall per distribution.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): crate layout, connect flow and helper security model.
- [`docs/TROUBLESHOOTING.md`](docs/TROUBLESHOOTING.md): common problems and logs.
- [`docs/PACKAGING.md`](docs/PACKAGING.md): release artifacts and packaging.
- [`docs/gpui.md`](docs/gpui.md): app guide and development notes.

## License

MIT. The GlobalProtect client remains proprietary and is provided under its
own terms.
