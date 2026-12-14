# gp-tui

Terminal UI for GlobalProtect on Arch Linux. It is part of this repository and
controls the local backend; it is not a VPN client.

## Requirements

Choose one backend:

- **Official CLI** — installed with
  [`installers/arch/gp_install_arch.sh`](../installers/arch/gp_install_arch.sh),
  with `gpd.service` and `gpa.service` working. Requires the vendor tarball.
- **Free backend** — `gpauth` and `gpclient` from
  [`globalprotect-openconnect`][gpoc]. No vendor tarball is needed.

Also required:

- Arch Linux or an Arch-based distribution, x86_64, systemd.
- A graphical desktop session with a default browser for SAML/SSO/MFA.
- `sudo` access for the free backend.
- Rust/Cargo to build the TUI.
- A terminal of at least **60×16**; 80×24 or larger is recommended.

[gpoc]: https://archlinux.org/packages/extra/x86_64/globalprotect-openconnect/

## Build and install

Prebuilt binary for x86_64 Linux (no Rust needed):

```bash
mkdir -p ~/.local/bin
curl -fsSL https://github.com/MD2SA/gp-arch/releases/latest/download/gp-tui-x86_64-linux.tar.gz |
    tar -xz -C ~/.local/bin
~/.local/bin/gp-tui
```

`~/.local/bin` is a per-user install location. If it is not on your `PATH`,
run the binary by its full path as above or add it to your shell's `PATH`. For a
system-wide install, use `/usr/local/bin`.

From the repository root:

```bash
./install.sh          # ~/.local/bin/gp-tui
~/.local/bin/gp-tui
# or
./install.sh --system # /usr/local/bin/gp-tui
gp-tui
```

For a manual build:

```bash
cargo build --release
./target/release/gp-tui
```

## Backends

The TUI auto-detects the official CLI first, then the free backend.

- **Official CLI** (`globalprotect`): no sudo is needed to connect, and status
  and details come from `globalprotect show`.
- **Free backend** (`gpauth` + `gpclient`): `gpauth` opens the browser for
  SSO/MFA; `gpclient` creates the tunnel with `sudo`. The paid GP Connect GUI is
  not used.

Press `b` to cycle the backend preference: `auto → official → gpclient`. The
choice is saved in the config.

## Free backend flow

```bash
sudo pacman -S globalprotect-openconnect
./install.sh
gp-tui
```

When connecting, the server's `mode` selects the flow:

- **`portal`** (default): `gpauth <portal> --browser` authenticates at the
  portal, then `gpclient ... --auto-gateway` discovers and authenticates at the
  gateway. On servers that reject the portal cookie at the gateway, this means
  two SAML logins. `--browser=auto` makes the second login reuse the browser's
  SSO session instead of gpclient's empty embedded WebKit window.
- **`gateway`**: `gpauth <gateway> --browser --gateway` authenticates directly
  at the gateway, then `gpclient connect <gateway> --as-gateway ... --browser`
  opens the tunnel. The portal is skipped, so there is only one SAML login.

In both modes:

1. `gpauth` runs as your user and opens the browser.
2. Complete SSO/MFA. Press `Esc` in the TUI to cancel; authentication also
   times out after 180 seconds.
3. If sudo is not cached, the TUI shows a masked password prompt without
   leaving the alternate screen. `Esc` cancels the connection.
4. `sudo -n gpclient connect ... --cookie-on-stdin` runs in the background.
5. The TUI checks `/var/run/gpclient.lock` and the `tun*` interface for status.
6. `gpclient` output is written to `~/.cache/gp-tui/gpclient.log`.

Direct gateway mode works for the ISCTE VPN (the gateway has the same hostname
as the portal but rejects its cookie). It is opt-in because some organisations
require the configuration returned by the portal. If no `gateway` is set, the
portal host is used as the gateway host. Set `client_os = "windows"` (or press
`o` in Server settings) when the server only exposes SAML to a supported
client OS; gpauth/gpclient then send `--os Windows`.

