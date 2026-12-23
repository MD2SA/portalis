# AUR packages

Ready-to-upload PKGBUILDs and generated `.SRCINFO` files for two AUR packages:

| Directory | AUR package | Source |
|---|---|---|
| `portalis/` | `portalis` | GitHub release tag tarball `vX.Y.Z` |
| `portalis-git/` | `portalis-git` | latest commit on the `develop` branch |

Both packages build the same desktop application and install the `portalis`
binary, helper, polkit action, desktop entry, icons and licences.

These packages are prepared locally but are **not published on the AUR yet**.
Publishing is on hold because the AUR does not accept new maintainers, so the
packages cannot be published. Until then, Arch users can install the release
`.pkg.tar.zst` asset built in an Arch Linux container or build
`portalis/PKGBUILD` from a checkout:

```bash
git clone https://github.com/MD2SA/portalis.git
cd portalis/packaging/aur/portalis
makepkg -si
```

## Prerequisites for upload

- An AUR account with your SSH public key added under **My Account**.
  Check that SSH authentication works:

  ```bash
  ssh -T aur@aur.archlinux.org
  ```

  An AUR account has no shell, so a short welcome or a message that the shell
  is disabled is expected.
- `base-devel`, `git`, `openssh` and `pacman-contrib` (`updpkgsums`) on Arch.
- Optional: `namcap` for linting.

## Validate before uploading

From the package directory:

```bash
cd packaging/aur/portalis
makepkg --printsrcinfo | diff -u .SRCINFO -
makepkg --verifysource
namcap PKGBUILD

cd ../portalis-git
makepkg --printsrcinfo | diff -u .SRCINFO -
makepkg --verifysource
```

`makepkg --printsrcinfo` must exactly match `.SRCINFO`; never edit `.SRCINFO`
by hand.

## First upload

These steps are on hold because the AUR does not accept new maintainers. When
that changes, the first push creates each package on the AUR. The AUR
repositories are empty at first, which is expected.

```bash
cd /path/to/portalis

# Release package
git clone ssh://aur@aur.archlinux.org/portalis.git /tmp/aur-portalis
cp packaging/aur/portalis/PKGBUILD packaging/aur/portalis/.SRCINFO /tmp/aur-portalis/
cd /tmp/aur-portalis
git config user.name "MD2SA"
git config user.email "albuquerque2158@gmail.com"
git add PKGBUILD .SRCINFO
git commit -m "Initial upload: portalis 0.1.1"
git push

# VCS package
git clone ssh://aur@aur.archlinux.org/portalis-git.git /tmp/aur-portalis-git
cp /path/to/portalis/packaging/aur/portalis-git/PKGBUILD \
  /path/to/portalis/packaging/aur/portalis-git/.SRCINFO /tmp/aur-portalis-git/
cd /tmp/aur-portalis-git
git config user.name "MD2SA"
git config user.email "albuquerque2158@gmail.com"
git add PKGBUILD .SRCINFO
git commit -m "Initial upload: portalis-git 0.1.0.r10.gcf3e53d"
git push
```

After pushing, confirm both packages are listed:

```bash
curl -fsSL 'https://aur.archlinux.org/rpc/v5/info?arg[]=portalis&arg[]=portalis-git'
```

Once they are published, Arch users can install with `yay -S portalis` or
`yay -S portalis-git`. Update the Arch install instructions in
[`docs/INSTALL.md`](../../docs/INSTALL.md#arch-manjaro-and-endeavouros) and the
command in [`README.md`](../../README.md#install) at that point.

## Updating a release

For a new release `X.Y.Z`, after the GitHub tag and release exist:

```bash
cd packaging/aur/portalis
# Update pkgver=X.Y.Z and reset pkgrel=1 in PKGBUILD, then:
updpkgsums
makepkg --printsrcinfo > .SRCINFO
```

Copy `PKGBUILD` and `.SRCINFO` to the AUR `portalis` clone, commit and push:

```bash
cp PKGBUILD .SRCINFO /tmp/aur-portalis/
cd /tmp/aur-portalis
git add PKGBUILD .SRCINFO
git commit -m "Update to X.Y.Z"
git push
```

`portalis-git` tracks `develop` through `source=("portalis::git+...#branch=develop")`
and updates its version through `pkgver()` during builds. Only regenerate its
`.SRCINFO` when metadata, dependencies or the PKGBUILD itself changes:

```bash
cd packaging/aur/portalis-git
makepkg --printsrcinfo > .SRCINFO
```
