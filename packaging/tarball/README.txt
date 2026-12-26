portalis - unofficial GlobalProtect VPN desktop client (prebuilt, x86_64, glibc)
==========================================================================

Not affiliated with Palo Alto Networks.

Contents
  bin/portalis                 the desktop app
  libexec/portalis/            polkit-launched VPN helper and old-sudo-rule cleanup (system install only)
  share/applications/        desktop entry (portalis.desktop)
  share/icons/hicolor/       icons (SVG and PNG)
  share/polkit-1/actions/    polkit policy for the Portalis helper (system install only)
  install.sh                 copies the files above into place
  LICENSE*                   MIT (app), OFL-1.1 (Inter font), ISC (Lucide icons)

Install
  sudo ./install.sh              # /usr/local
  ./install.sh --user            # ~/.local
  ./install.sh --prefix DIR      # DIR/bin, DIR/share
  ./install.sh --uninstall [--user | --prefix DIR]

Runtime requirements (not installed by this script)
  - x86_64 Linux with glibc 2.34 or newer (Debian 12, Ubuntu 22.04, RHEL/Rocky 9,
    Fedora, openSUSE Tumbleweed/Leap 16, Arch, or newer)
  - libxcb, libxkbcommon, libxkbcommon-x11, libwayland-client, the Vulkan loader
    (libvulkan.so.1) and a Vulkan driver for your GPU (install.sh warns when
    none is installed)
  - a Wayland or X11 session
  - pkexec/polkit for passwordless connect (system install only). Without
    polkit or outside an active local desktop session, Portalis falls back to
    sudo or doas and asks for a password
  - a GlobalProtect backend: globalprotect-openconnect (gpclient + gpauth) or
    the official GlobalProtect CLI (globalprotect)
  - optional: curl to check for new releases, and gdbus (from glib) to
    reconnect after sleep and resume

Distribution packages (.deb, .rpm, Arch PKGBUILD) pull the libraries in
automatically. Documentation: https://github.com/MD2SA/portalis
See docs/INSTALL.md and docs/TROUBLESHOOTING.md in the repository.