Disconnect runs `sudo -n gpclient disconnect`, using the same prompt when the
sudo timestamp has expired. The password is only held in memory while sudo
validates it; it is never written to the config or the log.

To skip the prompt entirely, allow the user to run only `gpclient` without a
password (replace `youruser`):

```bash
echo 'youruser ALL=(root) NOPASSWD: /usr/bin/gpclient connect *, /usr/bin/gpclient disconnect' |
    sudo tee /etc/sudoers.d/gp-tui
sudo chmod 440 /etc/sudoers.d/gp-tui
sudo visudo -cf /etc/sudoers.d/gp-tui
```

This is optional. Without it, the TUI prompts for your password once per sudo
timestamp (typically 15 minutes).

## Pages and keys

The TUI has a standalone Home card, a Server settings window, and tabs for
Servers and Logs, plus a help overlay and an About dialog:

- **Home** — a centered dark card with the state orb, server address, type,
  gateway/uptime chip, one full-width Connect/Disconnect button and a Details
  card on tall terminals. It has no tab header.
- **Servers** — saved servers; choose the active server and press `e` to edit
  it. This page keeps the compact tab header.
- **Server settings** — a two-pane window at ≥90×22 (sidebar plus Connection /
  Identity / Backend cards); narrow terminals get the compact grouped card.
  It has no tab header.
- **Logs** — followed or paused TUI/gpclient logs with scrollbar, search and
  line wrapping. Each line is prefixed with its receipt time (`HH:MM:SS`,
  local time) rather than the time inside `gpclient.log`. This page keeps the
  compact tab header.

| Key | Action |
|---|---|
| `1` / `2` / `3` | Home / Servers / Logs |
| `Tab` / `Shift+Tab` | Next / previous page |
| `h` / `l` | Previous / next page (Vim style) |
| `j` / `k` | Select a server/setting or scroll logs |
| `Enter` | Servers: activate; Server settings: edit/cycle |
| `e` | Servers: open Server settings |
| `n` / `R` / `D` | Servers: new / rename / delete server |
| `?` | Help overlay |
| `a` | About dialog |
| `c` | Connect |
| `d` | Disconnect |
| `Space` | Toggle: connect when idle, disconnect when connected |
| `r` | Refresh status |
| `g` | Home: start `gpa.service` (official only); Server settings: edit gateway |
| `m` | Server settings: toggle portal/gateway-direct mode |
| `o` | Server settings: cycle client OS (`Linux`/`Windows`/`Mac`) |
| `L` | Load logs: `collect-log` (official) or the `gpclient.log` tail |
| `b` | Cycle backend preference |
| `p` / `g` / `u` | Edit portal / gateway / user |
| `↑` / `↓` | Select a config field or scroll logs |
| `PgUp` / `PgDn`, `Home` / `End` | Scroll logs |
| `Ctrl+d` / `Ctrl+u` | Scroll logs by half a page |
| `G` | Jump to the end of the logs |
| `f` | Toggle log follow mode |
| `w` | Toggle log line wrapping |
| `/` | Search/filter logs (`Enter` apply, `Esc` cancel) |
| `y` | Write diagnostics to `~/.cache/gp-tui/diagnostics.txt` |
| `q` / `Ctrl+C` | Quit (confirmation when active) |
| `Esc` | Back, close a modal, cancel edit/search or browser auth; on Home it does nothing (never quits) |

Home is polled adaptively: every 2 s while a connection is active or changing
(on any page), every 5 s in the non-active states on the Home page, and every
15 s on the other pages. Returning to Home refreshes immediately.

In edit mode, `Enter` saves and `Esc` cancels. The footer shows the most useful
shortcuts for the current page, ending in `… ? more` when some do not fit; press
`?` for the full inventory.

## CLI helpers

```bash
gp-tui --status                         # JSON for scripts
gp-tui --status --waybar                # Waybar module object
gp-tui --status --format waybar         # same, explicit format
gp-tui --gateway                        # direct gateway, configured gateway/portal host
gp-tui --gateway vpn.iscte-iul.pt       # direct gateway, explicit host
gp-tui --gateway=vpn.iscte-iul.pt       # same
gp-tui --portal                         # force portal → gateway for this launch
gp-tui --version
gp-tui --help
```

