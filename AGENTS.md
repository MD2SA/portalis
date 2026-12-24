# Portalis conventions

Rules for anyone (human or agent) changing this repository.

## Layout

- `crates/portalis-core/src/`: core library `portalis-core` (engine, backends, config, options, platform layer, shared helper protocol and app-side helper integration).
- `crates/portalis-helper/`: the root helper `portalis-helper`. Security sensitive: every input is untrusted.
- `crates/portalis-gui/`: the GPUI desktop app `portalis`.
- `packaging/`, `installers/gui/`: packages, installers and install tests.
- Architecture and module responsibilities: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Structure and naming

- One responsibility per file. The file name says what it holds.
- Split files at about 500 lines along real seams.
- New GUI windows go under `crates/portalis-gui/src/windows/`. Shared widgets go under `crates/portalis-gui/src/components/`.
- Core stays free of GUI code. Root-only code lives in `crates/portalis-helper`.
- No `utils`, `misc` or `helpers` dumping grounds.

## Before you finish

All of these must pass:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Formatting

- `cargo fmt` decides formatting. Never hand-format against it.
- No `#[allow(...)]` without a short comment on the same line saying why.
- No dead code, no unused imports, no `dbg!`, `todo!` or `unimplemented!`.

## Comments

Code explains *what* through names and structure. Comments explain *why*, and the default is to delete them.

Keep a comment only for:

- a `// SAFETY:` comment on every `unsafe` block (mandatory);
- security reasoning in the helper or privilege code that stops someone from simplifying a check;
- external tool behaviour the code cannot show, naming the tool and version where known;
- a genuinely non-obvious decision whose removal would likely cause a bug.

Keep kept comments to one or two lines. In tests, keep only comments that explain a non-obvious setup.

If code needs a comment to be clear, improve the code instead: rename it or extract a small, well-named function.

Bad: `// increment counter`

Good: `// pkexec (polkit 128) sets PR_SET_PDEATHSIG to SIGTERM; clear it so gpclient is not orphaned.`

## Code

- Smallest visibility that works (`pub(crate)`/`pub(super)` before `pub`).
- Unit tests live in a sibling `tests.rs` module, not inline in large files.
- Prefer small pure functions for logic so it can be tested without a display, root or network.
- Never log or `Debug`-print secrets (cookies, passwords). Zero secret buffers after use.

## User-facing text

- Short plain sentences.
- No semicolons and no em dashes in UI text, errors or logs.
- Name UI places the way the app shows them, e.g. "Settings › Servers".

## Branches

- Base new branches and worktrees on `develop`. Every change reaches `develop` through a pull request, including release preparation.
- Pull requests to `develop` must be up to date with it and pass the `portalis` check (fmt, Clippy, tests). They merge by squash or rebase.
- `main` only accepts pull requests from `develop`. A release is that pull request. It runs the full CI with the install matrix and merges with a merge commit. Tag the release on that merge commit.

## Commits

- One logical change per commit.
- Follow Conventional Commits for commit messages and pull request titles: `type(scope): imperative summary`, using types such as `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `ci`, `build` or `chore`. Mark breaking changes with `!` or a `BREAKING CHANGE:` footer.
- Never add `Co-Authored-By` or other AI attribution lines.
