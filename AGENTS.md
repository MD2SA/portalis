# Portalis conventions

Rules for anyone (human or agent) changing this repository.

## Layout

- `crates/portalis-core/src/`: core library `portalis-core` (engine, backends, config, options, platform layer, shared helper protocol and app-side helper integration).
- `crates/portalis-helper/`: the root helper `portalis-helper`. Security sensitive: every input is untrusted.
- `crates/portalis-gui/`: the GPUI desktop app `portalis`.
- `packaging/`, `installers/gui/`: packages, installers and install tests.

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

Code explains *what* through names and structure. Comments explain *why*.

Write a comment only for:

- a non-obvious decision or trade-off;
- security reasoning (especially in the helper);
- upstream behaviour or a workaround that the code cannot show (name the tool and version);
- every `unsafe` block, which needs a `// SAFETY:` comment.

Do not write:

- comments that restate the code (`// increment counter`, `// create the button`);
- commented-out code;
- section banners or decorative separators;
- `TODO`/`FIXME` without a linked issue;
- history notes (`// changed in v0.3`, `// was X before`). Git keeps history.

Doc comments (`///`) go on public items only when they add something the name and signature do not say.

## Code

- Smallest visibility that works (`pub(crate)`/`pub(super)` before `pub`).
- Unit tests live in a sibling `tests.rs` module, not inline in large files.
- Prefer small pure functions for logic so it can be tested without a display, root or network.
- Never log or `Debug`-print secrets (cookies, passwords). Zero secret buffers after use.

## User-facing text

- Short plain sentences.
- No semicolons and no em dashes in UI text, errors or logs.
- Name UI places the way the app shows them, e.g. "Settings › Servers".

## Commits

- One logical change per commit. Message in imperative mood.
- End with the co-author line given by the session, if any.