`--gateway` and `--portal` are runtime overrides: they last only for that
launch and are never written to `config.toml`. The TUI marks overridden fields
with `(CLI override)`. `--status` prints the current state, active server,
portal, configured connect mode/gateway, backend, IP, live gateway, protocol
and errors as JSON. The `profile` key in that JSON still carries the active
server name. It works without starting the TUI. The JSON shape is frozen for
existing scripts; `--waybar` (or `--format waybar`) prints the same data as a
Waybar module object (`text`, `alt`, `class`, `tooltip`) instead, and both
format flags require `--status`.

## Environment

- `GP_TUI_ASCII=1` — use ASCII symbols and plain borders (serial consoles,
  `TERM=linux`, broken fonts).
- `NO_COLOR=1` — disable colours; state remains visible through symbols and text.

## Server settings

`e` on a server opens its settings. The page is titled
`Server settings — <name>` and groups the fields into Connection, Identity and
Backend; `j`/`k` follows that grouped order while the underlying config fields
are unchanged. `Esc` returns to the server list. Press `a` on any page for
About; `a`, `Esc` or `?` closes it. The config lives at
`~/.config/gp-tui/config.toml`:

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

[[profiles]]
name = "home"
portal = "vpn.example.org"
username = ""
backend = "gpclient"
mode = "gateway"      # one SAML login for servers that reject portal cookies
gateway = "vpn.example.org"
client_os = "windows"
```

The GPUI desktop app can also store an ad-hoc connection without a saved
profile in the same file:

```toml
no_profile = true

[manual]
portal = "vpn.example.com"
username = "user@example.com"
backend = "auto"
mode = "gateway"
gateway = "vpn.example.org"
client_os = "linux"
```

`no_profile = true` selects the ad-hoc connection and ignores `active` for
connection fields. `[manual]` takes the same connection fields as a profile
(`portal`, `gateway`, `mode`, `client_os`, `username`, `backend`) without a
name; omitted fields use their defaults. Normal saved-profile configs omit
`no_profile` and `[manual]`, so existing `[[profiles]]` configs keep working
unchanged. The TUI reads these fields through the shared config, and the GPUI
app writes them when No profile is selected. A fresh config with no profiles
behaves as No profile.

The username is optional. The official backend passes it as `--username` to
avoid a prompt, and the free backend passes it as `--user` to `gpclient`. With
`gpauth` cookies it is usually unnecessary. `mode`, `gateway` and `client_os`
only affect the free backend. VPN passwords and MFA are handled by the browser;
the sudo password is only passed to `sudo -v` from memory and is never persisted.
Old single-server configs are migrated automatically to a server named
`default`; the new fields default to `portal`, an empty gateway and `linux`.

Writes are atomic. If `config.toml` cannot be parsed, the TUI keeps a copy at
`config.toml.bak` and starts with defaults instead of silently overwriting it.

## Testing and status

The automated suite covers state handling, config parsing, backend arguments
and responsive TestBackend layouts. From the repository root:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
env NO_COLOR=1 GP_TUI_ASCII=1 cargo test
cargo build --release
```

Live VPN tests are not part of CI and must be repeated on a real Arch desktop
with a real portal. See [`TESTING.md`](TESTING.md) for the manual checklist and
current validation state.

## Limits

- Unofficial; not endorsed by Palo Alto Networks or any organisation.
- The official CLI is proprietary and is not bundled here.
- The free backend needs `sudo` for `gpclient` and infers status instead of
  using an official `show --status`.
- SAML/SSO/MFA uses the system browser; the TUI does not embed a browser. The
  free backend therefore needs a working graphical browser — without one,
  `gpauth` fails before the tunnel starts and gpclient does not fall back to its
  embedded WebKit window.
- Arch Linux, x86_64 and systemd are the supported platform. Other
  distributions and platforms are not tested.
- If you quit while `gpclient` is running, the TUI asks for confirmation.
  Disconnect first with `d` (or `sudo gpclient disconnect`).
