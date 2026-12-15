# Testing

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
terminal UI was removed and the root crate is the shared core library.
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

The root suite covers config, client parsing, connection state, engine behaviour
and the Linux platform layer. Platform tests use injected environment snapshots,
fake command runners, fake tool locators and fake service adapters; the
`detect_linux` smoke test only reads host capabilities and starts no service.
They are ordinary Rust unit tests and need no root privileges.

Run the GPUI desktop app checks from the repository root:

```bash
export CARGO_TARGET_DIR=/path/to/gp-arch/target   # optional shared target
cargo fmt --all -- --check
cargo clippy -p portalis --all-targets -- -D warnings
cargo test -p portalis
cargo build -p portalis
```

`cargo test` uses `default-members = ["."]`, so it does not build GPUI
automatically. Run the `-p portalis` commands explicitly.

Run the installer checks from the repository root:

```bash
bash -n installers/gui/install-gui.sh
bash -n installers/arch/gp_install_arch.sh
bash -n installers/arch/tests/test_installer.sh
bash installers/arch/tests/test_installer.sh
```

The Arch installer suite builds a synthetic package and uses mocks for system
commands. It never installs on the host. There is no automation yet for a real
system-mode GUI install; the syntax check is safe on any distribution.

To check a real vendor tarball without changing the system on Arch Linux:

```bash
./installers/arch/gp_install_arch.sh --stage /tmp/gp-stage PanGPLinux-*.tgz
```

CI currently runs formatting, Clippy, shared-library tests, a release build of
the shared library and the Arch installer regression suite. GPUI is not built in
CI because its system libraries and Vulkan stack are not installed there, so run
the `-p portalis` checks locally. The generic GUI installer syntax check is also
local unless CI is extended.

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

- [ ] On Arch Linux, install the vendor CLI with
      `installers/arch/gp_install_arch.sh`; on Debian/Ubuntu, Fedora or
      openSUSE, install the vendor `.deb`/`.rpm` with the distribution package
      manager.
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
      appears and `Disconnect and quit` cleans up `gpclient`.
- [ ] Confirm failed connections keep their error visible through the floating
      notice and Connection Details.
- [ ] Stop the backend service while the VPN is idle and connected; confirm it
      stops without `Result=timeout` or SIGKILL. Use `gpd.service` on systemd or
      the equivalent `gpd` service on OpenRC/runit where supported.
- [ ] On Arch Linux, run `installers/arch/gp_install_arch.sh --uninstall` and
      check for leftover services, routes, DNS entries, `gpd0` or processes. On
      other distributions use the vendor uninstall path.
- [ ] Suspend and resume with an active tunnel.
- [ ] Switch between Wi-Fi and Ethernet and verify reconnection.

Record the environment, commands and observed result when completing these
checks. Do not record secrets or raw authentication logs.
