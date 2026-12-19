# Portability

The platform layer (`crates/portalis-core/src/platform/linux`) detects tools by capability instead
of by distribution, so the same binary should work wherever the pieces exist.
`scripts/portability/` checks that claim in containers, one image per
distribution, using only the packages from the README dependency tables.

## Results

Run on 2026-12-15 with rootless podman (images pulled that day). `PASS` means
every check in the group passed; the one `FAIL` is explained below.

| Check | Debian stable | Ubuntu 26.04 | Ubuntu 24.04 | Fedora | Leap | Tumbleweed | Alpine (musl) |
|---|---|---|---|---|---|---|---|
| Distro `rustc` (version) | 1.85.1 | 1.93.1 | 1.75.0 | 1.100.0 | 1.99.0 | 1.100.1 | 1.100.1 |
| `cargo test` core lib, distro Rust | PASS | PASS | FAIL | PASS | PASS | PASS | PASS |
| `cargo test` core lib, rustup stable (1.100.1) | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| `cargo check -p portalis`, rustup stable | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| `install-gui.sh`: `bash -n`, `--help`, bad args | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| `install-gui.sh`: `--user` install/uninstall round trip (fake cargo) | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| `install-gui.sh`: `--user` refuses root, old-rustc warning | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| `install-gui.sh`: `--system` with no helper, sudo, doas, `DOAS=` override | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| Capability report: no sudo/doas, doas only, sudo only, sudo preferred | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| Capability report: forced-missing/invalid overrides, doas override | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| Capability report: no systemd / no user bus / missing `systemctl` | PASS | PASS | PASS | PASS | PASS | PASS | PASS |
| Capability report: OpenRC and runit stubs, empty env, relative `PATH`, lock override | PASS | PASS | PASS | PASS | PASS | PASS | PASS |

The per-step matrix (28 steps) is printed by `scripts/portability/matrix.sh`.

Ubuntu 24.04 distro Rust: `cargo` 1.75 cannot parse the version 4
`Cargo.lock`. The same code builds and passes with rustup stable, so the
README now says to use rustup on Ubuntu 24.04.

Not covered by the table:

- `cargo check -p portalis` was run with the distro toolchain only on Debian
  stable, where it fails: GPUI's dependency tree needs rustc 1.95 (`oo7`).
  Debian stable (1.85) and Ubuntu 26.04 (1.93) therefore need rustup for the
  GUI; the others were not run with distro Rust.
- Alpine: `cargo test` and `cargo check -p portalis` pass on musl. A release
  link, runtime behaviour (Vulkan, Wayland/X11) and real OpenRC were not
  tested. The installer needs `bash`, which the base image lacks.
- Not run in containers: a full `cargo build --release` of `portalis`, real
  `sudo`/`doas` elevation, a real systemd/OpenRC/runit service manager, real
  `gpclient`/`globalprotect` backends. The installer is exercised with a fake
  `cargo` and stub `sudo`/`doas`; the service managers with stub executables.
- Fedora's base image ships real `sudo`; its capability scenarios force
  absence with `PORTALIS_TOOL_SUDO=/nonexistent/sudo`.

## What each step checks

- Core and helper tests: `cargo test --locked` for the `portalis-core` and
  `portalis-helper` crates (library, example and doc tests) with the
  distribution `rustc`/`cargo` and again with rustup stable.
- GUI: `cargo check --locked -p portalis` (type-check only; no GPU needed).
- Installer: `bash -n`, `--help`, option errors, `--user` and `--system`
  install and uninstall as an unprivileged user with a fake `cargo`, helper
  selection (`sudo` before `doas`, `SUDO`/`DOAS` overrides), and the rustc
  version warning.
- Capability report: `cargo run --example capability_report` under `env -i`
  with controlled `PATH`/`PORTALIS_*` variables. Each scenario asserts exit
  status 0, no `panicked`, and the expected `privilege:`/`service:`/tool lines,
  that is, a typed `unavailable` entry or `kind=none`/`backend=none` rather
  than a crash.

## Rerun

Requires podman or docker. Nothing is installed on the host.

```bash
scripts/portability/run.sh --gui            # every distribution, with the GUI check
scripts/portability/run.sh debian alpine    # a subset
scripts/portability/run.sh ubuntu-24.04     # another Ubuntu release
scripts/portability/run.sh --list
scripts/portability/matrix.sh               # re-print the matrix
```

Results and per-step logs land in `target/portability/<distro>/`. The cargo
registry is kept in the `portalis-portability-cargo-home` volume and build output in
one `portalis-portability-target-<distro>` volume per distribution, so reruns are
incremental (about a minute when warm; a cold full run takes about ten
minutes). Remove them with `podman volume rm`. The package lists in
`scripts/portability/Containerfile.*` mirror the README tables; update both
together. Without a container runtime, `run.sh` exits with a clear message.

## Bugs found by this harness

- openSUSE: the README listed `vulkan-loader`, which is not a package on Leap
  or Tumbleweed; the package is `libvulkan1`.
- `ETXTBSY` ("Text file busy") when spawning a freshly written executable
  while another thread forks. It made `gpclient_start_*` tests fail
  intermittently on Debian and Leap, and can hit real spawns of just-written
  helpers. `LinuxCommandRunner` now retries briefly (`command.rs`), with a
  regression test.
- Ubuntu 24.04 and Debian stable ship a `rustc` too old for the lock file or
  for GPUI. `portalis` now declares `rust-version = "1.95"`, `install-gui.sh`
  warns when `rustc` is older, and the README says to use rustup there.
