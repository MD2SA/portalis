# User guide

User guide for the native desktop app in `crates/portalis-gui`. It uses the shared
core library for backends, configuration and platform integration and is not a
separate VPN implementation. Portalis is an unofficial project, not affiliated
with Palo Alto Networks.

## Requirements

- Linux on x86_64 with a Wayland or X11 desktop session and a working Vulkan
  driver.
- A desktop browser for SSO/MFA.
- One supported backend:
  - the free
    [`globalprotect-openconnect`](https://github.com/yuezk/GlobalProtect-openconnect)
    package, providing `gpclient` and `gpauth`, or
  - the official GlobalProtect CLI, providing `globalprotect`.
- For passwordless connect with the free backend, a system install with
  `pkexec` and polkit. Without them the app falls back to `sudo` or `doas` and
  asks for a password. `doas` must be configured for noninteractive use.
- No particular init system. The platform layer probes systemd, OpenRC and
  runit at runtime.

Supported distributions are listed in [`TESTING.md`](TESTING.md). Install
instructions are in [`INSTALL.md`](INSTALL.md) and common problems are covered
in [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md).

## Build and run

Release packages are built from the repository (see [`PACKAGING.md`](PACKAGING.md)).
To build from source, install a recent stable Rust toolchain (`rustup` if your
distribution package is older), a C compiler, `pkg-config`, fontconfig and the
Wayland/X11/Vulkan development libraries. Package names vary:

| Distribution | Example packages |
|---|---|
| Arch Linux | `rust gcc pkgconf fontconfig wayland libxkbcommon libxcb libxkbcommon-x11 vulkan-icd-loader` |
| Debian / Ubuntu | `build-essential pkg-config rustc cargo libfontconfig1-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1` |
| Fedora | `rust cargo gcc pkgconf-pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel vulkan-loader` |
| openSUSE | `rust cargo gcc pkg-config fontconfig-devel wayland-devel libxkbcommon-devel libxcb-devel libxkbcommon-x11-devel libvulkan1` |
| Alpine (musl, builds but not runtime-tested) | `bash build-base pkgconf rust cargo fontconfig-dev wayland-dev libxkbcommon-dev libxcb-dev libxkbcommon-x11 vulkan-loader` |

Building `portalis` needs rustc 1.95 or newer. The distribution `rustc`
packages are recent enough on Fedora, openSUSE, Arch and Alpine, but not on
Debian stable (1.85) or Ubuntu LTS (24.04 ships 1.75, 26.04 ships 1.93). Use
`rustup` there. Alpine is verified with `cargo test` and `cargo check` only, with
no release link or runtime test (see [`PORTABILITY.md`](PORTABILITY.md)).

Install the Vulkan driver for your GPU separately (Mesa
`vulkan-radeon`/`vulkan-intel`, `mesa-vulkan-drivers`, or the NVIDIA driver).
`vulkaninfo` from `vulkan-tools` helps confirm the runtime. GPUI is pinned to
0.3.0 in `crates/portalis-gui/Cargo.toml`, and newer GPUI versions are not supported
by this code.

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

To build and install the binary, desktop entry, icon and, in system mode, the
polkit helper and policy:

```bash
./installers/gui/install-gui.sh          # /usr/local plus /usr polkit files
./installers/gui/install-gui.sh --user   # ~/.local, no passwordless helper
```

The system install uses `sudo` or `doas` only for the final copy. Set
`SUDO=/path/to/sudo` or `DOAS=/path/to/doas` to choose a helper explicitly. See
[`../installers/gui/README.md`](../installers/gui/README.md) for details.

GPUI and its dependency tree are large. When building in several worktrees, use
one shared target directory:

```bash
export CARGO_TARGET_DIR=/path/to/portalis/target
cargo build -p portalis
```

## Windows and dialogs

The app has a Home window, a Settings window and a separate Logs window.
Connection details and quit confirmation are sheets over Home.

### Keyboard and screen reader use

Every window works with the keyboard alone.

- `Tab` and `Shift+Tab` move through controls in visual order. Disabled
  controls are skipped.
- `Enter` and `Space` activate the focused button, link, row or option.
- Arrow keys move through mode choices, profile choices, segmented options,
  server tabs and the remembered gateway list.
- `Escape` closes the open menu or dialog. It returns focus to the control
  that opened it.
- Keyboard focus shows a focus ring. Mouse clicks do not.
- On Home, `Enter` still connects or commits the address. In Logs, `Ctrl+F`
  focuses search and `Escape` closes the window. In the Servers editor, `Tab`
  still moves between the form fields and now reaches the dialog buttons and
  wraps inside the dialog.
- Password prompts never expose the password to assistive technology.
- Orca and other screen readers can read the controls and their states. VPN
  status changes, errors and operation results are announced as live regions.

### Home

Home opens at 300x420 and is resizable, with a minimum size of 300x420. Its
controls keep a fixed 268x400 layout anchored to the bottom center, so extra
space stays above and to the sides. Modals and sheets adapt to the window size.

- The header has a gear button that opens Settings and a star button that opens
  the GitHub repository.
- The status orb, title and primary button follow the live backend state: not
  connected, connecting, waiting for the browser, waiting for the password,
  waiting for sudo, connected, disconnecting or error.
- The status orb triggers the same primary action as the main button.
- The primary button shows **Connect**, **Disconnect**, **Cancel sign-in**,
  **Cancel**, **Retry** or a disabled state depending on the connection and
  whether a tunnel child is still tracked.
- While connected, the server card shows the gateway and server. IP, protocol,
  uptime and session details are in **Details**.
- While disconnected or idle, the server address is editable inline. `Enter`
  commits, `Escape` reverts pending edits and **Connect** commits pending edits
  first.
- The mode pill switches between **Portal** and **Gateway**.
- The profile pill in the footer opens the profile picker with **No profile**,
  saved profiles, **Save as profile** when No profile is shown, and **Manage
  profiles** which opens Settings › Servers.
- **No profile** is the default for a fresh config and needs no saved profile.
  Editing the address or mode while a saved profile is active detaches to No
  profile without changing the saved profile.
- The footer shows the detected backend and the app version.
- A floating notice shows connection failures with **Copy error**, **Details**,
  **Retry** and, for errors, **View logs**.
- **Details** opens a scrollable sheet with the full error, recovery actions
  (retry, re-authenticate, clear credentials, switch gateway, stop reconnect),
  tunnel fields and buffered engine logs.
- Closing the window or choosing Quit while connected or busy asks **Quit**
  or **Stay**. **Quit** stops the tunnel and closes the app. With a tray host
  and the tray preference enabled, closing Home hides it to the tray instead.

#### Connect and disconnect

1. Press **Connect**. With the free backend, `gpauth` opens the browser for
   SSO/MFA. With username and password sign-in, a modal asks for the VPN
   password instead.
2. Finish sign-in in the browser or enter the password.
3. If `pkexec` and the Portalis helper are available in an active local
   session, the helper starts `gpclient` without a password. Otherwise a modal
   asks for the sudo password. The password is passed from memory only and is
   never written to disk or the application log.
4. Once the tunnel is up, the state changes to Connected.
5. Press **Disconnect** to stop the tunnel. If the sudo timestamp expired and
   no helper is available, the password prompt appears for the disconnect
   command.

While Waiting for browser, **Cancel sign-in** asks the auth worker to exit. While
Connecting, **Cancel** stops an owned tunnel startup and returns to
Disconnected. With the official CLI the flow is the same except that it does
not need sudo or the `gpclient`/`gpauth` pair.

With `PORTALIS_PRIVILEGE=doas`, the free backend runs `doas -n` for `gpclient`
and never opens a password prompt. Configure a passwordless doas rule, or use
sudo. With `PORTALIS_PRIVILEGE=sudo`, `doas` or `none`, the polkit helper is
disabled.

### Settings

Open Settings with the gear on Home. The window is resizable, with a minimum
size of 820x560, and has a left sidebar.

| Section | Contents |
|---|---|
| General | Desktop preferences and session recovery. |
| Servers | Saved servers and per-server editing. |
| Privileges & diagnostics | Passwordless status, old sudo rule removal, logs and config path. |
| About | Version, links, licences, affiliation and where to report problems. |

#### General

- **Desktop**: Theme (**System**, **Light**, **Dark**), Notifications, Keep
  running in tray, Start minimized, Connect on launch and Start at login.
- **Session**: Auto-reconnect, Reconnect on network change or resume and Clear
  credentials. Clearing credentials deletes cached `gpauth` and `gpclient`
  sign-in data, not your browser's SSO session.

Tray, notifications and theme following use the session D-Bus. A StatusNotifier
host is needed for the tray icon. Without one, closing the window quits the app.

#### Servers

The Servers list shows saved profiles with the active marker, name, address,
mode and backend. You can add, rename, delete and activate a server. The last
remaining profile is protected. Add, rename and delete are refused while a
tunnel is connected. Click a server to open its editor with four tabs:

- **Connection**: Portal, User, Mode (Portal or Gateway), Gateway (a picker of
  remembered gateways in Portal mode, or a direct gateway field in Gateway
  mode), Client OS, Backend (`auto`, `official` or `gpclient`) and **Tunnel
  options**. Tunnel options include MTU, DPD interval, Reconnect timeout,
  Disable DTLS, Disable IPv6, Legacy login (no XML POST), Local hostname, Tunnel
  interface, VPNC script, Client-side checks (CSC), Debug logging and Extra
  arguments.
- **Authentication**: Sign-in method (Browser SSO or Username and password),
  Browser (Automatic, System default, Chrome or Firefox), Client certificate,
  Private key, Client version and Fix OpenSSL renegotiation. Password sign-in
  needs a username set on the Connection tab. Encrypted client keys are not
  supported.
- **Host Profile (HIP)**: Send HIP report and optional HIP script. A HIP script
  runs as your normal user, not root.
- **SSL/TLS**: Ignore TLS errors, with a warning that accepting invalid
  certificates is unsafe. Add a private CA to the system trust store instead.

Saving validates the form and writes the config atomically. **Save changes**
applies the new values to Home, and **Discard** reverts unsaved edits. If the
config changed in another window, a dirty form blocks saving until it is
reloaded. The backend scope note explains that most options apply only to the
`gpclient` backend. The official CLI ignores them and Home logs a warning.

Extra arguments are an allowlist. Only `-v`, `-vv`, `-vvv`, `-q`, `--hidpi` and
`--clean` are accepted. Flags managed by Portalis, positional arguments and
other options are rejected. The VPNC script must be a system `vpnc-script` or
live in `/etc/vpnc/`, be executable, be owned by root and not be writable by
group or other users.

#### Privileges & diagnostics

- **Connect without a password** shows **Enabled through the Portalis helper**
  when `/usr/libexec/portalis/portalis-helper`, the polkit policy and `pkexec`
  are present. If an old sudoers rule from a previous version exists, it shows
  a warning and a **Remove old sudo rule** button.
- **Logs** opens the separate Logs window.
- **Config file** shows the path to `~/.config/portalis/config.toml`.

#### About

Shows the app version, MIT licence, GitHub links, the privacy policy,
affiliation notice, third-party components (GPUI, Inter and Lucide) and a
**Report a problem** section. That section links to GitHub Issues for public bug
reports and to GitHub Security Advisories for private vulnerability reports. It
reminds you to copy the error from Connection details and to keep passwords,
cookies and private portal details out of reports.

### Logs window

The Logs window is a resizable 900x600 window. It reads a shared buffer owned by
Home and follows the backend log files live, including
`~/.cache/portalis/gpclient.log` and `~/.GlobalProtect/PanGPA.log`.

- Lines show the local receipt time, source and level.
- Search text, source filter and minimum level filter narrow the list.
- **Pause** and **Resume** control auto-scroll. **Clear view** empties the
  in-memory view and leaves log files on disk.
- **Copy all** copies the filtered view with connection context. Clicking a line
  shows a detail row with **Copy line**.
- **Export...** asks for a save path and writes an owner-only file. If no save
  dialog is available, it saves to the XDG Downloads directory instead.
- Copy and export always redact cookies, passwords, tokens and similar secrets.
  Host names and user names are kept, so review the file before sharing it.

The official GlobalProtect service log lives in a root-owned directory and is
not followed live. Use `globalprotect collect-log` when you need it.

## Configuration

The desktop app loads its configuration from:

```text
~/.config/portalis/config.toml
```

`XDG_CONFIG_HOME` is respected through the platform config directory, with
`~/.config/portalis` as the fallback. Existing configs with saved profiles
remain compatible:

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
`client_os` affect the free backend. The username is optional. The official
backend passes it as `--username` and the free backend passes it as `--user`.
Old single-server configs migrate automatically to a server named `default`.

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

- `no_profile = true` selects the ad-hoc connection. `[manual]` holds the same
  connection fields as a profile without a name, and saved `[[profiles]]`
  remain unchanged.
- A missing config file starts with defaults and No profile, so no saved
  profile is required to connect.
- Writes are atomic. A new config file is created with mode `0600`, and an
  existing file keeps its permissions.
- If the file cannot be parsed, the app starts with defaults, saves a backup as
  `config.toml.bak` and shows a warning in Settings.
- Per-server options are stored under `options` in a profile or in `[manual]`.
  Session preferences are stored under `[session]`.
- Passwords, session cookies and client certificates are never stored in this
  file. The sudo password exists only in memory while sudo validates it.
- The app reads the file at startup and when you save in Settings. Changes made
  in an editor are picked up on the next save or app restart.

Logs and the client log are stored under `$XDG_CACHE_HOME/portalis` or
`~/.cache/portalis`. Desktop preferences are stored separately from the shared
config.

## Passwordless connect and the helper

Packaged installs (`.deb`, `.rpm`, Arch packages and the tarball system install)
include:

- `/usr/libexec/portalis/portalis-helper` (mode 0755), launched by `pkexec`
  through the `io.github.md2sa.portalis.helper` polkit action.
- `/usr/libexec/portalis/portalis-privilege-setup` (mode 0755), launched by
  `pkexec` through the `io.github.md2sa.portalis.privilege-setup` action. It
  only removes an old `/etc/sudoers.d/portalis-<user>` rule and cannot create
  rules.
- `/usr/share/polkit-1/actions/io.github.md2sa.portalis.policy` (mode 0644),
  which defines both actions. The helper action has `allow_active=yes`.

In an active local session polkit lets the helper start and stop the VPN with no
password prompt. The helper builds the `gpclient` command line itself from a
request that it checks, whichever program sent it. It validates the request
JSON, checks the server address, requires absolute paths, caps the payload
size, canonicalizes certificate, key, HIP script and VPNC script paths, rejects
a VPNC script that is not owned by root or that group or others can write to,
and runs a custom HIP script with `--hip-user` as your normal user rather than
root. A control channel on stdin stops the tunnel child when the app exits or
disconnects.

Without polkit or `pkexec`, or outside an active local session such as SSH,
polkit refuses the helper and the app falls back to `sudo` or `doas`. The older
sudoers rule approach is retired because a `NOPASSWD` rule for `gpclient` let
any process running as your user pass arbitrary flags such as `--script` to
`gpclient` as root.

If an old rule is still installed, Settings › Privileges & diagnostics shows a
warning and a **Remove old sudo rule** button. It runs
`pkexec portalis-privilege-setup disable <user>`. Without the packaged helper the
app prompts for the sudo password once per sudo timestamp.

### What passwordless connect allows

Polkit checks the user and the session, not which program is asking. Any program
running as your user in that session can use the helper without a prompt:

- It can connect to any server, including one it controls, and turn off
  certificate checks. That server can then receive your network traffic and
  choose your DNS servers. Sites that use HTTPS stay encrypted.
- It can stop a VPN that you started.

The helper is designed not to let it run its own commands as root, choose a VPNC
script that a normal user can change, or stop another user's VPN.

If you do not accept this, uninstall the package and run `./install.sh --user`
from the release tarball. That install has no helper, so Portalis asks for your
password through `sudo`, or uses `doas`.

### Tool and adapter overrides

External tools resolve from an explicit absolute-path override, then `PATH`,
then common system directories. `globalprotect` also searches
`/opt/paloaltonetworks/globalprotect`. An invalid tool override is reported as
unavailable rather than silently falling back.

| Tool | Override | Tool | Override |
|---|---|---|---|
| `gpclient` | `PORTALIS_TOOL_GPCLIENT` | `gpauth` | `PORTALIS_TOOL_GPAUTH` |
| `globalprotect` | `PORTALIS_TOOL_GLOBALPROTECT` | `sudo` | `PORTALIS_TOOL_SUDO` |
| `doas` | `PORTALIS_TOOL_DOAS` | `pkexec` | `PORTALIS_TOOL_PKEXEC` |
| `systemctl` | `PORTALIS_TOOL_SYSTEMCTL` | `rc-service` | `PORTALIS_TOOL_RC_SERVICE` |
| `sv` | `PORTALIS_TOOL_SV` | `ip` | `PORTALIS_TOOL_IP` |
| `pgrep` | `PORTALIS_TOOL_PGREP` | | |

Overrides must be absolute paths to executable files.

Privilege selection uses `PORTALIS_PRIVILEGE=helper|sudo|doas|none`. Without
it, an installed helper and policy plus `pkexec` are preferred, then a resolved
`sudo`, then `doas`. `none` disables elevation. `sudo` validates a password with
`sudo -S -p "" -v` and then runs commands noninteractively with `sudo -n`
against the resolved absolute target path. `doas` only runs `doas -n` and has
no in-app password validation.

Service selection uses `PORTALIS_SERVICE_MANAGER=systemd|openrc|runit|none`.
Systemd uses `systemctl --user` for `gpa.service` and the system manager for
`gpd.service`. It must reach the user bus. OpenRC and runit are best-effort
adapters for the system `gpd` service only. An unsupported service is reported
as unavailable, and a missing or ambiguous status is never reported as Active.

### Linux platform layer

The shared core includes a Linux platform layer under `crates/portalis-core/src/platform/**`. It
keeps distribution details out of the client and engine and probes capabilities
at runtime instead of detecting a distribution or package manager.

- Backend operations route through `crates/portalis-core/src/backend/**` (`official`, `gpclient`,
  `fake`) and the `crates/portalis-core/src/backend_api.rs` compatibility facade, both backed by
  `crates/portalis-core/src/platform/**`.
- Connection lifecycle signalling and inspection use platform process control
  and inspection, with a small procfs stat helper retained for PID-reuse-safe
  descendant identity tracking.
- Process inspection reads `/proc`, network probing uses `getifaddrs` and native
  `libc` signals replace external `kill`. Commands run with Rust-enforced
  deadlines and process-group cleanup.
- Lock candidates are `PORTALIS_GPCLIENT_LOCK` when set, `/run/gpclient.lock`,
  then `/var/run/gpclient.lock`, deduplicated.
- The capability report (`Platform::capabilities()` and
  `capability_report()`) lists resolved tools, privilege adapter, service
  backend, native adapters, lock candidates and config/cache paths.

## Architecture and development

The shared core library is `portalis-core`, the root helper is
`portalis-helper` and the GPUI frontend lives in `crates/portalis-gui`.

```text
Cargo.toml                 # workspace, default-members = ["crates/portalis-core", "crates/portalis-helper"]
crates/portalis-core/      # shared core library
  src/lib.rs               # shared modules
  src/config.rs            # profiles, manual connection and config file
  src/engine.rs            # frontend-neutral connection engine
  src/backend/             # official, gpclient and fake backends
  src/connection/          # auth cancellation and child lifecycle
  src/helper/              # shared helper protocol, validation and app-side integration
  src/platform/            # Linux adapters for tools, privilege, processes and services
crates/portalis-helper/    # root helper binary
  src/main.rs              # pkexec entry point
  src/lib.rs               # gpclient supervision and request runtime
crates/portalis-gui/       # GPUI desktop binary
  assets/fonts/            # Inter weights and SIL OFL licence
  assets/icons/            # Lucide SVGs and ISC licence
  src/main.rs              # window setup, assets, --settings
  src/windows/home*        # Home, modals, details and connection actions
  src/windows/settings*    # Settings shell and pages
  src/windows/servers*     # saved-server list, CRUD and editor
  src/windows/logs*        # shared log buffer, filters, export and Logs window
  src/components/          # shared visual primitives, theme, text field and assets
  src/desktop/             # tray, notifications, autostart and passwordless
  src/worker.rs            # off-thread engine owner
```

- `default-members = ["crates/portalis-core", "crates/portalis-helper"]` keeps
  `cargo test` from building GPUI unless requested. Check and test the GUI with
  `cargo check -p portalis` and `cargo test -p portalis`.
- `ConfigStore` is one GPUI entity shared by Home and Settings. It owns the
  loaded config, a revision counter and the load notice. Saving goes through
  the shared `Config::save` with validation before the write.
- The engine runs on a dedicated `portalis-engine` thread. Views send commands
  over a channel and receive snapshots and events. The engine never depends on
  GPUI types.
- Fonts and icons are embedded with `include_bytes!`, so the binary does not
  need an asset directory at runtime. Inter is under SIL OFL, Lucide under ISC
  and GPUI under Apache-2.0.
- No GP Connect icon, image, font or string is copied into this repository.

Run the checks from the repository root:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Known notes

- Desktop integration was smoke-tested on Hyprland with quickshell as the
  StatusNotifier host. Testing on KDE and GNOME with the AppIndicator extension
  is still recommended.
- Network and resume reconnect were tested with simulated events. A real
  suspend and resume check is still worth running.
- The export save-dialog fallback on a system without a file-picker service was
  not tested.
- The full packaged `packaging/build.sh arch` build and `updpkgsums` depend on a
  release tag. See [`PACKAGING.md`](PACKAGING.md).

## Related documentation

- [`../README.md`](../README.md): overview and quick start.
- [`INSTALL.md`](INSTALL.md): install and uninstall per distribution.
- [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md): common problems and logs.
- [`../installers/gui/README.md`](../installers/gui/README.md): source installer
  details.
- [`PACKAGING.md`](PACKAGING.md): release artifacts and packaging.
