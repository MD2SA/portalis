# gp-tui desktop app (GPUI)

User guide for the native desktop app in `crates/gp-gui`. It uses the shared
core library for backends and configuration and is not a separate VPN
implementation.

The desktop app is still being ported. Home, Settings › Connection, Servers,
Connection Details and Logs are usable. Tray integration, a light theme and
per-profile settings beyond Connection are not implemented yet. The former
terminal UI has been removed; features that are not exposed in the desktop app
are not available yet.

## Requirements

- Arch Linux (or an Arch-based distribution), x86_64 and systemd.
- A working Wayland or X11 desktop session.
- One supported backend: the free
  [`globalprotect-openconnect`](https://archlinux.org/packages/extra/x86_64/globalprotect-openconnect/)
  package, or the official GlobalProtect CLI from the vendor tarball.
- A desktop browser for SSO/MFA.
- `sudo` access for the free backend.
- A Rust toolchain to build from source.

Install the GPUI build and runtime dependencies:

```bash
sudo pacman -S --needed gcc pkgconf fontconfig wayland libxkbcommon libxcb \
    libxkbcommon-x11 vulkan-icd-loader
```

## Build and run

From the repository root:

```bash
cargo run -p gp-gui
```

To open Settings at startup (Home remains available underneath):

```bash
cargo run -p gp-gui -- --settings
```

For a release build:

```bash
cargo build --release -p gp-gui
./target/release/gp-gui
```

To install the binary, desktop entry and icon:

```bash
./installers/gui/install-gui.sh          # /usr/local
./installers/gui/install-gui.sh --user   # ~/.local
```

There is no prebuilt desktop binary or Arch package yet; the installer builds
from source. GPUI is pinned to 0.3.0 in `crates/gp-gui/Cargo.toml`; newer GPUI
versions are not supported by this code.

## Home window

Home is a fixed 360×500 window and is the normal entry point.

- The status orb, title and chip follow the live backend state: not connected,
  connecting, waiting for the browser, waiting for sudo, connected,
  disconnecting or error.
- While connected, the chip shows the session duration reported by the backend
  and the card shows the gateway and server. IP, protocol and the full tunnel
  fields live in **Connection details**.
- While disconnected or idle, the server card is editable:
  - The profile pill opens **Choose profile** with **No profile**, the saved
    profiles and **Manage profiles** (which opens Servers).
  - The mode pill opens **Connect as** with **Portal Server** and **Gateway
    Server**.
  - The server address is edited inline. `Enter` commits, `Escape` reverts
    pending edits, and **Connect** commits pending edits before connecting.
  - The card and pills are disabled while connected, busy or a tracked tunnel
    child is still running.
- **No profile** is the default for a fresh config, and no saved profile is
  required to connect. Selecting a saved profile restores it. Selecting **No
  profile** preserves existing manual settings and seeds them from the active
  saved profile only when none exist yet.
- Editing the address or mode while a saved profile is active automatically
  detaches to **No profile**, seeded from that profile, and leaves the saved
  profile unchanged.
- The primary button changes with the state:
  - **Connect** starts a connection and commits a pending address edit first.
  - **Disconnect** tears down an active tunnel; it is also offered when a
    tracked tunnel child remains after an error or stale status.
  - **Cancel sign-in** stops a browser sign-in that is still waiting.
  - **Cancel** appears while Connecting and cancels tunnel startup (or starts
    the backend disconnect for a poll-derived Connecting state without a
    tracked child).
  - While a sign-in cancellation waits for the auth worker, the button is
    disabled and shows **Cancelling…** with **Stopping sign-in**; the title
    also shows **Cancelling…**. Waiting for sudo and Disconnecting also disable
    the button.
- The footer shows the detected backend and preference, and the app version.
- The overflow menu (`...`, top left) has **Refresh status**, **Connection
  details**, **Logs**, **Servers**, **Settings**, **About gp-tui** and
  **Quit**.
- Connection Details opens a scrollable sheet with the full error, live tunnel
  fields and the buffered engine logs. **Copy error** sits in the sheet header
  above the scrollable sections and copies a plain-text report with the full
  error, the connection/tunnel context and the recent engine log tail.
  **Copy logs** stays in the Engine log section. It is also reachable from the
  floating failure notice.
- Engine failures show a floating notice instead of an inline status chip. It
  offers **Copy error** (copies the same contextual report and briefly shows
  **Copied**) next to **Details** and a dismiss button.
- The help button (top right) opens the About card with the project link and
  the MIT/no-affiliation notice.
- Closing the window or choosing Quit while connected/busy asks
  **Disconnect and quit / Quit anyway / Stay**; an accidental close does not
  silently drop the tunnel.

### Connect and disconnect

1. Press **Connect**. The free backend opens your browser for SSO/MFA.
2. Finish sign-in in the browser. The window shows a waiting state until the
   callback completes.
3. If sudo is not cached, a modal asks for your password. Type it and press
   `Enter`, or press `Esc` to cancel. The password is passed to `sudo -v` from
   memory only; it is never written to disk or to the application log.
4. Once the tunnel is up, the state changes to Connected and the duration
   starts counting.
5. Press **Disconnect** to stop the tunnel. If the sudo timestamp expired, the
   same password prompt appears for the disconnect command.

While Waiting for browser, **Cancel sign-in** asks the auth worker to exit and
keeps the button disabled as **Cancelling…** until the worker confirms that
the sign-in process is gone. While Connecting, **Cancel** stops an owned tunnel
startup and returns to Disconnected; for a Connecting state reported by the
backend without a tracked child it runs the normal disconnect path.

With the official CLI the flow is the same except that it does not need sudo
and does not use the free backend's `gpauth`/`gpclient` pair.

## Settings window

Open **Settings** from the Home overflow menu. The window is resizable, with a
1000×700 minimum, and has a left sidebar.

| Category | State |
|---|---|
| General | Read-only shell; global preferences are planned. |
| Connection | Editable; writes the active profile or No profile settings. |
| Host Profile (HIP) | Planned; marked in the window. |
| Authentication | Planned; the external-browser SSO flow stays in the backend. |
| SSL/TLS | Planned; certificate validation stays with the backend. |
| License | Planned; no commercial licence, trial or activation. |
| About | Implemented; version, links, licences and affiliation. |

### Connection

The Connection page edits whichever connection is current: the active saved
profile, or the ad-hoc **No profile** connection when No profile is selected.
Saving in No profile mode updates `[manual]` in the config file and leaves
saved profiles unchanged.

- **Portal** — portal host; required in Portal mode.
- **User** — optional username passed to the backend.
- **Mode** — `Portal` (discover gateways) or `Gateway` (connect directly).
- **Gateway** — direct-mode gateway; empty falls back to the portal host, and
  a Gateway-only connection only needs one of the two addresses.
- **Client OS** — `Linux`, `Windows` or `Mac`, reported to the gateway.
- **Backend** — `auto`, `official` or `gpclient`.

**Save changes** validates and writes the config atomically, then Home reloads
the new values. An active tunnel keeps running. **Reload** re-reads the file
from disk; if the form has unsaved edits, Stay / Discard / Save is shown first.
Use Reload after changing the config in an editor. If Home or
Servers changes the config while Settings is open, a clean form refreshes
automatically and a dirty form blocks Save until Reload. **Back to Home** also
guards unsaved edits and closes the Settings window; Home keeps running if it
is open.

## Servers window

Open **Servers** from the Home overflow menu or **Manage profiles** in **Choose
profile**. The 520×620 window lists the saved profiles with the active marker,
name, portal, mode and backend. No saved profile is marked active while **No
profile** is selected.

- Click a profile to make it active (leaving No profile). The config is saved
  atomically and Home reloads the new active profile immediately.
- An active tunnel keeps running; the newly selected profile applies to the
  next connection. The footer says this explicitly.
- **Add server** opens a name + optional portal form.
- **Rename** edits the selected name; **Delete** asks for confirmation and
  refuses to remove the last saved profile.
- Add/rename/delete are refused while a tunnel is connected; the window
  re-checks at submit time.
- No profile is managed from Home's **Choose profile** modal, not from this
  window. The list is scrollable and has an empty state. Per-profile settings
  beyond Connection are not editable yet.

## Logs window

Open **Logs** from the Home overflow menu. The 900×600 window reads a shared
log buffer that Home fills from the engine and local notices.

- Lines carry the local receipt time, not the timestamp inside the backend log.
- **Pause/Follow** controls auto-scroll; **Clear** empties the shared buffer;
  **Copy all** copies the visible timestamped text.
- **Load gpclient tail** appends the last 40 lines of
  `~/.cache/gp-tui/gpclient.log` as a one-shot load. There is no live file tail,
  search or persistence yet.
- Connection Details reads the same buffer and keeps the full error; its
  **Copy error** action copies a contextual report including the recent log
  tail, while **Copy logs** copies the full buffered log.

## Configuration

The desktop app loads its configuration from:

```
~/.config/gp-tui/config.toml
```

`XDG_CONFIG_HOME` is respected through the platform config directory. Existing
configs with saved profiles remain compatible:

```toml
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
username = "user@example.com"
backend = "auto"
# Free backend only:
mode = "portal"       # "portal" (default) or "gateway"
gateway = ""          # empty means: use the portal host
client_os = "linux"   # "linux" (default), "windows" or "mac"
```

`backend` accepts `auto`, `official` or `gpclient`. `mode`, `gateway` and
`client_os` only affect the free backend. The username is optional: the
official backend passes it as `--username`, and the free backend passes it as
`--user` to `gpclient`. Old single-server configs migrate automatically to a
server named `default`.

No profile uses an ad-hoc connection stored alongside saved profiles:

```toml
no_profile = true

[manual]
portal = "vpn.example.com"
username = "user@example.com"
backend = "auto"
mode = "gateway"
gateway = "gw.example.com"
client_os = "linux"
```

- `no_profile = true` selects the ad-hoc connection; the GUI omits it for
  normal saved-profile configs. `[manual]` holds the same connection fields as
  a profile without a name, and saved `[[profiles]]` remain unchanged.
- Editing the address or mode in Home while a saved profile is active detaches
  to No profile, seeded from that profile, and leaves the saved profile
  untouched. Servers still manages saved profiles; the last-profile guard is
  unchanged.
- The GUI edits the current connection: the active saved profile, or the No
  profile `[manual]` settings. It can add, rename or delete profiles in Servers.
  Per-profile settings beyond Connection are not editable yet.
- A missing config file starts with defaults and No profile, so no saved
  profile is required to connect. Saving in No profile mode writes
  `no_profile = true` and `[manual]` without creating a saved profile; adding
  and selecting a saved profile switches back to it.
- Old single-server configs still migrate to a server named `default`.
- Writes are atomic; a new config file is created at mode `0600`, and an
  existing file keeps its permissions.
- If the file cannot be parsed, the app starts with defaults, saves a backup as
  `config.toml.bak` and shows a warning banner in Settings.
- Passwords, session cookies and client certificates are never stored in this
  file. The sudo password exists only in memory while sudo validates it.
- The desktop app reads the file at startup and on **Settings › Reload**, so
  after editing the config externally use Reload (or restart the app) to see
  the change.

## Troubleshooting

### The build cannot find a system library

Install the package list from [Requirements](#requirements), then rebuild. GPUI
needs `pkgconf` and `gcc` at build time and Wayland/X11, xkbcommon and fontconfig
at runtime. Check the error for the missing `-sys` crate, for example
`wayland-sys` or `xcb`.

### The window does not open or graphics initialization fails

- Run the app inside the graphical session, not from a TTY or an SSH shell.
  Verify that `WAYLAND_DISPLAY` or `DISPLAY` is set.
- GPUI renders through Vulkan. Install `vulkan-icd-loader` and the Vulkan
  driver for your GPU (Mesa's `vulkan-radeon`/`vulkan-intel`, or the NVIDIA
  driver). `vulkaninfo` from `vulkan-tools` helps confirm the driver works.
- On a compositor-specific Wayland problem, log into an X11/XWayland session
  and try again. Report the session type, GPU and driver with any bug.
- A black or empty window usually indicates a driver or compositor problem;
  updating the GPU driver or switching session type is the first check.

The application does not load assets from the current directory. Fonts and
icons are compiled into the binary, so a missing `assets/` folder after copying
the executable is not the cause.

### Connect is disabled with "Install globalprotect or globalprotect-openconnect"

The engine did not find a backend on `PATH`. Install the free backend
(`sudo pacman -S globalprotect-openconnect`) or the official CLI, then restart
the app. The footer shows which backend and preference are active.

### The sudo prompt rejects the password

The prompt validates the password with `sudo`; the account must be allowed to
run `gpclient connect` and `gpclient disconnect` through sudo. The password is
not stored, so a wrong entry can simply be retried. To avoid the prompt, allow
the user to run only `gpclient` without a password (replace `youruser`):

```bash
echo 'youruser ALL=(root) NOPASSWD: /usr/bin/gpclient connect *, /usr/bin/gpclient disconnect' |
    sudo tee /etc/sudoers.d/gp-tui
sudo chmod 440 /etc/sudoers.d/gp-tui
sudo visudo -cf /etc/sudoers.d/gp-tui
```

This is optional. Without it, the app prompts for your password once per sudo
timestamp (typically 15 minutes).

### Settings shows "Config loaded with a warning"

The file could not be read, parsed or migrated cleanly. The app is using
defaults or a normalized config. For a parse or migration problem it also kept
a backup. Check `~/.config/gp-tui/config.toml` and `config.toml.bak`, fix the
file, then press **Reload**. Prefer editing through Settings to hand-editing
TOML when possible.

### I need the logs

Open **Logs** from the Home overflow menu for the live buffered engine log with
pause/follow and copy, or **Load gpclient tail** for the last 40 lines of the
free backend's client log:

```
~/.cache/gp-tui/gpclient.log
```

Connection Details shows the full error plus the same buffered logs. Search and
live file tailing are not implemented yet.

## Related documentation

- [`README.md`](../README.md) — install and quick start.
- [`installers/gui/README.md`](../installers/gui/README.md) — desktop installer
  and uninstall details.
- [`docs/gpui-migration.md`](gpui-migration.md) — implementation status and
  remaining work.
- [`docs/gui-reference.md`](gui-reference.md) — GP Connect information
  architecture used as the reference.
