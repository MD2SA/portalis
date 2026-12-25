# Privacy policy

Portalis is an unofficial GlobalProtect desktop client for Linux. It runs on
your computer and has no Portalis servers. This policy explains what Portalis
keeps on your computer, what it sends over the network and how to remove it.

Last updated: 25 December 2026.

## Summary

- Portalis has no accounts, telemetry, analytics or crash reporting.
- The project receives no data from the app unless you send it yourself in a
  GitHub issue or security report.
- Portalis stores server addresses, optional user names, settings and logs on
  your computer. It does not store passwords or session cookies in its config.
- The app contacts GitHub to check for updates once a day when that setting is
  on. It contacts your organisation's GlobalProtect portal through the backend
  you installed.

## Data kept on your computer

- `~/.config/portalis/config.toml` stores saved server names, portal addresses,
  optional user names, gateway addresses and connection options. New configs
  are created with mode `0600`. Passwords, session cookies, client certificates
  and private keys are not copied into this file.
- `~/.config/portalis/gui.toml` stores desktop preferences such as theme,
  notifications, tray behaviour, start at login and update-check state.
- `~/.cache/portalis` holds backend logs used by the Logs window and error
  details. Logs can include portal host names, gateway addresses, user names and
  connection failures. Copy and export redact cookies, passwords, tokens and
  similar secrets. Review any copied or exported text before sharing it.
- `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` are respected. The paths above show the
  defaults when those variables are not set.
- The VPN backend keeps its own sign-in data outside Portalis. With `gpclient`
  and `gpauth` this is `~/.local/share/com.yuezk.gpauth` (embedded-browser
  cookies and site data), `~/.cache/com.yuezk.gpauth` and
  `~/.config/gpclient/cookie.json` (remembered portal cookie). The official
  GlobalProtect CLI keeps its own files, including logs under
  `~/.GlobalProtect`.
- A system install also places the root helper and polkit policy under
  `/usr/libexec/portalis` and `/usr/share/polkit-1/actions`. These files hold no
  personal data.

## Network requests

- **VPN connection.** Portalis runs the backend you installed. That backend
  connects to the portal and gateways saved in your server and sends the
  sign-in, HIP and connection data the server asks for. VPN traffic goes
  through that tunnel. Portalis does not operate a server and does not receive
  that traffic.
- **Update checks.** When **Check for updates** is on, the app requests
  `https://api.github.com/repos/MD2SA/portalis/releases/latest` once a day
  through `curl`. The request includes your IP address and the User-Agent
  `portalis/<version>`. GitHub handles it under the
  [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
  Turn update checks off in **Settings › General**.
- **Updates.** When you install an update from the app, it downloads release
  files from `https://github.com/MD2SA/portalis/releases` and verifies their
  checksum. A system package install may also contact your distribution's
  package mirror.
- **Backend install.** The **Install** button runs your system package manager,
  which contacts your distribution's repositories.
- **Links.** Links in the app open in your default browser. Your browser
  handles those requests.

Portalis does not use analytics, advertising or any other network service.

## Reporting bugs and security issues

Bug reports are public on
[GitHub Issues](https://github.com/MD2SA/portalis/issues). Do not include
passwords, cookies, tokens, private keys or private portal details. Logs
exported from Portalis redact secrets but keep host names and user names.

Report security vulnerabilities privately as described in
[SECURITY.md](SECURITY.md). Do not open a public issue for them.

## Removing your data

- **Clear credentials** in **Settings › General** deletes the `gpauth` and
  `gpclient` caches listed above. It does not sign you out of your browser's
  SSO session.
- Remove `~/.config/portalis` and `~/.cache/portalis` to delete Portalis
  settings and logs. Uninstalling leaves both directories in place.
- Remove the backend's own data if you no longer use it. Uninstalling Portalis
  does not remove the backend or its files.

## Changes

This policy ships with the source code at
[PRIVACY.md](https://github.com/MD2SA/portalis/blob/develop/PRIVACY.md).
Changes are visible in the repository history.
