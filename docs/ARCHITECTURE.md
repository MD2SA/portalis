# Architecture

Portalis is a GPUI desktop client for GlobalProtect VPN. It does not implement
the VPN protocol itself. It drives an installed client, either the free
`gpclient`/`gpauth` pair from `globalprotect-openconnect` or the official PAN
`globalprotect` CLI, and ships a small polkit-launched root helper for
passwordless `gpclient` connect and disconnect.

```text
portalis-gui  ──>  portalis-core  <──  portalis-helper
     │
     └─ pkexec ──>  portalis-helper  ──>  gpclient (root)
```

## portalis-core

Shared library used by both binaries. It has no GPUI code and no root-only
process logic.

- `engine/`: connection state machine, worker messages, auth and reconnect
  lifecycle, snapshots and events.
- `backend/`: backend selection and catalog (`selection`), backend errors
  (`error`), client status and details parsing (`output`), plus the `gpclient`
  implementation (`args`, `probe`, `launch`, `disconnect`, `logs`, `tests`) and
  the `official` CLI backend. `fake.rs` is the test backend and
  `test_support/` holds the injected fakes (`process`, `service`, `privilege`).
- `backend_api.rs`: thin public facade over backend operations.
- `config/`: persisted config, profiles, migration, validation and storage.
- `options/`: connection option types (`types`) and ranges, validation and path
  or extra-arg allowlists (`validation`).
- `connection/`: connection state and auth control, sudo and tunnel lifecycle
  (`sudo`, `tunnel`), child process guard and stop reconciliation.
- `helper/`: shared helper protocol, request validation and canonical paths
  (`request`), `HelperChild` supervision and helper detection.
- `platform/`: platform traits for commands, processes, network, privilege,
  services, tools, environment and system events, with the Linux
  implementation under `platform/linux/` (including `distro.rs`, which maps
  `/etc/os-release` to install guidance, and `service/` with the service
  manager implementations in `managers.rs`). Linux system events watch logind
  sleep/resume through `gdbus` and poll physical uplinks in `uplink.rs` for
  network up/down changes.
- `failure.rs`: maps client output and local errors to a typed failure with a
  short summary and technical details.
- `organisations.rs`: bundled list of known GlobalProtect portals
  (`organisations.toml`).
- `session.rs`: session details, gateway parsing, expiry warnings, reconnect
  policy and credential cleanup targets.
- `logtail.rs`: log tailing state and notices.
- `redact.rs`: secret redaction for logs.
- `vpn_state.rs`: shared VPN state enum.
- `clock.rs`: log timestamps and file stamps.

## portalis-gui

GPUI desktop app binary. It owns UI state and talks to the engine through a
worker thread.

- `main.rs`: app bootstrap, window lifecycle and global window handles.
- `worker.rs`: background engine thread and command or update channels.
- `config_store.rs`: editable connection and server drafts (`drafts`),
  validation and saving.
- `windows/`: one module per window:
  - `windows/home/`: Home view, address, mode and profile editing, sudo and
    VPN password prompts, details, notifications and quit flow.
  - `windows/settings/`: Settings shell, navigation (`navigation`), edit
    lifecycle (`lifecycle`), sidebar (`sidebar`), chrome, General cards,
    server pages (`pages`, `auth_pages`), Privileges (`privileges`) and About.
  - `windows/servers/`: saved server list, model, editor form, dialogs and
    actions.
  - `windows/logs/`: Logs window buffer, filters, search, tailing, toolbar,
    actions and export.
- `components/`: shared widgets:
  - `components/a11y.rs`: roles, labels, focus ring and keyboard navigation.
  - `components/assets.rs`: bundled fonts and icons.
  - `components/auto_dismiss.rs`: closes a message after a few seconds.
  - `components/backend_help.rs`: install guide card shown when no VPN client
    is found.
  - `components/focus_scroll.rs`: scrolls a page to the control that gains
    keyboard focus.
  - `components/text_field.rs`: reusable text input with caret and scrolling.
  - `components/theme.rs`: theme mode resolution and color palette.
  - `components/ui.rs`: shared GPUI primitives for cards, rows, buttons,
    headings and segmented controls.
- `desktop/`: native desktop integration:
  - `desktop/mod.rs`: desktop initialization, window coordination, tray
    publishing and preferences, with the update flow in `updates.rs`.
  - `desktop/autostart.rs`: XDG autostart entry.
  - `desktop/backend_install.rs`: installs the `gpclient` backend with the
    system package manager after a polkit prompt.
  - `desktop/notify.rs`: desktop notifications and notice tracking.
  - `desktop/passwordless.rs`: helper status and retired privilege setup.
  - `desktop/portal.rs`: desktop portal color-scheme watcher.
  - `desktop/prefs.rs`: desktop preference storage.
  - `desktop/tray.rs`: StatusNotifier tray icon and menu, with the rendered
    state icons in `tray/icon.rs`.
  - `desktop/update_check.rs`: daily GitHub release check through `curl`.
  - `desktop/update_install.rs`: in-app update download, checksum verification and package or tarball install.

