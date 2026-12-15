# Paused work

Work that was started, then paused on purpose to save budget. Profiles and Session are already merged into `main`.

Suggested order to resume: session UI, packaging, logs, desktop.

Work that was started, then paused on purpose. Each entry says where the code lives and what is left, so it can be picked up later instead of redone.

## Desktop integration (tray, notifications, theme, autostart)

- **Branch:** `wip/desktop-integration` (commit `b89303c`, based on `main` at `9770c06`)
- **Status:** incomplete, never compiled or tested as a whole. Not merged.
- **Paused:** 2026-12-15, to reduce the number of parallel workstreams. Lower priority than profiles, session handling and packaging.

### What is on the branch

All new code is in `crates/gp-gui/src/desktop/`, plus changes to `theme.rs` and `crates/gp-gui/Cargo.toml`:

| File | Content |
|---|---|
| `desktop/tray.rs` | StatusNotifierItem tray icon (`ksni`), icon per connection state, menu with Connect/Disconnect/Cancel, profiles, Show window, Quit |
| `desktop/notify.rs` | Desktop notifications over `org.freedesktop.Notifications` (connected, unexpected drop, error), with the logic that skips user-initiated disconnects |
| `desktop/portal.rs` | Reads the system light/dark preference from the freedesktop Settings portal (`org.freedesktop.appearance color-scheme`) |
| `desktop/autostart.rs` | XDG autostart `.desktop` file in `~/.config/autostart` |
| `desktop/prefs.rs` | Preferences: keep running in tray, start minimized, connect on launch, notifications on/off, theme |
| `desktop/mod.rs` | Module wiring |
| `theme.rs` | Light token set next to the dark one, plus `System` mode |

### What is left

1. Wire the desktop module into the Home view and the app entry point. The agent was on this step when it was stopped.
2. Make the branch compile and pass `cargo clippy --all-targets -- -D warnings` and the tests.
3. Rebase onto current `main`: profiles, logs and session work landed after `9770c06`. Session handling adds engine events for session expiry that the notifications should listen to.
4. Fall back cleanly when there is no tray host (no StatusNotifierItem watcher): closing the window must quit instead of hiding.
5. Test on several desktops: Hyprland with waybar, KDE, GNOME with the AppIndicator extension.
6. Add any new system dependencies to the README tables and to the packaging metadata.
7. Check the contrast of the light theme.

### Getting started

```bash
git switch -c desktop wip/desktop-integration
git rebase main
cargo check -p gp-gui
```

## Session lifecycle: remaining UI (engine part is merged)

The engine, `src/session.rs` and the recovery actions are in `main` (`78841d5`). What is still missing is UI:

1. Settings page for `[session] auto_reconnect` and the network/resume option, plus a "Clear credentials" button (`ConfigStore::save_session` already exists).
2. Retry button in the error toast (today only in Connection Details).
3. "Switch gateway" UI: `HomeCommand::SwitchGateway` / `switch_gateway()` exist but are `allow(dead_code)`; hook the gateway picker to them.
4. Test network/resume reconnect against a real suspend.
5. Hook the Desktop notifications to `EngineEvent::SessionExpiring` when that work resumes.

## Packaging

- **Branch:** `wip/packaging` (commit `3d96489`, based on `9770c06`). Paused 2026-12-15, incomplete, not verified.
- **On the branch:** `packaging/build.sh`, `packaging/containers/Containerfile.builder`, `packaging/test-install.sh`, portable tarball with its `install.sh`, icons, and cargo-deb/generate-rpm metadata in `crates/gp-gui/Cargo.toml`.
- **Left:** `PKGBUILD` and AUR `-git` variant, GitHub Actions release workflow, `docs/PACKAGING.md`, and verifying that the `.deb` and `.rpm` build and install in clean containers. The builder image `localhost/gp-packaging-builder` may need rebuilding.

## Logs

- **Branch:** `wip/logs` (commit `dad7bf6`, based on `9770c06`). Paused 2026-12-15, incomplete, not verified.
- **On the branch (~1600 lines):** new `src/logtail.rs` (incremental tail) and `src/redact.rs` (secret redaction), changes to `logs.rs`, `home.rs`, the backends and `client.rs`.
- **Scope:** live tail, search and filter, pause, export and copy-all with redaction.
- **Left:** finish the Logs view, make it compile and pass tests, rebase.

## Resuming any of these

```bash
git switch -c <name> wip/<name>
git rebase main
cargo check --workspace
```
