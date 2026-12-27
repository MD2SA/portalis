# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security

- The tray icon, notifications and system theme detection no longer stop listening to D-Bus when a message carries an unknown header field (RUSTSEC-2026-0724). The accessibility and portal connections made by the GPUI toolkit are not fixed yet.

## [0.3.1] - 2026-12-26

### Added

- A privacy policy covering local data, network requests and removal steps.
- Links to the privacy policy and GitHub Issues and Security Advisories in Settings › About.

### Changed

- The `.rpm` package now recommends the Mesa Vulkan drivers on Fedora, RHEL, Rocky and openSUSE, so a normal install brings one.
- The release installer and the tarball installer warn when no Vulkan driver is installed and name the package to install.

## [0.3.0] - 2026-12-23

### Added

- In-app updates from Settings › About and the Home update notice. The app downloads the release asset for its install method, verifies it against `SHA256SUMS` and installs it with the system package manager or release installer.
- A list of known organisations when adding a server, so the address does not have to be typed.
- An Install button for the free `gpclient` backend on supported distributions when no backend is found.
- Full keyboard use in every window, with a visible focus ring, and labels, states and announcements for screen readers.
- Signed build provenance for release assets, which can be checked with `gh attestation verify`.
- A security policy and a bug report form.

### Changed

- Errors now show one short sentence and one suggested action. The technical output is under the details.
- Messages in Settings have a close button. All except errors also close on their own after a few seconds.

### Fixed

- The official GlobalProtect CLI now fails immediately when another Linux user or a stale session blocks it, lists the visible `PanGPA` owners, suggests switching to `gpclient` when installed, and no longer waits for browser sign-in to time out.
- The Update and close buttons of the update notice on Home no longer close the app.
- The last saved server can be deleted. Home then uses No profile.
- Buttons, fields and tabs are no longer cut off in a narrow Settings window.
- Certificate errors from `gpclient` 3.8 are recognised and explained.
- A frozen official client no longer blocks the app, and sign-in no longer hangs when a browser keeps its output open.
- Quitting during an update no longer interrupts the package installation.
- A settings file with invalid text is backed up before it is replaced.
- The tarball installer handles paths with spaces when uninstalling, and both installers clean up when interrupted.

### Security

- Updates are copied to a root-owned location and verified again there before they are installed, so the file cannot be swapped after the check.
- Updated `serde_json` to fix RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659.
- Passwords and login cookies are wiped from memory more reliably.
- A custom HIP script no longer runs as root through `sudo` or `doas` when the current user cannot be determined.
- Exported logs hide the sign-in callback link, and the `gpclient` log is private from the moment it is created.

## [0.2.0] - 2026-12-20

### Changed

- Home opens at `300x420` and is resizable. Its controls keep a fixed `268x400` layout anchored to the bottom center, so extra space stays above and to the sides.
- Compacted the Home controls, server address field, footer and modals.
- Restyled the round Home connect control with a single ring, a larger power icon and no blue dot.

### Fixed

- Quitting while a `gpauth` sign-in is active now stops the `gpauth` process.

## [0.1.1] - 2026-12-20

### Added

- Universal release installer `install.sh` that selects `.deb`, `.rpm`, Arch `.pkg.tar.zst` or the portable tarball and verifies the release `SHA256SUMS`.
- Universal installer `--uninstall` for package and system tarball installs, leaving user configuration and caches untouched.
- Arch Linux `.pkg.tar.zst` release artifact built in an Arch Linux container.
- Prepared AUR PKGBUILDs for `portalis` and `portalis-git`.
- Contributing guide, pull request template and documented branch workflow and repository rulesets.

### Changed

- Debian and RPM packages recommend `curl` and `gdbus` for release checks and reconnect after sleep.
- Reworked README, user guide and packaging, installation and testing documentation.

## [0.1.0] - 2026-12-19

First release of the GPUI desktop app.

### Added

- Replaced the terminal interface with a native GPUI desktop app.
- Home with live connection state, primary connect and disconnect action, editable server address, Portal and Gateway mode picker, saved profile picker and connection details.
- Settings window with General, Servers, Privileges & diagnostics and About sections.
- Per-server editing with Connection, Authentication, Host Profile (HIP) and SSL/TLS tabs.
- Tray icon with connection status, primary action, profile selection and quit.
- Desktop notifications for connected, dropped, error and session expiring events.
- Start at login with an XDG autostart entry and launch options for tray and connect on launch.
- System, Light and Dark theme selection, following the desktop color scheme.
- Passwordless connect through `pkexec` and `/usr/libexec/portalis/portalis-helper` with the `io.github.md2sa.portalis.helper` polkit action.
- Username and password sign-in for the `gpclient` backend.
- All `gpclient` options in the server UI, including HIP, client certificates, TLS, tunnel options, browser choice, sign-in method, extra arguments allowlist and gateway selection.
- Logs window with live backend log tailing, search, source and level filters, copy and secret-redacted export.
- Session recovery with auto-reconnect, reconnect on network change or resume and credential clearing.
- Built-in `gpclient` and official GlobalProtect CLI backend selection, with Auto preferring the official CLI.
- Daily check for a newer release on GitHub, shown on Home and About. It can be turned off in Settings › General.
- Install guide on Home when no GlobalProtect client is found, with steps for the detected distribution.
- Packages for glibc 2.34 and newer: Debian 12+, Ubuntu 22.04+, RHEL/Rocky 9+, Fedora, openSUSE and Arch.

### Changed

- Quit while connected stops the tunnel without blocking and closes the app immediately. Helper-owned tunnels receive stop and EOF on their control channel. Helper-less tunnels start a detached non-interactive disconnect command.
- Replaced the sudoers-based passwordless setup with the polkit-launched VPN helper.
- Hardened the helper with strict request validation, canonical path checks, an extra-arguments allowlist, a payload size limit and process lifecycle controls.
- The helper now uses a verified run directory, stages certificates and keys in private root files, resets inherited signals and always passes a trusted vpnc-script.
- Split the code into `portalis-core`, `portalis-helper` and `portalis-gui` crates. See `docs/ARCHITECTURE.md`.
- Retired `portalis-privilege-setup enable`. The script now only removes old sudoers rules.
- Updated package dependencies to recommend polkit and `pkexec` for passwordless connect, with `sudo` and `doas` kept as fallback.
- Network loss and return are detected by watching physical network interfaces, so the tunnel restarts after Wi-Fi drops or the network changes. This works without NetworkManager. IPv6 privacy address rotation is ignored.

### Removed

- Removed the terminal user interface, the old Arch TUI installer and the retired sudoers rule creation.

### Fixed

- Closing the window keeps the app running in the tray when keep in tray is on.
- The tray Quit item no longer shows an icon.
- Disconnect no longer hangs when the tunnel cannot confirm.
