portalis - unofficial GlobalProtect VPN desktop client (prebuilt, x86_64, glibc)
==========================================================================

Not affiliated with Palo Alto Networks.

Contents
  bin/portalis                 the desktop app
  libexec/portalis/            passwordless sudo helper (system install only)
  share/applications/        desktop entry (portalis.desktop)
  share/icons/hicolor/       icons (SVG and PNG)
  share/polkit-1/actions/    polkit policy (system install only)
  install.sh                 copies the files above into place
  LICENSE*                   MIT (app), OFL-1.1 (Inter font), ISC (Lucide icons)

Install
  sudo ./install.sh              # /usr/local
  ./install.sh --user            # ~/.local
  ./install.sh --prefix DIR      # DIR/bin, DIR/share
  ./install.sh --uninstall [--user | --prefix DIR]

Runtime requirements (not installed by this script)
  - x86_64 Linux with glibc 2.39 or newer (Debian 13, Ubuntu 24.04, Fedora 40,
    openSUSE Tumbleweed/Leap 16, Arch, or newer)
  - libxcb, libxkbcommon, libxkbcommon-x11, libwayland-client, the Vulkan loader
    (libvulkan.so.1) and a Vulkan driver for your GPU
  - a Wayland or X11 session
  - a GlobalProtect backend: globalprotect-openconnect (gpclient + gpauth) or
    the official GlobalProtect CLI (globalprotect)

Distribution packages (.deb, .rpm, Arch PKGBUILD) pull the libraries in
automatically. Documentation: https://github.com/MD2SA/portalis
