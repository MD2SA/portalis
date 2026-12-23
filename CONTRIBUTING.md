# Contributing to Portalis

Thanks for helping. Bug reports, fixes and small focused features are all
welcome.

## Reporting a bug

Open an [issue](https://github.com/MD2SA/portalis/issues) with your
distribution, desktop, backend and Portalis version from **Settings › About**.
Attach logs from **Settings › Privileges & diagnostics › Open logs**. Copy and
export redact secrets, but check them before posting. See
[TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md#how-do-i-report-a-bug).

Report security vulnerabilities privately as described in
[SECURITY.md](SECURITY.md), not in public issues.

## Making a change

1. Fork the repository and create your branch from `develop`:

   ```bash
   git switch develop
   git pull
   git switch -c fix/short-description
   ```

2. Keep the change focused. One logical change per commit. Use
   [Conventional Commits](https://www.conventionalcommits.org) for commit
   messages and pull request titles, such as `fix(tray): restore icon on KDE`
   or `feat: add credential export`. Mark breaking changes with `!` or a
   `BREAKING CHANGE:` footer.
3. Run the checks before you push:

   ```bash
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

4. Open a pull request against `develop`.

## Before your pull request can merge

- The `portalis` check (formatting, Clippy and tests) must pass.
- Your branch must be up to date with `develop`. Rebase it when `develop` moves:

  ```bash
  git fetch upstream
  git rebase upstream/develop
  git push --force-with-lease
  ```

  You can also press **Update branch** on the pull request.
- The maintainer reviews and merges every pull request. Changes land by squash
  or rebase, so `develop` stays linear.

## Code style

[AGENTS.md](AGENTS.md) holds the project conventions: file layout, comments,
visibility, tests and user-facing text. They apply to humans and tools alike.
Changes to `crates/portalis-helper` run as root, so treat every input there as
untrusted and expect a careful review.

## Releases

Only the maintainer cuts releases. The flow is described in
[PACKAGING.md](docs/PACKAGING.md#release).

## Adding an organisation

Edit `crates/portalis-core/src/organisations.toml` and add an
`[[organisations]]` entry with `name`, `country`, `address`, `mode` (`portal`
or `gateway`), `sign-in` (`sso` or `password`), `source` and optional `aliases`
for common short names. Put the official university or IT page that shows the
server address in `source`, and use `https://`. Do not add an address without
that page or contact the server to test it. Run the checks above before
opening a pull request.
