# Testing

How Portalis is tested, from unit tests to the install matrix and the manual
checks done before a release.

## Supported test environment

- Linux on x86_64 with a Wayland or X11 desktop session and a working Vulkan
  driver.
- A recent stable Rust toolchain and the GPUI build dependencies for your
  distribution (see [`gpui.md`](gpui.md#distribution-packages)).
- One supported backend: `globalprotect-openconnect` (`gpclient` + `gpauth`) or
  the official `globalprotect` CLI.
- A real GlobalProtect portal for end-to-end tests.
- `sudo` or `doas` for the free backend and for real system-installer tests.
  `doas` must be configured for noninteractive use.

There is no terminal frontend or TUI binary test suite anymore; the former
terminal UI was removed and the shared core library lives in `crates/portalis-core`.
Automated tests do not need root, VPN credentials or a real vendor tarball.
Never include cookies, passwords, tokens or private portal data in test output.

## Automated tests

Distribution coverage (Debian, Ubuntu, Fedora, openSUSE, Alpine) is tracked in
[`PORTABILITY.md`](PORTABILITY.md); rerun it with `scripts/portability/run.sh`.

Run the shared library checks from the repository root:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The default suite covers the core library and the root helper: config, client
parsing, connection state, engine behaviour, the Linux platform layer and helper
request validation and supervision. Platform tests use injected environment snapshots,
fake command runners, fake tool locators and fake service adapters; the
`detect_linux` smoke test only reads host capabilities and starts no service.
They are ordinary Rust unit tests and need no root privileges.

Run the GPUI desktop app checks from the repository root:

```bash
export CARGO_TARGET_DIR=/path/to/portalis/target   # optional shared target
cargo fmt --all -- --check
cargo clippy -p portalis --all-targets -- -D warnings
cargo test -p portalis
cargo build -p portalis
```

`cargo test` uses `default-members = ["crates/portalis-core", "crates/portalis-helper"]`,
so it does not build GPUI automatically. Run the `-p portalis` commands
explicitly.

The generic GUI installer syntax and privilege-helper checks are local:

```bash
bash -n installers/gui/install-gui.sh
bash packaging/test-privilege-setup.sh
```

The shell scripts touched by packaging are checked with `shellcheck`
(`packaging/build.sh`, `packaging/test-install.sh`,
`packaging/test-release-installer.sh`, `packaging/tests/gui-smoke.sh`).

## Packaging install matrix

`packaging/build.sh` builds the tarball, `.deb` and `.rpm` in the Rocky Linux 9
builder image and the Arch `.pkg.tar.zst` in an Arch Linux container, then
installs each artifact in a clean container per distribution. The same commands
run locally with Podman or Docker and in CI.

### Running locally

Podman is the default runtime when present; set `CONTAINER_RUNTIME=docker` to
use Docker instead. Nothing is installed on the host (containers are removed
after each target).

```bash
packaging/build.sh --list                 # print the full test and smoke matrix
packaging/build.sh build test             # build artifacts, then run every target
packaging/build.sh --no-image build test  # reuse the existing builder image
packaging/build.sh test --only deb:debian,rpm:fedora,tarball:arch
packaging/build.sh smoke                  # optional GUI smoke step
packaging/build.sh smoke --only deb:debian
packaging/build.sh installer              # run installers/install.sh against the artifacts
packaging/build.sh arch                   # build/test the Arch PKGBUILD
```

Artifacts and results land under `target/`:

- `target/packages/` — tarball, `.deb`, `.rpm`, Arch `.pkg.tar.zst`,
  `SHA256SUMS`, `install-summary.txt`, `smoke-summary.txt` and smoke
  screenshots (`smoke-<label>-wayland.png`).
- `target/test-logs/<format>-<name>.log` — full output for each install target.
- `target/smoke-logs/<format>-<name>.log` — full output for each smoke target.
- `target/installer-logs/<format>-<name>.log` — full output for each release
  installer target, with a summary in `target/packages/installer-summary.txt`.

A `FAIL` line in the summary includes the target's glibc version and the
first `FAIL` reason from the script. Targets marked `expected-unsupported`
(for example the glibc binary on Alpine/musl) are reported as `XFAIL` when they
fail as expected, and `XPASS` (a test failure) if they unexpectedly start
working and the marker should be removed.

### What `test-install.sh` checks

Each target runs in a fresh container as root and performs these checks:

1. **Install** — resolves dependencies from the distribution repositories
   (`apt`, `dnf`, `zypper`, or the tarball's documented libraries plus
   `install.sh`). Prints the distribution and glibc version first. A
   non-glibc system (Alpine/musl) fails immediately with a clear C-library
   message.
2. **Files and safety** — the binary, desktop entry, SVG/PNG icons, both helpers
   and the polkit policy (`io.github.md2sa.portalis.policy`, with both actions)
   are installed. The helpers and policy must be owned by root and not group-
   or world-writable; helper modes are 0755 and the policy is 0644. For the
   tarball this covers the system install into `/usr/local` plus the fixed
   `/usr/libexec/portalis` and `/usr/share/polkit-1/actions` paths.
3. **Dynamic dependencies** — `ldd` (or the glibc loader when `ldd` itself
   cannot run) reports no missing libraries and no missing `GLIBC_*` symbol
   versions.
4. **Runtime-loaded libraries** — `libvulkan.so.1` and
   `libwayland-client.so.0` are present because GPUI loads them at runtime.
5. **Helper refusal paths** — running `portalis-helper check` as root without
   `PKEXEC_UID` exits non-zero from a normal exit (not a signal/crash), and
   `PKEXEC_UID=0 portalis-helper check` exits 0.
6. **pkexec** — `pkexec` should be installed by dependencies or at least
   recommended by the package metadata. If it is missing the script prints
   `WARN`, never `FAIL`.
7. **Desktop entry** — `desktop-file-validate` passes; if
   `desktop-file-utils` is not installable on the target, the check is skipped
   (`SKIP`).
8. **Headless start** — with no display, `portalis` reaches GPUI and exits
   without a dynamic-loader error (it is expected to exit because no display
   exists).
9. **Removal** — uninstall/remove deletes the binary, desktop entry, both
   helpers and the polkit policy.

The artifacts are built against glibc 2.34 (Rocky Linux 9), so every glibc
distribution in the matrix resolves the required symbols. `build-artifacts.sh`
fails if either binary requires a GLIBC symbol above `MAX_GLIBC` (2.34 by
default), rather than producing broken artifacts.

### What `gui-smoke.sh` checks (`build.sh smoke`)

The optional smoke step installs the artifact plus `sway`, `grim` and Mesa's
lavapipe software Vulkan driver (`mesa-vulkan-drivers`) and then:

- starts `sway` with `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1`,
  `WLR_RENDERER=pixman` and a private `XDG_RUNTIME_DIR`;
- launches `portalis --settings` against the compositor's `WAYLAND_DISPLAY`
  and waits up to 20 seconds for `swaymsg -t get_tree` to show windows titled
  `portalis` and `portalis Settings`;
- saves a Wayland screenshot with `grim` to
  `target/packages/smoke-<label>-wayland.png` when `grim` is available;
- kills the app and compositor and prints the app's stderr if the window check
  fails;
- also attempts an X11 launch under `Xvfb` with `DISPLAY` set. The X11 result
  is informational: a failure prints `WARN` and does not fail the smoke step.

### What `test-release-installer.sh` checks (`build.sh installer`)

Runs `installers/install.sh`, piped into `bash`, against the built artifacts in
clean containers of Debian, Ubuntu, Fedora, openSUSE, Rocky, Arch and Void. The
Arch target needs the package from `build.sh arch`.

- With recommended packages off and no driver, the install exits 0 and prints
  one warning with the commands for that package manager.
- A dry run and an uninstall print no driver warning.
- A manifest in a loader directory, the user's XDG directories,
  `VK_DRIVER_FILES`, `VK_ICD_FILENAMES` or `VK_ADD_DRIVER_FILES` silences the
  warning. A 32-bit manifest does not, and neither does a system manifest when
  an override variable points to a missing file.
- With recommended packages on, `apt`, `dnf` and `zypper` install a Vulkan
  driver themselves, without the 32-bit one. On Fedora and RHEL the loader
  recommends the same driver, so the package metadata is checked too.

### Current matrix status

Filled from a local Podman run (`packaging/build.sh build test` and
`packaging/build.sh smoke`) on 2026-12-19. Artifacts were built on Rocky Linux
9 against glibc 2.34. `WARN pkexec` was printed on every package target because
the package metadata only recommends polkit; `desktop-file-validate` passed
everywhere it was installable.

| Format | Target | Image / base | glibc | Result | Notes |
|---|---|---|---|---|---|
| deb | debian | Debian 13 (stable-slim) | 2.41 | PASS | all install checks pass; WARN pkexec |
| deb | debian-oldstable | Debian 12 (oldstable-slim) | 2.36 | PASS | all install checks pass; WARN pkexec |
| deb | debian-testing | Debian testing-slim | 2.43 | PASS | all install checks pass; WARN pkexec |
| deb | ubuntu-22.04 | Ubuntu 22.04 | 2.35 | PASS | all install checks pass; WARN pkexec |
| deb | ubuntu-24.04 | Ubuntu 24.04 | 2.39 | PASS | all install checks pass; WARN pkexec |
| deb | ubuntu-26.04 | Ubuntu 26.04 | 2.43 | PASS | all install checks pass; WARN pkexec |
| deb | linuxmint-22 | `linuxmintd/mint22-amd64` (Ubuntu 24.04 base) | 2.39 | PASS | all install checks pass; WARN pkexec |
| rpm | fedora | Fedora 45 (latest) | 2.44 | PASS | dnf install; WARN pkexec |
| rpm | fedora-44 | Fedora 44 | 2.43 | PASS | dnf install; WARN pkexec |
| rpm | tumbleweed | openSUSE Tumbleweed 20261216 | 2.44 | PASS | zypper install; WARN pkexec |
| rpm | leap-16 | openSUSE Leap 16.0 | 2.40 | PASS | zypper install; WARN pkexec |
| rpm | rocky-9 | Rocky Linux 9.9 | 2.34 | PASS | dnf install; WARN pkexec |
| rpm | rocky-10 | Rocky Linux 10.3 | 2.39 | PASS | dnf install; WARN pkexec |
| tarball | debian | Debian 13 (stable-slim) | 2.41 | PASS | `install.sh` system install/uninstall; WARN pkexec |
| tarball | fedora | Fedora 45 (latest) | 2.44 | PASS | `install.sh` system install/uninstall; WARN pkexec |
| tarball | arch | Arch Linux latest | 2.44 | PASS | pacman runtime libs; WARN pkexec |
| tarball | void-glibc | `ghcr.io/void-linux/void-glibc-full` | 2.41 | PASS | xbps runtime libs; WARN pkexec |
| tarball | alpine | Alpine Linux 3.25 | musl | XFAIL | expected-unsupported: musl libc, prebuilt binary links against glibc |

Smoke results (`packaging/build.sh smoke`):

| Format | Target | Result | Notes |
|---|---|---|---|
| deb | debian | PASS | Wayland windows found, screenshot saved; X11 informational PASS |
| rpm | fedora | PASS | Wayland windows found, screenshot saved; X11 informational PASS |
| tarball | debian | PASS | Wayland windows found, screenshot saved; X11 informational PASS |

### CI

Daily work goes on `develop` and `main` holds released code.
`.github/workflows/ci.yml` runs three jobs:

| Job | Runs on | What it does |
|---|---|---|
| `portalis` | pull requests to `develop` or `main`, manual runs | `cargo fmt`, Clippy and tests |
| `audit` | pull requests to `develop` or `main` | installs `cargo-audit` and runs `cargo audit`. Vulnerabilities fail the job. Unmaintained and yanked crate warnings do not fail it |
| `packages` | pull requests to `main`, manual runs | builds the artifacts in the Rocky Linux 9 and Arch Linux containers, runs the full install matrix, the release installer tests and the smoke test, and uploads logs and screenshots |

`.github/workflows/main-source.yml` runs `from-develop` on pull requests to
`main`. It fails unless they come from the `develop` branch of this repository.

The workflow actions are pinned to full commit SHAs. Dependabot checks GitHub
Actions and Cargo dependencies weekly against `develop` with Conventional
Commit prefixes.

Pushes run nothing. The release workflow only builds and publishes the
packages, because the release pull request already ran the install matrix.

Repository rulesets:

| Ref | Protection |
|---|---|
| `develop` | no deletion or force push, linear history. Pull requests need an up-to-date branch and a passing `portalis` check. Nobody can push directly, including the owner. |
| `main` | no deletion or force push. Changes only arrive through a pull request with passing `portalis`, `packages` and `from-develop` checks, merged with a merge commit. |
| `v*` tags | cannot be moved or deleted |

## Real gpclient end-to-end tests

`packaging/tests/e2e/run.sh` runs the real `gpclient` binary from the Arch
`extra` package and the latest upstream `.deb` on Ubuntu 24.04 inside
rootless containers. Every variant prints the detected `gpclient` version. The
test binary uses the public `portalis-core` API the same way the GUI worker
does. It starts `packaging/tests/e2e/fake_gp_server.py` from scratch inside the
container and trusts a throwaway CA created at container start.

The scenarios cover:

- portal prelogin and getconfig, gateway prelogin, login, getconfig.esp, HIP
  check and logout;
- `/ssl-tunnel-connect.sslvpn` with `START_TUNNEL`, framed IPv4 tunnel packets
  and DPD keepalive responses that keep the tunnel open;
- password sign-in reaching **Connected** with a real `tun` interface, an
  applied VPN DNS and route, then disconnect returning to **Disconnected**
  with the DNS file restored and no `gpclient`, tunnel interface or VPN route
  left behind;
- a wrong password returning an error without leaking the password in logs or
  events and without changing system state, classified as
  `WrongCredentials` or `SignInRejected`;
- a closed server port and an unresolvable host name both classified as
  `ServerUnavailable`, and an untrusted server certificate classified as
  `TlsCertificate`, with the real `gpclient` output printed in the scenario
  log without cookies or passwords;
- the fake server going away: engine refresh stays bounded while `gpclient`
  retries its own reconnect timeout, and disconnect still cleans up;
- the real `portalis-helper` receiving a stop request, measuring that
  `gpclient` finishes logout, DNS restore and route cleanup before the 5 second
  kill delay in `crates/portalis-helper/src/process.rs`.

- browser sign-in through the portal and directly on a gateway. The real
  `gpauth` opens `fake_browser.py`, which signs in on a fake login page and
  returns the result through the `globalprotectcallback` link and its desktop
  handler. A refused login is classified as `SignInRejected`, and cancelling
  while the page is open leaves no `gpauth` behind.

The `gui` variant opens the real app window on a virtual X11 display (Xvfb with
Mesa's software Vulkan driver). `gui/scenarios.py` finds controls by their
accessible names and uses the mouse and keyboard:

- first use: type a server address, connect, sign in with the browser, reach
  **Connected** and disconnect;
- a wrong password, then **Retry** with the right one, connect and disconnect,
  with no password in the config or app output;
- Settings › Servers: add an organisation, edit and save it, close the message,
  then delete the only server. The deletion runs in a 640 px wide window and
  fails when a control is cut off at the sides.

A failed scenario saves a screenshot next to its log.

The test runs as an unprivileged container user with passwordless `sudo`.
The helper scenario starts the real helper through `sudo` with `PKEXEC_UID`
set to the test user. Minimal containers have no polkit daemon, so the
`pkexec` and polkit authorization step itself is not covered by these tests.
Logs land in `target/e2e/logs/`.

Run it locally with Podman or Docker:

```bash
packaging/tests/e2e/run.sh
packaging/tests/e2e/run.sh --variant arch-extra
packaging/tests/e2e/run.sh --variant ubuntu-deb --no-build
packaging/tests/e2e/run.sh --variant gui
```

`.github/workflows/compat.yml` runs all variants weekly, by manual dispatch
and on pull requests to `main`, and uploads logs when a variant fails.

### Not covered by the container test

These need a real desktop, real network path, real identity provider or real
vendor deployment, so the fake server does not cover them:

- browser SSO with a real identity provider, MFA and client certificates;
- sleep and resume with an active tunnel;
- Wi-Fi to Ethernet changes, roaming and reconnects;
- the official `globalprotect` CLI backend and its service integration;
- real GlobalProtect portals, gateway policies, certificates and ESP;
- polkit `pkexec` prompts on a real desktop session;
- systemd-resolved, NetworkManager or other live desktop DNS and routing
  integrations.

### Manual release checklist for those gaps

- [ ] Connect with browser SSO against a real portal and identity provider,
      including MFA. Confirm Home reaches **Connected** only after `tun0`
      exists.
- [ ] Disconnect and confirm `gpclient`, `tun0`, routes and `/etc/resolv.conf`
      are restored.
- [ ] Suspend and resume with an active tunnel, then confirm reconnect or a
      clear error.
- [ ] Switch between Wi-Fi and Ethernet with the tunnel active, then confirm
      reconnect and traffic.
- [ ] Connect and disconnect through the official GlobalProtect CLI backend,
      including its service status and cleanup.
- [ ] Connect and disconnect with the installed `pkexec` helper on a real
      desktop and confirm the polkit prompt and helper clean stop.
- [ ] Confirm the release notes mention the tested `gpclient` versions and any
      known incompatibility.

## Manual validation

These checks need a real Linux desktop and a real portal. They are not run in
CI. Record the distribution, init system, display server, backend and privilege
helper in the result.

### Free backend

- [ ] Connect with **User empty**.
- [ ] Disconnect successfully.
- [ ] Connect again with **User filled**.
- [ ] Disconnect successfully.
- [ ] Confirm `gpclient.log` shows no argument errors.
- [ ] Confirm Home reports `Connected` only after the tunnel exists.

### Gateway-direct mode

- [ ] On a server that rejects the portal cookie at the gateway (for example
      ISCTE), switch to Gateway mode in Settings › Connection and confirm one
      SAML login opens the browser and the tunnel starts.
- [ ] Confirm `gpclient.log` shows `--as-gateway` and no `--auto-gateway`.
- [ ] Set **Client OS** to `Windows` if the portal hides SAML from Linux
      clients, then reconnect.

### Official backend

- [ ] Install the vendor GlobalProtect CLI from your organisation's package
      (`.deb`, `.rpm` or tarball) with the distribution package manager.
- [ ] Connect through the browser/SSO flow.
- [ ] Confirm `globalprotect show --status` and `show --details`.
- [ ] Disconnect and confirm `gpd0` and routes are gone.

### Platform and privilege

- [ ] `command -v gpclient gpauth globalprotect` shows the expected backend
      paths.
- [ ] If a tool is outside `PATH`, set the matching `PORTALIS_TOOL_*` override and
      confirm detection and connection still work.
- [ ] With `sudo`, connect and disconnect, including a cold sudo timestamp.
- [ ] With `doas`, configure a passwordless `gpclient` rule, set
      `PORTALIS_PRIVILEGE=doas`, and connect/disconnect without a password prompt.
- [ ] Check `PORTALIS_GPCLIENT_LOCK` and the default `/run/gpclient.lock` /
      `/var/run/gpclient.lock` candidates against the installed free backend.
- [ ] When testing service integration, verify the detected manager
      (`systemd`, `openrc`, `runit` or none) and confirm unsupported service
      states show unavailable rather than Active.

### Lifecycle and system integration

- [ ] Install the desktop app with `installers/gui/install-gui.sh` (or
      `--user`) and connect/disconnect from a clean session. On a system
      install, test both `sudo` and `doas` where available.
- [ ] Close the window while connected and confirm the confirmation dialog
      appears and **Quit** cleans up `gpclient`.
- [ ] Confirm failed connections keep their error visible through the floating
      notice and Connection Details.
- [ ] Stop the backend service while the VPN is idle and connected; confirm it
      stops without `Result=timeout` or SIGKILL. Use `gpd.service` on systemd or
      the equivalent `gpd` service on OpenRC/runit where supported.
- [ ] Uninstall the vendor CLI with its own uninstall path and check for
      leftover services, routes, DNS entries, `gpd0` or processes.
- [ ] Suspend and resume with an active tunnel.
- [ ] Switch between Wi-Fi and Ethernet and verify reconnection.

Record the environment, commands and observed result when completing these
checks. Do not record secrets or raw authentication logs.
