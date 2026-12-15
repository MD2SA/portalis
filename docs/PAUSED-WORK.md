# Paused work

Work that was started, then paused on purpose to save budget. Profiles and Session are already merged into `main`.

Suggested order to resume: packaging.

Work that was started, then paused on purpose. Each entry says where the code lives and what is left, so it can be picked up later instead of redone.

## Desktop integration: leftovers (merged; tray, notifications, theme, autostart)

Done: tray (ksni) with state icon and menu, hide-to-tray only when a tray host registered, notifications (connected, drop, error, session expiring; never for user stops), System/Light/Dark theme via the portal, and toggles in Settings > General (`desktop/settings_ui.rs`). No new system dependencies (pure-Rust zbus).

Still open:

1. Test on KDE and GNOME (AppIndicator extension); only Hyprland (quickshell as SNI host) was smoke-tested, and no real notification was observed on the bus.
2. Retry, switch-gateway and clear-credentials teardowns are not marked as user stops, so they may notify "connection lost".
3. Wrong sudo password errors may also raise an error notification.
4. Check the contrast of the light theme.
5. The tray icon is a generated pixmap, not the themed app icon.
6. Autostart writes the current executable path; it is not updated if the binary moves.

## Session lifecycle: leftovers (engine and UI are merged)

Done in `main` (`78841d5`, `367efb2`). Still open:

1. Test network/resume reconnect against a real suspend.
2. The "Switch gateway" buttons live in Connection Details (Recovery); the gateway selector in Settings does not call `switch_gateway()` because Settings has no engine access.

## Packaging

Done (see `docs/PACKAGING.md`): tarball, `.deb`, `.rpm` build and install-test in clean containers; PKGBUILD and `-git` variant; `.github/workflows/release.yml`.

Leftovers:

1. Run `packaging/build.sh arch` (full makepkg in an Arch container) and `updpkgsums` once the tag exists.
2. Install-test on ubuntu 26.04 and openSUSE (targets exist, not run).
3. First real tag run of the release workflow is untested.
4. Desktop integration added no system deps, so no packaging change was needed.

## Logs: leftovers (merged in `main`, `49ff987`)

1. The official client's service log is in a root-owned folder and is not followed live (only via `collect-log`).
2. The export save-dialog fallback was not tested on a machine without a file-picker service.

## Resuming any of these

```bash
git switch -c <name> wip/<name>
git rebase main
cargo check --workspace
```
