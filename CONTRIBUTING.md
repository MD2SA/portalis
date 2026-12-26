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

For a large feature, open an issue first so the design can be agreed before you
write code. Small fixes can go straight to a pull request.

1. Fork the repository, clone your fork and create a branch from the latest
   `develop`:

   ```bash
   git clone https://github.com/<your-user>/portalis.git
   cd portalis
   git remote add upstream https://github.com/MD2SA/portalis.git
   git fetch upstream
   git switch -c fix/short-description --no-track upstream/develop
   ```

   To build it, install the tools and libraries listed in
   [Build and run](docs/gpui.md#build-and-run).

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

4. Push the branch to your fork with `git push -u origin HEAD` and open a pull
   request against `develop`. If it fully resolves an issue, write `Closes #123`
   in the description. If it only does part of the work, write `Part of #123`.
   An issue is not required.

## Before your pull request can merge

- The `portalis` check (formatting, Clippy and tests) must pass. On your first
  contribution, checks wait until the maintainer approves them.
- Your branch must be up to date with `develop`. Rebase it when `develop` moves
  and do not merge `develop` into it:

  ```bash
  git fetch upstream
  git rebase upstream/develop
  git push --force-with-lease
  ```

  You can also open the menu next to **Update branch** on the pull request and
  choose **Update with rebase**.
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
