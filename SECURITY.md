# Security policy

## Supported versions

Only the latest release receives security fixes. Older releases are not
supported.

## Reporting a vulnerability

Do not report security vulnerabilities in public issues.

Report them privately through GitHub. Open the Security tab of the repository
and press **Report a vulnerability**. You can also open
<https://github.com/MD2SA/portalis/security/advisories/new> directly.

Please include:

- the Portalis version from **Settings › About**
- your distribution and desktop
- the backend you use and its version
- what you found and how to reproduce it
- the impact you expect
- relevant logs exported from the app, with secrets redacted

Never send passwords, cookies or real VPN credentials. Logs exported from the
app redact secrets, but check them before you send them.

This project is maintained by volunteers, so no response time is promised.

## Scope

In scope:

- the root helper `portalis-helper` and its polkit setup
- the in-app updater
- the installers and packaging scripts
- secret handling, redaction and logs

Out of scope:

- bugs in `gpclient`, `openconnect` or the official GlobalProtect client. Report
  those to the upstream project.

## Known limits

These are known. Reports that go beyond them are welcome.

- Any program running as your user in an active local session can start or stop
  the VPN through the helper without a password. See
  [what passwordless connect allows](docs/gpui.md#what-passwordless-connect-allows).
- The installer and the in-app updater check `SHA256SUMS`, which comes from the
  same GitHub release as the packages. This finds damaged downloads, but not a
  release replaced by someone who controls the GitHub account.

General bugs and support questions belong in the public issue tracker.
