# Paused work

Work that was started, then paused on purpose to save budget. Active priority at the time: per-profile settings and gateway picker.

Suggested order to resume: session, packaging, logs, desktop.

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

## Session lifecycle and recovery

- **Branch:** `wip/session` (commit `d4b2ea5`, based on `9770c06`). Paused 2026-12-15, incomplete, not verified.
- **On the branch (~1600 lines):** new `src/session.rs` and `src/platform/linux/events.rs` (network/suspend events), plus changes to `engine.rs`, `config.rs`, the backends and `gp-gui` worker/config.
- **Scope:** clear credentials, session expiry time in the engine snapshot and events ~10 and ~2 min before expiry, Extend session, recovery actions (Retry, Switch gateway, Clear credentials and retry), opt-in auto-reconnect with backoff, reconnect on network change or resume.
- **Left:** get it compiling and green, then rebase. Expect conflicts in `src/config.rs` and `src/backend/gpclient.rs` with the profiles work. Check that auto-reconnect never fires after a user cancel and does not regress the auto-connect fix in `connection.rs`.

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
