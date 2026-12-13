# GPUI migration

Goal: keep the working TUI and add a native GPUI desktop app that follows the
GP Connect visual language from `docs/gui-reference.md`.

## Decision

- Keep `gp-tui` working; it is the fallback for SSH/headless and for comparing
  behavior.
- Add a GPUI frontend in a separate binary/crate.
- Reuse the existing config, client, connection and state code instead of
  rewriting VPN behavior.
- Do not copy proprietary GP Connect assets, icons or text. Recreate the layout
  and palette with open-source code.

## Toolchain

- Official `gpui = "0.3"` and `gpui_platform = "0.3"` (Apache-2.0). GPUI is
  pre-1.0; pin the minor version and expect breaking changes.
- Linux features: `wayland`, `x11`; install `vulkan-icd-loader`, `wayland`,
  `libxkbcommon`, `libxcb`, `libxkbcommon-x11`, `fontconfig`, `pkgconf`, `gcc`.
- Use the latest stable Rust. Do not raise the project MSRV just for GPUI.

## Workspace shape (first wave)

Keep the existing root package as the TUI and expose its reusable modules as a
library:

```
Cargo.toml                 # [workspace], default-members = ["."]
src/lib.rs                 # pub mod config/client/connection/model/clock
src/main.rs                # existing TUI binary, unchanged behavior
crates/gp-gui/             # new GPUI binary
```

Later, when the GUI is stable, extract a `gp-core` crate and move the TUI under
`crates/gp-tui`. Do not do both refactors at once.

`default-members = ["."]` keeps `cargo test`/CI from building the GPUI app
unless explicitly requested. The GUI must be checked with
`cargo check -p gp-gui`.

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
| error | `#ef4444` |

- Main window: about 360×500 px, dark, rounded, centered status orb, state
  label, chip, `Server address` row with `Portal`/`Gateway` type, boxed input,
  full-width primary button.
- Connected: replace the input with a raised card containing `Gateway` and
  `Server`, plus `Active for` chip and a gray `Disconnect` button.
- Settings: about 1150×860 px, left sidebar (General, Connection, Host Profile
  (HIP), Authentication, SSL/TLS, License, About) and right grouped cards.
  Only implement categories with real data in the first version.
- Use system/bundled Inter (SIL OFL) if available; fall back to the system UI
  font.
- Icons: use an open-source set (Lucide-style line icons) or draw simple
  geometric shapes; never extract icons from GP Connect.

## First wave (spike)

Two independent tasks:

1. **Foundation**
   - Add `[workspace]` with `default-members = ["."]`, `src/lib.rs` exposing the
     reusable modules, and `crates/gp-gui` skeleton.
   - `gp-gui` opens a 360×500 window, loads `Config`, and shows a static Home
     card with the active server/profile and backend. Connect/disconnect
     buttons may be disabled/stubbed in this spike.
   - `cargo test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D
     warnings` for the root package; `cargo check -p gp-gui`.
   - Keep the TUI tests green.

2. **Visual prototype**
   - In an isolated worktree/crate, build a static GPUI Home + Settings layout
     with mock data that matches the screenshots' composition, spacing, colors,
     rounded cards, sidebar and buttons.
   - No VPN/backend logic. No dependency on the foundation branch.
   - `cargo check` must pass. Report GPUI API notes, which parts are easy/hard,
     and the code paths we should reuse.

After both: merge the foundation, copy the prototype's visual components into
`gp-gui`, and connect real state via `src/lib.rs`.

## Next waves

- **Home**: real state, connect/disconnect, details sheet, menu.
- **Settings**: sidebar + cards, existing config fields only.
- **Servers/Logs/About**: lists, log viewer, About.
- **Polish**: status ring animation, session notices, tray/notifications,
  light/dark theme, packaging.

## Guardrails

- Never store passwords/cookies in the GUI config; keep the existing browser
  SSO/sudo flow.
- Preserve `--status`/Waybar behavior in `gp-tui`.
- The GUI must not require root; it drives `gpauth`/`gpclient` like the TUI.
- Keep `NO_COLOR` out of the GUI; GPUI always draws its own theme.
- Test on the user's Wayland session and, if possible, X11/XWayland.
