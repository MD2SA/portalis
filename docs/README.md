# Portalis documentation

| Guide | For | What it covers |
|---|---|---|
| [Install](INSTALL.md) | Users | Install and uninstall on every supported distribution, backends and the in-app Install button |
| [User guide](gpui.md) | Users | Every window and setting, the configuration file and overrides |
| [Privacy](PRIVACY.md) | Users | What Portalis stores locally, what it sends to GitHub and how to remove it |
| [Troubleshooting](TROUBLESHOOTING.md) | Users | Common problems, logs and how to report a bug |
| [Architecture](ARCHITECTURE.md) | Contributors | Crates, connect flow and the helper security model |
| [Testing](TESTING.md) | Contributors | Test layers, the install matrix and manual checks |
| [Packaging](PACKAGING.md) | Packagers | Release artifacts, distribution packages and the AUR |
| [Portability](PORTABILITY.md) | Contributors | Container checks of the platform layer across distributions |

Start with the [project README](../README.md) for an overview.

## Choosing your organisation

When Home has no server address and the VPN is disconnected, **Choose your
organisation** opens Settings › Servers with the Add server dialog and the
list open. With **Add server**, the list opens when you type or select the arrow.
Choosing an organisation is optional. Search by
name, common short name, country or server address to fill the name, address,
mode and sign-in method for a listed organisation. You can still enter a
server manually, and editing the address after a pick clears the chosen
organisation's hidden settings. Portalis is not affiliated with these
organisations.

The list lives in
[`crates/portalis-core/src/organisations.toml`](../crates/portalis-core/src/organisations.toml).
See [CONTRIBUTING.md](../CONTRIBUTING.md#adding-an-organisation) to add one.
