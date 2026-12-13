# Phase 0 — align the existing TUI with the GUI

Goal: make `gp-tui` follow the information architecture of the official GP
Connect desktop app without adding VPN features. Only existing state, fields
and actions may be re-presented.

See [`gui-reference.md`](gui-reference.md) for the full GUI page map.

## Non-goals

- No new config fields or migrations.
- No changes to `gpauth`/`gpclient`/official CLI invocation.
- No certificates, HIP, proxy listeners, cookie cache, auto-connect or
  notifications yet.
- No licence/trial/update UI.
- No new dependencies.
- No mouse support.

## Shared rules

- Keep every existing key and action working.
- Preserve the `--status`, `--waybar` and config JSON shapes.
- Keep ASCII (`GP_TUI_ASCII=1`) and `NO_COLOR=1` variants.
- Keep the minimum supported terminal at 60×16.
- Use the GUI labels where they map to existing data:
  `Home`, `Servers`, `Server settings`, `Server address`, `Type`,
  `Portal Server`, `Gateway Server`, `About`.
- Internal code names (`Page::Status`, `Page::Profiles`, `Profile`,
  `config_index`) may stay; only user-visible copy changes.
- Global settings and per-server settings must not be mixed in one flat list.
- Do not show a section for a feature that does not exist yet.

## Screen changes

### Home (current Status page)

- Prominent state block first: state symbol, state label, optional
  `Active for <uptime>` when connected.
- Server identity lines using existing data:
  - `Server: <portal>` (or `Server: (not set)`).
  - `Type: Portal Server` when mode is portal; `Type: Gateway Server` when
    direct-gateway mode is selected.
  - `Gateway: Auto select` when portal mode uses the portal host; otherwise the
    configured/effective gateway.
  - `Profile: <name>` may remain as secondary information.
- One filled primary action: `[c] Connect` or `[d] Disconnect`.
- Keep secondary actions (`2 servers`, `r refresh`, etc.) and the backend
  diagnostics line.
- Keep `Problem:` errors, busy hints, setup page and details panel.
- Wide layout may use a two-column Home/Details split; narrow layout keeps
  state and action first.
- No new keybindings.

### Servers (current Profiles page)

- User-visible title `Servers`; `Active server: <name>`.
- Empty state: `No saved servers yet.` / `Press n to create one...`.
- Row keeps name, portal and backend; add the existing type (Portal/Gateway)
  when width allows.
- Keep `j/k`, `Enter`, `n`, `R`, `D`, `e`, `Esc`.
- Copy changes only: “server” instead of “profile” in notices/help/footer.

### Server settings (current Config page)

- Title `Server settings — <name>`.
- Keep the same seven rows, order and `config_index` mapping.
- Group them visually into sections without changing behaviour:
  - `Connection`: Portal, Mode, Gateway, Client OS.
  - `Identity`: User.
  - `Backend`: Backend, SSL-only.
- Keep the selected-row description and config path line.
- `Enter`, `p`, `u`, `g`, `m`, `o`, `b`, `Esc` keep their current meanings.

### Header and help

- Tabs become `Home`, `Servers`, `Logs`. `Page::Config` still highlights
  `Servers`.
- Footer/hints use `servers` instead of `profiles`; all 1/2/3 page shortcuts
  still work.
- Help group `Profiles` is presented as `Servers`.
- `?` remains help; `a` opens About.

### About

- New `Modal::About`, opened with `a` from any page (except while a modal or
  editor is active), closed with `a`, `Esc` or `?`.
- Content only reuses existing information:
  - `gp-tui v<version>`
  - “Unofficial TUI for GlobalProtect on Arch Linux.”
  - active backend and preference.
  - “MIT License.”
  - repository URL `https://github.com/MD2SA/gp-arch`.
  - “Not affiliated with Palo Alto Networks.”
- No network calls, no updater, no licence activation.

## Work split for parallel agents

### Agent A — Home page only

Owns `src/ui/status.rs`. May add `#[cfg(test)] mod tests` inside that file.
Must not edit `src/ui/mod.rs`, `src/ui/tests.rs`, `src/app`, `src/keymap.rs`,
`src/config.rs`, docs, or any other file. If shared render tests fail only
because of new Home copy, report it; do not edit the shared test file.

### Agent B — Servers, Server settings, navigation, About

Owns:
`src/ui/profiles.rs`, `src/ui/settings.rs`, `src/ui/mod.rs`,
`src/ui/modals.rs`, `src/ui/help.rs`, `src/ui/logs.rs` (footer copy only),
`src/app/mod.rs`, `src/app/input.rs`, `src/keymap.rs`, `src/ui/tests.rs`.

Must not edit `src/ui/status.rs` or `docs/`.

### Docs agent (after merge)

Owns `docs/screens.md`, `docs/tui.md`, `README.md`. Update copy, tab names,
About and the Home/Servers/Server settings layouts to match the merged code.

## Acceptance

From the repository root, in the relevant worktree:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

All existing tests must pass. Render tests may be updated for the new copy.
Manual minimum-size check: 60×16 and 80×24 on every page.
