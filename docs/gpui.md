# Portalis desktop app (GPUI)

User guide for the native desktop app in `crates/gp-gui`. It uses the shared
core library for backends and configuration and is not a separate VPN
implementation.

The desktop app is still being ported. Home, Settings › Connection, Servers,
Connection Details and Logs are usable. Tray integration, a light theme and
per-profile settings beyond Connection are not implemented yet. The former
terminal UI has been removed; features that are not exposed in the desktop app
are not available yet.

## Requirements

- Linux on x86_64 with a working Wayland or X11 desktop session and a working
  Vulkan driver.
- A recent stable Rust toolchain to build from source.
- A desktop browser for SSO/MFA.
- One supported backend:
  - the free
    [`globalprotect-openconnect`](https://github.com/yuezk/GlobalProtect-openconnect)
    package or upstream build, providing `gpclient` and `gpauth`, or
  - the official GlobalProtect CLI from the vendor tarball, providing
    `globalprotect` (vendor `.deb`/`.rpm` packages exist for common
    distributions).
- For the free backend, `sudo` or `doas`. `doas` must be configured for
  noninteractive use; the app cannot validate a `doas` password.
- No particular init system. The platform layer probes systemd, OpenRC and
  runit at runtime.

### Distribution packages

Package names vary. Install a recent Rust toolchain (`rustup` if your
distribution package is older) plus the GPUI build and runtime libraries:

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
runtime test (see [`docs/PORTABILITY.md`](PORTABILITY.md)); the installer needs
`bash`, which Alpine does not ship by default.

Install the Vulkan driver for your GPU separately (Mesa
`vulkan-radeon`/`vulkan-intel`, `mesa-vulkan-drivers`, or the NVIDIA driver).
`vulkaninfo` from `vulkan-tools` helps confirm the runtime. On Arch Linux, the
free backend is in the `extra` repository; on other distributions install it
from your distribution's repositories, a user repository/PPA/COPR where
available, or the upstream project.

## Build and run

From the repository root:

```bash
cargo run -p portalis
```

To open Settings at startup (Home remains available underneath):

```bash
cargo run -p portalis -- --settings
```

For a release build:

```bash
cargo build --release -p portalis
./target/release/portalis
```

To install the binary, desktop entry and icon:

```bash
./installers/gui/install-gui.sh          # /usr/local
./installers/gui/install-gui.sh --user   # ~/.local
```

There is no prebuilt desktop binary or distribution package yet; the installer
builds from source. The system install uses `sudo` or `doas` only for the final
copy; set `SUDO=/path/to/sudo` or `DOAS=/path/to/doas` to choose a helper
explicitly. GPUI is pinned to 0.3.0 in `crates/gp-gui/Cargo.toml`; newer GPUI
versions are not supported by this code.

## Linux platform layer

The shared core includes a Linux platform layer under `src/platform/**`. It
keeps distribution details out of the client and engine and probes capabilities
at runtime instead of detecting a distribution or package manager.

- Backend operations are routed through `src/backend/**` (`official`,
  `gpclient`, `fake`) and the `src/client.rs` compatibility facade, both backed
  by `src/platform/**`.
- Connection lifecycle signalling/inspection uses platform process control and
  inspection (`src/connection.rs`), with a small procfs stat helper retained for
  PID-reuse-safe descendant identity tracking. The engine still consumes the
  `client` facade rather than holding `Arc<dyn VpnBackend>` directly.
- Process inspection reads `/proc`, network probing uses `getifaddrs` and native
  `libc` signals replace external `kill`; commands run with Rust-enforced
  deadlines and process-group cleanup.
- Lock candidates are `PORTALIS_GPCLIENT_LOCK` (when set),
  `/run/gpclient.lock`, then `/var/run/gpclient.lock`, deduplicated. On systems
  where `/var/run` is a symlink to `/run`, only one path is effectively used.
- Paths follow XDG: `$XDG_CONFIG_HOME/portalis` or `~/.config/portalis` for config,
  and `$XDG_CACHE_HOME/portalis` or `~/.cache/portalis` for the client log and
  `diagnostics.txt`.
- Procfs inspection, `getifaddrs`, `libc` signals and command deadlines are
  native. The backend programs, `sudo`/`doas` and service-manager commands are
  external by nature. `ip` and `pgrep` remain in the tool resolver for
  compatibility, but process inspection and tunnel probing do not shell out.

### Tool and adapter overrides

External tools resolve from an explicit absolute-path override, then `PATH`,
then common system directories. `globalprotect` also searches
`/opt/paloaltonetworks/globalprotect`. An invalid tool override is reported as
unavailable rather than silently falling back.

| Tool | Override | Tool | Override |
|---|---|---|---|
| `gpclient` | `PORTALIS_TOOL_GPCLIENT` | `gpauth` | `PORTALIS_TOOL_GPAUTH` |
| `globalprotect` | `PORTALIS_TOOL_GLOBALPROTECT` | `sudo` | `PORTALIS_TOOL_SUDO` |
| `doas` | `PORTALIS_TOOL_DOAS` | `systemctl` | `PORTALIS_TOOL_SYSTEMCTL` |
| `rc-service` | `PORTALIS_TOOL_RC_SERVICE` | `sv` | `PORTALIS_TOOL_SV` |
| `ip` | `PORTALIS_TOOL_IP` | `pgrep` | `PORTALIS_TOOL_PGREP` |

Use these when a backend is installed outside `PATH` or when a test needs a
specific executable. They must be absolute paths to executable files.

Privilege selection uses `PORTALIS_PRIVILEGE=sudo|doas|none`; without it, a
resolved `sudo` is preferred and `doas` is the fallback. `none` disables
elevation. `sudo` validates a password with `sudo -S -p "" -v` and then runs
commands noninteractively with `sudo -n` against the resolved absolute target
path, so narrow sudoers rules work even when sudo's secure `PATH` differs.
`doas` only runs `doas -n`; it has no in-app password validation, so configure a
passwordless rule or use `sudo`.

Service selection uses `PORTALIS_SERVICE_MANAGER=systemd|openrc|runit|none`.
Systemd uses `systemctl --user` for `gpa.service` and the system manager for
`gpd.service`; it must be able to reach the user bus. OpenRC and runit are
best-effort adapters for the system `gpd` service only. An unsupported service
is reported as unavailable, and a missing or ambiguous status is never reported
as Active. Without a usable manager, start/stop returns explicit guidance.

The platform facade also builds a cached capability report
(`Platform::detect_linux().capabilities()` /
`capability_report()`). Its rendered form lists every resolved tool and source,
the privilege adapter and whether password authentication is supported, the
service backend, native adapters, lock candidates and config/cache/log paths.
It is intended for diagnostics and error reports (the report exists in code; the
GUI does not yet expose a dedicated diagnostics export button).

## Home window

Home is a fixed 360×500 window and is the normal entry point.

- The status orb, title and primary action follow the live backend state: not
  connected, connecting, waiting for the browser, waiting for sudo, connected,
  disconnecting or error. The orb itself triggers the same primary action as the
  main button (Connect/Disconnect/Cancel). A discreet star icon in the header
  opens the GitHub repository.
- While connected, the card shows the gateway and server. IP, protocol and the
  full tunnel fields live in **Connection details**.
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
  details**, **Logs**, **Servers**, **Settings**, **About Portalis** and
  **Quit**.
- Connection Details opens a scrollable sheet with the full error, live tunnel
  fields and the buffered engine logs. **Copy error** sits in the sheet header
  above the scrollable sections and copies a plain-text report with the full
  error, the connection/tunnel context and the recent engine log tail.
  **Copy logs** stays in the Engine log section. It is also reachable from the
  floating failure notice.
- Engine failures show a floating notice (no inline status chip). It offers
  **Copy error** (copies the same contextual report and briefly shows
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

With `PORTALIS_PRIVILEGE=doas`, the free backend runs `doas -n` for `gpclient` and
never opens a password prompt. Configure a passwordless doas rule for the
resolved `gpclient` executable, or switch to sudo.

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
  `~/.cache/portalis/gpclient.log` as a one-shot load. There is no live file tail,
  search or persistence yet.
- Connection Details reads the same buffer and keeps the full error; its
  **Copy error** action copies a contextual report including the recent log
  tail, while **Copy logs** copies the full buffered log.

## Configuration

The desktop app loads its configuration from:

```
~/.config/portalis/config.toml
```

`XDG_CONFIG_HOME` is respected through the platform config directory, with
`~/.config/portalis` as the fallback. Existing configs with saved profiles remain
compatible:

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

Install the packages for your distribution from
[Distribution packages](#distribution-packages), then rebuild. GPUI needs
`pkg-config` and a C compiler at build time and Wayland/X11, xkbcommon and
fontconfig at runtime. Check the error for the missing `-sys` crate, for
example `wayland-sys` or `xcb`.

### The window does not open or graphics initialization fails

- Run the app inside the graphical session, not from a TTY or an SSH shell.
  Verify that `WAYLAND_DISPLAY` or `DISPLAY` is set.
- GPUI renders through Vulkan. Install the Vulkan loader and the driver for your
  GPU (Mesa `vulkan-radeon`/`vulkan-intel`, `mesa-vulkan-drivers`, or the
  NVIDIA driver). `vulkaninfo` from `vulkan-tools` helps confirm the driver
  works.
- On a compositor-specific Wayland problem, log into an X11/XWayland session
  and try again. Report the session type, GPU, distribution and driver with any
  bug.
- A black or empty window usually indicates a driver or compositor problem;
  updating the GPU driver or switching session type is the first check.

The application does not load assets from the current directory. Fonts and
icons are compiled into the binary, so a missing `assets/` folder after copying
the executable is not the cause.

### Connect is disabled with "Install globalprotect or globalprotect-openconnect"

The engine did not find a backend on `PATH`. Install the free
`globalprotect-openconnect` package or upstream build, or the official CLI,
using your distribution's package manager or the vendor package. Confirm the
expected executables resolve:

```bash
command -v gpclient gpauth globalprotect
```

The footer shows which backend and preference are active. If a tool is installed
outside `PATH` (for example the vendor CLI under
`/opt/paloaltonetworks/globalprotect`), set its `PORTALIS_TOOL_*` override from
[Tool and adapter overrides](#tool-and-adapter-overrides), then restart the app.

### The sudo prompt rejects the password

The prompt validates the password with `sudo`; the account must be allowed to
run the resolved `gpclient` path for connect/disconnect through sudo. The
password is not stored, so a wrong entry can simply be retried. Find the path
first because it can differ by distribution and install method:

```bash
command -v gpclient
```

### Connect without a password

Packaged installs (`deb`, `rpm`, Arch packages and the system tarball install)
include `/usr/libexec/portalis/portalis-helper`, launched through the
`io.github.md2sa.portalis.helper` polkit action. In an active local session
polkit lets that helper start and stop the VPN with no password prompt at all.
The helper only runs the `gpclient` command line that Portalis builds and
validates; it rejects a VPNC `--script` that is not root-owned and not writable
by group or others, and it runs HIP scripts as your normal user rather than as
root.

The sudoers setup remains the fallback on systems without polkit, or when using
`doas`: open **Settings** › **General** › **Connect without a password** and
choose **Enable**. Portalis authenticates you with your administrator password
once and installs a narrow sudoers rule for your user and the resolved
`gpclient` path in `/etc/sudoers.d/portalis-<user>`. After that, connect and
disconnect run without a sudo password prompt. Choose **Disable** to remove the
rule.

Security trade-off: `gpclient` runs as root and accepts options such as
`--script` and `--hip` that run executables as root. Allowing your user to run
`gpclient` without a password therefore effectively lets your user — and any
program running as your user — obtain root through `gpclient`. This is the
same trust level as the paid GlobalProtect GUI's `gpservice`.

For `doas` or custom setups, the manual sudoers fallback is below (replace
`youruser` and the path with the resolved values):

```bash
GPCLIENT="$(command -v gpclient)"
echo "youruser ALL=(root) NOPASSWD: $GPCLIENT connect *, $GPCLIENT --fix-openssl connect *, $GPCLIENT --ignore-tls-errors connect *, $GPCLIENT --ignore-tls-errors --fix-openssl connect *, $GPCLIENT disconnect, $GPCLIENT disconnect *" |
    sudo tee /etc/sudoers.d/portalis
sudo chmod 440 /etc/sudoers.d/portalis
sudo visudo -cf /etc/sudoers.d/portalis
```

This is optional. Without it, the app prompts for your password once per sudo
timestamp (typically 15 minutes).

### doas does not work

The app invokes `doas -n` for the resolved `gpclient` path and cannot show a
`doas` password prompt or validate a cached password. `gpauth` runs as the
normal user. Configure a passwordless rule for `gpclient`, for example:

```bash
GPCLIENT="$(command -v gpclient)"
echo "permit nopass youruser as root cmd $GPCLIENT" | sudo tee -a /etc/doas.conf
```

This grants the app's user permission to run every `gpclient` subcommand; make
the rule narrower for your environment. Reload or restart the session if your
`doas` setup requires it. Use `PORTALIS_PRIVILEGE=doas` to select doas
explicitly, or `PORTALIS_PRIVILEGE=sudo` to force sudo.

### Settings shows "Config loaded with a warning"

The file could not be read, parsed or migrated cleanly. The app is using
defaults or a normalized config. For a parse or migration problem it also kept
a backup. Check `~/.config/portalis/config.toml` and `config.toml.bak`, fix the
file, then press **Reload**. Prefer editing through Settings to hand-editing
TOML when possible.

### I need the logs

Open **Logs** from the Home overflow menu for the live buffered engine log with
pause/follow and copy, or **Load gpclient tail** for the last 40 lines of the
free backend's client log:

```
~/.cache/portalis/gpclient.log
```

`XDG_CACHE_HOME` is respected, so the log can instead live under
`$XDG_CACHE_HOME/portalis/gpclient.log`. The platform layer resolves a capability
report and a diagnostics path at `~/.cache/portalis/diagnostics.txt`; the report
is not yet written by the GUI. Connection Details shows the full error plus the
same buffered logs. Search and live file tailing are not implemented yet.

## Related documentation

- [`README.md`](../README.md) — install and quick start.
- [`installers/gui/README.md`](../installers/gui/README.md) — desktop installer
  and uninstall details.
- [`docs/gpui-migration.md`](gpui-migration.md) — implementation status and
  remaining work.
- [`docs/gui-reference.md`](gui-reference.md) — GP Connect information
  architecture used as the reference.