## portalis-helper

The polkit-launched root helper binary. It executes only a validated
`gpclient` path for connect and disconnect.

- `lib.rs`: argument dispatch, request parsing, connect and disconnect flow.
- `run_dir.rs`: secure run directory, owner file, connect lock and low-level
  fd helpers.
- `credentials.rs`: credential staging and cleanup plus HIP script
  verification.
- `process.rs`: `gpclient` spawn, credential stdin handoff, control loop,
  signals and child stop escalation.
- `main.rs`: root check, `PKEXEC_UID` and invoking user resolution, then
  `run`.

## Connect flow

1. The user presses **Connect** in Home. The view sends the command to the GUI
   worker.
2. The worker calls `Engine::connect`. The engine validates the active target
   and picks the configured backend.
3. With the `gpclient` backend, browser sign-in runs `gpauth` with the target
   options and a cancellable `AuthControl`. Password sign-in collects the
   password in the GUI for the same in-memory path. The official backend runs
   `globalprotect` directly instead.
4. On success the backend returns an in-memory cookie. The engine records the
   target and sudo or helper readiness without writing the secret to config.
5. `gpclient_start` builds a JSON `ConnectRequest` with the credential
   hex-encoded and starts `pkexec /usr/libexec/portalis/portalis-helper connect`
   on piped stdin. The request line is written to the helper.
6. The helper validates `PKEXEC_UID`, reads the request under an alarm timeout,
   validates the request and payload against the invoking uid, canonicalizes
   approved paths, stages certificate and key files and resolves `gpclient`.
7. The helper spawns `gpclient` as root in its own process group with a cleared
   environment and passes the credential on stdin. It records the tunnel owner
   and keeps stdin open as its control channel.
8. `gpclient` establishes the tunnel. The engine polls snapshots. Status becomes
   **Connected** once a verified `gpclient` process and tunnel address are seen.
9. On **Disconnect** the engine calls the backend disconnect path. With the
   helper installed the GUI runs
   `pkexec /usr/libexec/portalis/portalis-helper disconnect`. The helper checks
   the owner file, then runs `gpclient disconnect`. Without the helper the
   backend falls back to `sudo` or `doas`. Cancel and quit stop an owned helper
   by its stdin control channel. Quit sends stop and closes the channel without
   waiting, and starts a detached disconnect command for helper-less tunnels.

## Helper security model

- Trust boundary: the helper runs as root while every request field and stdin
  credential from the invoking user is untrusted.
- The helper cannot tell Portalis from another program of the same user. With
  `allow_active=yes`, any of them can connect to any server or stop that user's
  VPN without a prompt. See
  [what passwordless connect allows](gpui.md#what-passwordless-connect-allows).
- `gpclient` is resolved from fixed root-owned candidates and must be a
  root-protected regular executable with protected ancestors.
- Shared core validation checks the request target, options, path ownership,
  payload encoding, size limits and invoking uid rules.
- Request input is a single bounded line with a 15 second `SIGALRM` deadline.
  Control lines are bounded too.
- The run directory `/run/portalis-helper` is opened with no symlink following
  and must be owned correctly with no group or other write permission.
- File operations stay relative to the directory fd with `O_CLOEXEC` and
  `O_NOFOLLOW`, temporary names use kernel randomness and mandatory permissions.
- The owner file records the invoking uid with an atomic temp and rename and is
  removed by `OwnerGuard`. Disconnect is allowed only for that uid or root.
- `connect.lock` uses a nonblocking exclusive `flock` so only one connect runs
  at a time.
- Credentials are bounded, checked as regular owner-allowed files, staged into
  mode 0600 files in the run directory, zeroed in memory and removed on drop
  and stale cleanup.
- The HIP script is checked as a regular file owned by the invoking user before
  spawn.
- `gpclient` runs with `env_clear`, a fixed `PATH`, `LC_ALL=C`, its own process
  group and no shell.
- Before exec the helper resets signals to default and unblocks the signal
  mask. The helper ignores `SIGHUP` and clears `PDEATHSIG` so stdin EOF and the
  control loop govern child lifetime.
- The control loop sends `SIGTERM` to the child group on `stop` or EOF and
  escalates to `SIGKILL` after a short grace period. Secret buffers are zeroed
  after use.

## Testing layers

- Unit tests in `portalis-core` and `portalis-helper` use platform traits and
  fakes for commands, privileges, processes, network and services, so they
  need no root, display, network or real backend. See
  [`TESTING.md`](TESTING.md).
- `packaging/build.sh` builds the tarball, `.deb` and `.rpm` in the Rocky Linux
  9 builder image and runs install, removal and launch checks across the
  distribution matrix. See [`TESTING.md`](TESTING.md) and
  [`PACKAGING.md`](PACKAGING.md).
- The GUI smoke step `packaging/build.sh smoke` runs the installed app under
  headless `sway` and captures a screenshot. An informational X11 launch under
  `Xvfb` is also attempted.
