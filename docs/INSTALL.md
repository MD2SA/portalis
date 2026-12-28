# Install

Portalis is an unofficial GlobalProtect desktop client. It is not affiliated
with Palo Alto Networks. You need one backend installed separately: the free
`globalprotect-openconnect` tools (`gpclient` and `gpauth`) or the official
GlobalProtect CLI (`globalprotect`).

Download Portalis packages from
[GitHub Releases](https://github.com/MD2SA/portalis/releases). The free backend
packages are published at
[GlobalProtect-openconnect releases](https://github.com/yuezk/GlobalProtect-openconnect/releases).
Use the package names below and do not mix different upstream versions.

## Requirements

The `.deb`, `.rpm` and Arch packages pull in the required libraries and
recommend the optional tools. The tarball installs none of them.

The `.deb` and `.rpm` packages also recommend the free Mesa Vulkan drivers, which
`apt`, `dnf` and `zypper` install by default. On Arch and with the tarball,
install the Vulkan driver for your graphics card yourself. See
[Vulkan drivers](TROUBLESHOOTING.md#the-window-is-blank-or-portalis-crashes-at-start)
for the package names.

| Requirement | Used for | Needed |
|---|---|---|
| x86_64 Linux with glibc 2.34 or newer | the app binary | yes |
| Wayland or X11 session, `libxcb`, `libxkbcommon` | windows and input | yes |
| Vulkan loader and a Vulkan driver, `fontconfig` | drawing the interface | yes |
| `gpclient` and `gpauth`, or the official `globalprotect` CLI | the VPN connection | yes, one backend |
| a web browser | SSO sign-in | for SSO portals |
| polkit and `pkexec` | connecting without a password | recommended |
| `sudo` or `doas` | fallback when polkit is missing | optional |
| `curl` | checking for new releases | optional |
| `gdbus`, from glib | reconnecting after sleep and resume | optional |

The backend is not bundled with Portalis. The sections below show how to get it
on each distribution. When no backend is found, Portalis shows a
**GlobalProtect client not found** card. Its **Install** button installs
`globalprotect-openconnect` on Ubuntu-based systems, Fedora and Arch-based
systems except Artix. Other distributions need the manual steps below.

## Quick install

On x86_64 glibc Linux, the release installer selects the right package for
your package manager, verifies the release checksum and installs it:

```bash
curl -fsSL https://github.com/MD2SA/portalis/releases/latest/download/install.sh | sudo bash
```

It uses `.deb` with `apt-get`, `.rpm` with `dnf` or `zypper`, `.pkg.tar.zst`
with `pacman` on Arch, and the portable tarball on other glibc distributions.
Download the script from the release page first if you want to inspect it
before running it with root. If no Vulkan driver is installed at the end, the
script prints a warning with the package to install.

To uninstall with the same script:

```bash
curl -fsSL https://github.com/MD2SA/portalis/releases/latest/download/install.sh | sudo bash -s -- --uninstall
```

It removes `portalis` or `portalis-git` through the system package manager, or
a system-wide tarball install through the tarball's own `install.sh`. It leaves
`~/.config/portalis` and `~/.cache/portalis` untouched. For a manual
uninstall per distribution see the sections below.

## Verify a download

Release files are listed in `SHA256SUMS`. To check the files you downloaded,
run from their directory:

```bash
sha256sum -c --ignore-missing SHA256SUMS
```

Releases made after this change also have signed build provenance from the
GitHub Actions release workflow. With the GitHub CLI installed, verify a
downloaded file:

```bash
gh attestation verify <file> --repo MD2SA/portalis
```

This works for every release asset, including `install.sh` and `SHA256SUMS`.
It does not apply to 0.2.0 and older releases, which have no attestation.

## Debian, Ubuntu and Mint

Install Portalis from the release `.deb`:

```bash
sudo apt install ./portalis_*_amd64.deb
```

Install `gpclient` and `gpauth` with the package name
`globalprotect-openconnect`. Use the upstream `.deb` release asset with that
name:

```bash
sudo apt install ./globalprotect-openconnect_*_amd64.deb
```

The upstream Ubuntu PPA also provides the `globalprotect-openconnect` package:

```bash
sudo add-apt-repository ppa:yuezk/globalprotect-openconnect
sudo apt-get update
sudo apt-get install globalprotect-openconnect
```

On Ubuntu and Ubuntu-based systems such as Mint, Pop!_OS, Zorin OS and
elementary OS, the **GlobalProtect client not found** card in Portalis has an
**Install** button that adds this PPA and installs the package. Debian and LMDE
keep the manual steps above.

Confirm both tools are on `PATH`:

```bash
command -v gpclient gpauth
```

Install the official CLI instead if your organisation provides the vendor
`.deb`. Uninstall Portalis with:

```bash
sudo apt remove portalis
```

Remove `globalprotect-openconnect` with `sudo apt remove globalprotect-openconnect`
if you no longer need the backend.

## Fedora, RHEL and Rocky

Install Portalis from the release `.rpm`:

```bash
sudo dnf install ./portalis-*.x86_64.rpm
```

Install `gpclient` and `gpauth` with the package name
`globalprotect-openconnect`. Use the upstream `.rpm` release asset:

```bash
sudo dnf install ./globalprotect-openconnect-*.x86_64.rpm
```

On Fedora, the upstream COPR also provides the `globalprotect-openconnect`
package:

```bash
sudo dnf copr enable yuezk/globalprotect-openconnect
sudo dnf install globalprotect-openconnect
```

On Fedora, the **GlobalProtect client not found** card in Portalis has an
**Install** button that adds this COPR and installs the package. RHEL, Rocky
and other RHEL clones keep the manual steps above.

Confirm both tools are on `PATH`:

```bash
command -v gpclient gpauth
```

Install the official CLI instead if your organisation provides the vendor
`.rpm`. Uninstall Portalis with:

```bash
sudo dnf remove portalis
```

Remove `globalprotect-openconnect` with `sudo dnf remove globalprotect-openconnect`
if you no longer need the backend.

## openSUSE

Install Portalis from the release `.rpm`:

```bash
sudo zypper install ./portalis-*.x86_64.rpm
```

Install `gpclient` and `gpauth` with the package name
`globalprotect-openconnect`. Use the upstream `.rpm` release asset or the
upstream openSUSE Build Service project `home:yuezk`:

```bash
sudo zypper install ./globalprotect-openconnect-*.x86_64.rpm
```

Confirm both tools are on `PATH`:

```bash
command -v gpclient gpauth
```

Install the official CLI instead if your organisation provides the vendor
`.rpm`. Uninstall Portalis with:

```bash
sudo zypper remove portalis
```

Remove `globalprotect-openconnect` with
`sudo zypper remove globalprotect-openconnect` if you no longer need the backend.

## Arch, Manjaro and EndeavourOS

The GitHub release includes an Arch package built in an Arch Linux container.
Install it with `pacman`:

```bash
sudo pacman -U portalis-*.pkg.tar.zst
```

The AUR packages `portalis` and `portalis-git` are prepared in
[`packaging/aur/`](../packaging/aur/) but are not published yet. Publishing is
on hold because the AUR does not accept new maintainers, so the packages cannot
be published. To build the AUR `portalis` package locally from a checkout
instead:

```bash
git clone https://github.com/MD2SA/portalis.git
cd portalis/packaging/aur/portalis
makepkg -si
```

Once the AUR accepts new maintainers, `yay -S portalis` and
`yay -S portalis-git` will become available. The upload steps are in
[`packaging/aur/README.md`](../packaging/aur/README.md).

Install `gpclient` and `gpauth` with the package name
`globalprotect-openconnect` from the official Extra repository on Arch and
Manjaro:

```bash
sudo pacman -S globalprotect-openconnect
```

On Arch family systems except Artix, the **GlobalProtect client not found** card
in Portalis has an **Install** button that runs pacman for this package without
`-y`. If pacman fails, update your system first with `sudo pacman -Syu` and try
again. Artix keeps the manual steps or the upstream guide.

Confirm both tools are on `PATH`:

```bash
command -v gpclient gpauth
```

Install the official CLI instead if your organisation provides the vendor
package. Uninstall a packaged Portalis install with:

```bash
sudo pacman -R portalis
```

Use `sudo pacman -R portalis-git` if you installed that package later from the
AUR. If you used the portable tarball, uninstall it from the extracted tarball
with `sudo ./install.sh --uninstall` as described below. Remove
`globalprotect-openconnect` with `sudo pacman -R globalprotect-openconnect` if
you no longer need the backend.

## Other glibc distributions

Download the portable tarball from GitHub Releases, extract it and run the
installer as root:

```bash
tar -xzf portalis-*-linux-gnu.tar.gz
cd portalis-*-linux-gnu
sudo ./install.sh
```

The tarball does not install packages. Make sure your system has a Wayland or
X11 session, the Vulkan loader and a working Vulkan driver, `pkexec` and polkit
for passwordless connect, and the runtime libraries named in the tarball's
`README.txt`.

For the backend, use the upstream binary tarball named
`globalprotect-openconnect_*_x86_64.bin.tar.xz` from the releases page. It
contains an installer for the `gpclient` and `gpauth` tools:

```bash
tar -xJf globalprotect-openconnect_*_x86_64.bin.tar.xz
cd globalprotect-openconnect_*
sudo make install
```

Confirm both tools are on `PATH`:

```bash
command -v gpclient gpauth
```

You can also install the official GlobalProtect CLI from your organisation if
it supports your distribution. Uninstall Portalis from the extracted tarball:

```bash
sudo ./install.sh --uninstall
```

Use `./install.sh --uninstall --user` or `--prefix DIR` if that was the install
mode. The tarball installer leaves `~/.config/portalis` and logs in
`~/.cache/portalis` alone.

## Verify passwordless connect

Open Portalis and go to **Settings › Privileges & diagnostics**. The
**Connect without a password** row shows **Enabled through the Portalis helper**
when the packaged helper and polkit action are active.

This needs a system install, not a `--user` or `--prefix` tarball install. It
also needs `pkexec` and polkit. On Debian and Ubuntu the package name is
`pkexec` on recent releases and `policykit-1` on older releases. On Fedora,
RHEL, Rocky, openSUSE and Arch it is `polkit`.

If an old sudoers rule from a previous Portalis version is still present,
Settings › Privileges & diagnostics shows a warning and a **Remove old sudo
rule** button. The old rule is no longer needed. The helper action
`io.github.md2sa.portalis.helper` has `allow_active=yes`, so an active local
desktop session connects without a password. This applies to every program that
runs as your user, not only to Portalis. See
[what passwordless connect allows](gpui.md#what-passwordless-connect-allows).
Without polkit or `pkexec`, or outside an active local session such as SSH,
Portalis falls back to `sudo` or `doas` and asks for a password.

See [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md) if the status does not show
**Enabled through the Portalis helper**.
