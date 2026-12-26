# Troubleshooting

Answers to the most common problems. If yours is not here, see
[How do I report a bug?](#how-do-i-report-a-bug).

## Why does Portalis ask for a password every time?

Passwordless connect requires `pkexec` and polkit, a system install, and an
active local desktop session. Install polkit if it is missing. On Debian and
Ubuntu the package is `pkexec` on recent releases and `policykit-1` on older
releases. On Fedora, RHEL, Rocky, openSUSE and Arch the package is `polkit`.

Open **Settings › Privileges & diagnostics**. The **Connect without a password**
row should show **Enabled through the Portalis helper**. If it does not, install
Portalis from a package or use the tarball system install. A `--user` or
`--prefix` tarball install skips the helper and policy because polkit needs
system paths.

Polkit only allows the helper without a password in an active local session.
An SSH session, a remote session or an inactive session counts as inactive and
asks for authorization. Connect from the local desktop session instead.

If the helper is unavailable, Portalis falls back to `sudo` or `doas` and asks
for the password. Check that `PORTALIS_PRIVILEGE` is not set to `sudo`, `doas` or
`none`, since those values disable the helper.

## Why do I see "Authorization was not granted"?

`pkexec` exited with code 126 or 127, so the polkit dialog was closed, cancelled
or not authorized before authorization completed. Portalis shows
**Authorization was not granted. Connect again and approve the prompt.** Press
**Details** or open the Logs window to see the original `Polkit authorization
was dismissed` or `Polkit did not authorize the Portalis helper` text.

If the dialog appears even in a local desktop session, check that these files
exist:

- `/usr/libexec/portalis/portalis-helper`
- `/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy`

Reinstall the Portalis package or run the tarball system install again if they
are missing. If the system is reached over SSH or another inactive session,
polkit asks for an administrator password instead of allowing the action
directly.

## The browser does not open for SSO

The free backend uses `gpauth` to open the browser. Open the affected server in
**Settings › Servers**, then the **Authentication** tab, and check the
**Browser** setting. Try **System default**, **Chrome** or **Firefox** instead
of **Automatic**. If no browser is installed, choose **Built-in window**.

Make sure the app runs inside your graphical desktop session with a working
default browser. Check that a browser is installed and that the desktop knows
it:

```bash
xdg-settings get default-web-browser
```

If you launch Portalis from a terminal in an SSH session, the browser cannot
open on the remote desktop. Run Portalis from the local desktop instead. For
the official GlobalProtect CLI, follow your organisation's instructions for
browser sign-in.

If the official CLI fails with "GlobalProtect connection is already
established" before the browser opens, the GlobalProtect service `PanGPA` is
running for another Linux user or a stale root session. The official client
allows only the first signed-in user to connect. Portalis shows **The VPN
client is already in use on this computer, maybe by another user.** Check which
user owns the process with:

```bash
ps -ef | grep PanGPA
```

If `globalprotect-openconnect` is installed, Portalis offers **Switch to
gpclient**. That changes the connection's backend preference to `gpclient` in
**Settings › Servers**. It does not connect for you, so press Connect when you
are ready.

Without `globalprotect-openconnect`, Portalis adds **Ask other users to sign out,
or restart the computer** and asks you to connect again. Portalis cannot stop
another user's GlobalProtect session. Press **Details** on the notice, or open
the Logs window, to see the visible `PanGPA` owners, process IDs and the
official CLI output.

## Portalis connects and then drops

Some gateways require a Host Information Profile (HIP) report before they keep
a tunnel up. HIP is a device posture report that the gateway can request to
check the operating system and security software. It is separate from your VPN
sign-in.

Open **Settings › Servers**, select the server and open **Host Profile (HIP)**.
Turn on **Send HIP report**. If your organisation provides a custom HIP script,
enter its path in **HIP script**. The script runs as your normal user, not as
root.

If the gateway still drops the connection, open the Logs window and check the
last lines. The gateway may reject the HIP report, require client-side checks,
or reject the client operating system. The **Client OS** setting is on the
server's **Connection** tab.

## I see a certificate error

Do not use **Ignore TLS errors** as a permanent fix. That option accepts invalid
or untrusted server certificates. Anyone on the network path can then pretend
to be the server and capture your sign-in.

Instead, add your organisation's certificate authority to the system trust
store. The `gpclient` backend verifies server certificates against the system
store. On Debian and Ubuntu, copy the CA file to
`/usr/local/share/ca-certificates/` and run `sudo update-ca-certificates`. On
Fedora, RHEL and Rocky, copy it to `/etc/pki/ca-trust/source/anchors/` and run
`sudo update-ca-trust`. On Arch and openSUSE, use
`sudo trust anchor --store /path/to/ca.crt`.

Use **Ignore TLS errors** under the server's **SSL/TLS** tab only briefly to
diagnose a server you trust, then turn it off again. A separate client
certificate is configured under **Authentication**, not under **SSL/TLS**.

## Portalis rejects my VPNC script

The VPNC script sets routes and DNS, and `gpclient` runs it as root. Portalis
accepts a system `vpnc-script` or a script in `/etc/vpnc/`. Place a custom
script there and make it executable:

```bash
sudo install -d -m 755 /etc/vpnc
sudo install -o root -g root -m 755 ./my-vpnc-script /etc/vpnc/my-vpnc-script
```

The script must be owned by root and must not be writable by group or other
users. Its parent directories must also be owned by root and not writable by
group or other users. Do not point the setting at a file in your home
directory. Leave **VPNC script** empty to use the backend default.

## The window is blank or Portalis crashes at start

GPUI renders through Vulkan. A missing or broken Vulkan driver usually causes a
blank window, a crash or an error at startup. Install the driver for your GPU:

- Mesa on Debian and Ubuntu: `sudo apt install mesa-vulkan-drivers`
- Mesa on Fedora, RHEL and Rocky: `sudo dnf install mesa-vulkan-drivers`
- Mesa on openSUSE: `sudo zypper install libvulkan_radeon` for AMD or
  `libvulkan_intel` for Intel
- Mesa on Arch: `sudo pacman -S vulkan-radeon` for AMD or `vulkan-intel` for Intel
- Mesa on Void: `sudo xbps-install -S mesa-vulkan-radeon` for AMD or
  `mesa-vulkan-intel` for Intel
- NVIDIA: install the matching NVIDIA driver package for your distribution. On
  Arch it is `nvidia-utils`

The `.deb` and `.rpm` packages recommend the Mesa drivers. They are missing if
your package manager is set to skip recommended packages.

Check that Vulkan works with `vulkaninfo` from `vulkan-tools`. Run Portalis from
the graphical session, not from a TTY or an SSH shell. Make sure
`WAYLAND_DISPLAY` or `DISPLAY` is set. If Wayland has a compositor problem, try
an X11 or XWayland session and include the session type in any bug report.

## Where are the logs and how do I export them?

Open **Settings › Privileges & diagnostics** and press **Open logs**. The Logs
window follows the engine events and the backend log files live, including
`~/.cache/portalis/gpclient.log` for the free backend and
`~/.GlobalProtect/PanGPA.log` for the official CLI.

Use the search box and the source and level filters to narrow the list. **Copy
all** and **Export...** pass the text through secret redaction. Cookies,
passwords, tokens and similar values are replaced with `[REDACTED]`. Exported
files are created with owner-only permissions.

If no save dialog is available, Portalis saves the export in your Downloads
folder. Review the exported file before sharing it because host names and user
names are kept after secret redaction. The official GlobalProtect service log
is in a root-owned folder and is not followed live. Use the official CLI's
`globalprotect collect-log` command if you need that service log.

## How do I report a bug?

Open an issue at
[github.com/MD2SA/portalis/issues](https://github.com/MD2SA/portalis/issues).
Include:

- Your distribution and version.
- Desktop session type, Wayland or X11, and GPU driver.
- Portalis version from **Settings › About**.
- Backend in use, `gpclient` or the official CLI, and its version.
- What you did, what you expected and what happened.
- Logs and errors copied or exported from Portalis with secrets hidden.

Do not include passwords, cookies, tokens, private keys or private portal data.
