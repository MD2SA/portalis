# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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

### Changed

- Replaced the sudoers-based passwordless setup with the polkit-launched VPN helper.
- Hardened the helper with strict request validation, canonical path checks, an extra-arguments allowlist, a payload size limit and process lifecycle controls.
- Retired `portalis-privilege-setup enable`. The script now only removes old sudoers rules.
- Updated package dependencies to recommend polkit and `pkexec` for passwordless connect, with `sudo` and `doas` kept as fallback.

### Removed

- Removed the terminal user interface, the old Arch TUI installer and the retired sudoers rule creation.
