# GPUI migration

Goal: provide a native GPUI desktop app that follows the GP Connect visual
language from `docs/gui-reference.md`.

## Decision

- The root package is now the shared core library; the former terminal UI has
  been removed.
- The GPUI frontend in `crates/gp-gui` is the only frontend.
- Reuse the existing config, client, connection and state code instead of
  rewriting VPN behavior.
- Do not copy proprietary GP Connect assets, icons or text. Recreate the layout
  and palette with open-source code.

## Toolchain

- Official `gpui = "0.3"` and `gpui_platform = "0.3"` (Apache-2.0). The crate
  pins both to exactly `0.3.0`; GPUI is pre-1.0, so expect breaking changes.
- Linux features: `wayland`, `x11`; install the Vulkan loader, Wayland,
  xkbcommon, XCB, fontconfig, `pkg-config` and a C compiler. Package names vary
  by distribution; see [`gpui.md`](gpui.md#distribution-packages).
- Use the latest stable Rust. Do not raise the project MSRV just for GPUI.

## Status

The foundation and the first functional waves are complete. A checked item is
implemented in the shared core or `crates/gp-gui`; unchecked items are not
exposed by the desktop app yet.

- [x] **Foundation** — `[workspace]` with `default-members = ["."]`, `src/lib.rs`
  exposing the shared modules, and the `crates/gp-gui` binary.
- [x] **Linux platform foundation and adoption** — `src/platform/**` defines
  object-safe ports and native Linux adapters: procfs process inspection,
  `getifaddrs` tunnel probing, native signals, Rust-enforced command deadlines,
  `sudo`/`doas`, systemd/OpenRC/runit service adapters, tool discovery with
  environment overrides, `/run` + `/var/run` lock candidates and a cached
  capability report. `src/backend/**` (`official`, `gpclient`, `fake`) plus the
  `src/client.rs` facade route backend operations through the platform layer,
  and `src/connection.rs` uses platform process control/inspection for tunnel
  lifecycle (with a small procfs stat helper kept for PID-reuse-safe descendant
  identity tracking). Engine still uses the client facade, not direct
  `Arc<dyn VpnBackend>` injection.
- [x] **Visual shell** — 360×500 Home window, 1150×860 Settings window, shared
  theme tokens, bundled Inter and Lucide icons.
- [x] **Read-only engine** — `src/engine.rs` produces a frontend-neutral
  `EngineSnapshot`; the GUI polls it on a worker thread.
- [x] **Engine actions** — connect, disconnect, cancel browser sign-in and
  Connecting startup, and the sudo prompt are wired through a frontend-neutral
  engine built on the shared config, client and connection modules.
  `EngineSnapshot.auth_cancelling` reports a cancellation waiting for the auth
  worker.
- [x] **Home live** — live state, active duration, connected gateway/server
  summary, cancellation feedback, errors, notices, overflow menu and About
  card.
- [x] **Editable Home** — inline server address editing (`Enter` commits,
  `Escape` reverts, Connect commits first), **Connect as** mode modal and
  **Choose profile** modal with No profile, saved profiles and Manage profiles.
  Editing while a saved profile is active detaches to No profile and leaves the
  saved profile unchanged. The connected card shows Gateway and Server; full
  tunnel fields stay in Connection Details.
- [x] **No-profile foundation** — optional `no_profile` and `[manual]`
  connection settings in the shared config, compatible with existing
  `[[profiles]]` configs. Fresh configs default to No profile and can connect
  without a saved profile.
- [x] **Settings writes** — Settings › Connection edits the current connection
  (the active saved profile or No profile's ad-hoc settings) and writes it
  with the shared atomic `Config::save`.
- [x] **Shared config reload** — one `ConfigStore` is shared by Home and
  Settings; a successful save or a manual reload bumps its revision and Home
  replaces the engine config without dropping a live tunnel.
- [x] **Shared log store** — engine events and Home notices feed a bounded,
  timestamped buffer shared by Connection Details and Logs.
- [x] **Connection Details** — the overflow entry and the error notice open a
  scrollable sheet with the full error, live tunnel fields and buffered logs,
  plus copy actions for the error and logs.
- [x] **Logs window** — 900×600 scrollable view with pause/follow, clear, copy
  all and a one-shot `gpclient.log` tail. Search and live file tailing remain.
- [x] **Servers** — the Servers window lists saved profiles (no active marker in
  No profile mode), activates one, adds, renames and deletes profiles through
  the shared ConfigStore, with validation and the last-profile guard.
  Per-profile settings beyond Connection are not exposed yet.
- [ ] **Remaining Settings categories** — General is mostly read-only, and HIP,
  Authentication, SSL/TLS and License are marked as planned.
- [ ] **Tray and notifications** — no tray icon or desktop notifications.
- [ ] **Light theme** — the shell uses a fixed dark palette.
- [x] **Source-build packaging** — `installers/gui/` provides the binary
  installer, desktop entry and original icon for `--system` and `--user` modes.
  There is still no distribution package, prebuilt binary or automatic
  updater.

## Workspace layout

The root package provides the shared core library used by the GPUI desktop app:

```
Cargo.toml                 # [workspace], default-members = ["."]
src/lib.rs                 # pub mod client/clock/config/connection/engine/model/platform
src/platform/              # OS ports/adapters (Linux: procfs, getifaddrs, tools,
                           #   privilege, services, command runner, capabilities)
crates/gp-gui/             # GPUI desktop binary
  Cargo.toml               # gpui and gpui_platform pinned to 0.3.0
  assets/fonts/            # Inter weights + SIL OFL licence
  assets/icons/            # Lucide SVGs + ISC licence
  src/main.rs              # window setup, assets, --settings
  src/home.rs              # editable Home, modals and connection actions
  src/settings.rs          # Settings shell and Connection editor
  src/servers.rs           # saved-profile list, activation and CRUD
  src/logs.rs              # shared log buffer and Logs window
  src/config.rs            # shared ConfigStore and no-profile helpers
  src/worker.rs            # off-thread engine owner
  src/assets.rs            # embedded fonts and icons
  src/theme.rs             # palette and font constant
  src/ui.rs                # shared small UI helpers
```

Later, extract a `gp-core` crate and finish the module/platform refactors. The
library package keeps the name `portalis-vpn` until then, so `portalis_vpn::...` imports
in `portalis` remain unchanged.

`default-members = ["."]` keeps `cargo test`/CI from building the GPUI app
unless explicitly requested. The GUI must be checked with
`cargo check -p portalis`.

## Shared target directory

GPUI and its dependency tree are large. When building in several worktrees, use
one target directory so the dependencies are compiled once:

```bash
export CARGO_TARGET_DIR=/path/to/gp-arch/target
cargo check -p portalis
```

Without this, every worktree gets its own full `target/` and a clean GPUI build
takes much longer. Build artifacts are not shared between machines or different
Rust toolchains.

## Build and check

From the repository root:

```bash
export CARGO_TARGET_DIR=/path/to/gp-arch/target
cargo check -p portalis
cargo clippy -p portalis --all-targets -- -D warnings
cargo test -p portalis
cargo run -p portalis
```

`cargo run -p portalis -- --settings` opens Home with the Settings window on top,
so `Back to Home` always has a window to return to. Shared core checks:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Visual tokens

From the GP Connect screenshots:

| Token | Value |
|---|---|
| background | `#18181b` |
| surface | `#202024` |
| surface raised | `#27272a` |
| border | `#3f3f46` |
| text | `#f4f4f5` |
| muted | `#a1a1aa` |
| accent blue | `#3b82f6` |
| success | `#22c55e` |
| warning | `#eab308` |
| error | `#ef4444` (floating failure notification / error states) |
| error | `#ef4444` |

- Main window: about 360×500 px, dark, rounded, centered status orb, state
  label, chip, `Server address` row with profile/mode pills and an editable
  server field, full-width primary button. While connected the card shows only
  `Gateway` and `Server` rows.
- Connected: an `Active for` chip and a raised card with Gateway and Server;
  IP, protocol and uptime live in Connection Details.
- Settings: about 1150×860 px, left sidebar (General, Connection, Host Profile
  (HIP), Authentication, SSL/TLS, License, About) and right grouped cards.
  Only categories with real data are editable in the first version.
- Use system/bundled Inter (SIL OFL) if available; fall back to the system UI
  font.
- Icons: use an open-source set (Lucide-style line icons) or draw simple
  geometric shapes; never extract icons from GP Connect.

## Implementation notes

### Windows and actions

- Home is fixed at 360×500. The overflow menu opens Settings, Connection
  Details, Logs, Servers, refreshes the backend status, shows About and quits.
- Closing Home or choosing Quit while a tunnel is connected or busy opens a
  confirmation with `Disconnect and quit`, `Quit anyway` and `Stay`. Disconnect
  waits briefly for the worker to report a clean shutdown before giving the
  choice back.
- While Home is disconnected or idle, the profile and mode pills open the
  Choose profile and Connect as modals and the server address accepts inline
  edits. `Enter` commits, `Escape` reverts, and `Connect` pushes a pending edit
  to the shared config before the worker receives the connect command. The
  controls are disabled while connected, busy or a tracked child exists.
- Settings is resizable, with a 1000×700 minimum so it fits a 1366×768 display.
  `Back to Home` closes the Settings window; `--settings` opens Home underneath
  so that action is always truthful.
- The primary Home button is derived from the connection state, tracked child
  and `auth_cancelling`, so the label and the command cannot drift:
  Connect/Retry, Disconnect, Cancel sign-in, Cancel while Connecting,
  Cancelling… while a sign-in cancellation is confirmed, or a disabled state.
  A tracked child offers Disconnect even when the visible state is Error.
  Connect/Retry uses the accent blue; the other actions stay gray.
- Connected Home shows only Gateway and Server rows; IP, protocol and uptime
  live in Connection Details.
- The sudo prompt is modal. The password is kept only in memory, moved to the
  engine worker, and zeroed after `sudo -S -v` finishes, on cancellation and
  when the window closes.

### Linux platform layer

`src/platform/mod.rs` declares the small object-safe ports (tool locator,
command runner, process inspector/control, network probe, privilege broker and
service manager); `src/platform/linux/**` provides the native implementations.
The boundary keeps distribution names and CLI quirks out of the connection and
engine state machines.

- Runtime capability detection replaces distro/package-manager sniffing:
  explicit environment overrides, `PATH` and common directories for tools; a
  real systemd user-bus probe before selecting systemd; OpenRC/runit only for
  the system `gpd` service.
- `PORTALIS_TOOL_*` overrides select absolute executables; `PORTALIS_PRIVILEGE` and
  `PORTALIS_SERVICE_MANAGER` select the adapter families; `PORTALIS_GPCLIENT_LOCK`
  overrides the lock path.
- `CapabilityReport` is cached by `Platform` and renders every tool resolution,
  privilege/service adapter, native adapter, lock path, config and cache path
  for diagnostics and error reports.
- Unit tests use fake adapters and injected `EnvSnapshot` values; the
  `detect_linux` smoke test only reads host capabilities and starts no service.

Backend and connection code now use these adapters (through `src/backend/**`,
`src/client.rs` and `connection.rs`). Remaining polish is mainly Engine-level
backend injection/ownership cleanup (`Arc<dyn VpnBackend>`, `ManagedChild`
end-to-end) and cross-distro validation.

### Engine thread

`portalis` renders on the main thread and owns `Engine` on a dedicated
`portalis-engine` thread. Views send commands over a channel and receive
snapshots and events. The worker polls every 2 seconds while active and every
5 seconds while idle, and pumps queued events every 250 ms while a connection
operation is busy so a sudo failure is visible promptly.

The engine never depends on GPUI types; it reuses the shared config, client and
connection modules, so a change to connection behavior belongs in
`src/engine.rs` or lower, not in the view.

Cancellation during WaitingBrowser and Connecting runs through the same engine:
a WaitingBrowser cancel sets `EngineSnapshot.auth_cancelling` until the auth
worker confirms the process exited, while cancelling Connecting terminates an
owned tunnel child immediately or starts the backend disconnect path for a
poll-derived Connecting state.

### Shared config

`ConfigStore` is a single GPUI entity created at startup and passed to every
window. It owns the loaded `Config`, a monotonic revision and the load notice.
Settings saves through the shared `Config::save`; validation happens before
the write, and the in-memory snapshot only changes after a successful save.
Home observes the store: a new revision is pushed to the worker with
`replace_config`, which rebuilds the config-derived snapshot while keeping any
live tunnel. Settings › Reload re-reads the file from disk, which also picks up
external edits.

The GUI edits the current connection: the active saved profile, or the ad-hoc
No profile settings when No profile is selected. Editing Home while a saved
profile is active detaches to No profile (seeded from that profile) and leaves
the saved profile unchanged; selecting No profile preserves existing manual
settings and seeds them only when none exist yet. Servers manages saved
profiles and keeps its last-profile guard. The Settings Connection page exposes
Portal, User, Gateway, Mode, Client OS and Backend; validation requires the
address used by the current mode (portal in Portal mode, gateway or portal
fallback in Gateway mode). Settings observes store changes, refreshes a clean
form, and blocks saving a dirty stale draft until Reload. Fresh configs default
to No profile with optional `no_profile = true` and
`[manual]` in the shared file while saved `[[profiles]]` remain compatible.
Passwords, session cookies and client certificates are never stored in this
config.

## Assets and licences

- **Inter** — bundled Regular, Medium, SemiBold and Bold under the SIL Open
  Font License 1.1. The notice is
  `crates/gp-gui/assets/fonts/LICENSE-Inter.txt`.
- **Lucide** — line icons under the ISC licence. The notice is
  `crates/gp-gui/assets/icons/LICENSE-Lucide.txt`.
- **GPUI** — Apache-2.0.
- Fonts and icons are embedded with `include_bytes!`, so the binary does not
  need an asset directory at runtime. GPUI falls back to system fonts if Inter
  fails to register.
- No GP Connect icon, image, font or string is copied into this repository.

## Remaining work

1. **Logs polish** — search/filter, live file tailing and optional log
   persistence. The shared buffer, Logs window and one-shot gpclient tail are
   implemented.
2. **Per-profile settings** — Settings › Connection edits the current
   connection and Home can edit No profile; expand the Servers window or a
   server detail view for per-profile settings beyond Connection.
3. **Other Settings categories** — a real global settings layer for General,
   then HIP, client certificates and SSL/TLS once their backing fields exist.
4. **Tray and notifications** — a tray/status surface and notifications for
   unexpected disconnects and session expiry.
5. **Light theme** — a theme selector backed by a second token set; the palette
   is currently fixed in `crates/gp-gui/src/theme.rs`.
6. **Linux portability and packaging** — finish backend/client/engine adoption
   of `src/platform/**`, validate the free and official backends across Arch,
   Debian/Ubuntu, Fedora and openSUSE, and add distribution packages, a prebuilt
   release artifact and an automatic updater. The source-build installer,
   desktop entry and icon are already in `installers/gui/`.
7. **Polish** — session-expiry handling, recovery actions, better narrow-width
   Settings layout and keyboard navigation for the remaining dialogs.
8. **Other platforms** — Windows and macOS ports are deferred; the platform
   boundary is Linux-only for now.

## Guardrails

- Never store passwords/cookies in the GUI config; keep the existing browser
  SSO/sudo flow.
- The GUI must not require root; it drives `gpauth`/`gpclient` through the
  shared core and its platform privilege adapter.
- Do not assume systemd, Arch Linux or `pacman`; downgrade to runtime-probed
  adapters and keep unsupported combinations explicit rather than faking state.
- Keep `NO_COLOR` out of the GUI; GPUI always draws its own theme.
- Do not show a Settings control that has no backing feature. Use the explicit
  `Next wave`/`Planned` markers until it works.
- Test on the user's Wayland session and, if possible, X11/XWayland.
