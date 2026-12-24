#!/usr/bin/env python3
"""End-to-end scenarios that use the Portalis window like a person does."""

import json
import os
import subprocess
import sys
import tempfile
import traceback
from pathlib import Path

from app_window import HOME_TITLE, SETTINGS_TITLE, App, wait_for

USERNAME = "portalis-e2e"
PASSWORD = "portalis-e2e-pass"
TLS = Path(os.environ["PORTALIS_E2E_TLS_DIR"])
LOGS = Path(os.environ["PORTALIS_E2E_LOG_DIR"])
FAKE_SERVER = Path(__file__).resolve().parent.parent / "fake_gp_server.py"
CLICKABLE_ROLES = {"button", "push button", "link", "text", "entry", "combo box", "radio button"}
# Tiling window managers ignore the minimum size the app asks for.
NARROW = (640, 860)


class FakeServer:
    def __init__(self, name, sign_in):
        self.log = LOGS / f"{name}-fake-server.json"
        self.process = subprocess.Popen(
            [
                sys.executable, "-u", FAKE_SERVER,
                "--cert", TLS / "server.crt", "--key", TLS / "server.key",
                "--log", self.log, "--sign-in", sign_in,
            ],
            stdout=subprocess.PIPE,
            text=True,
        )  # fmt: skip
        self.address = f"127.0.0.1:{int(self.process.stdout.readline())}"

    def count(self, endpoint, outcome):
        requests = json.loads(self.log.read_text(encoding="utf-8"))["requests"]
        return sum(r["endpoint"] == endpoint and r["outcome"] == outcome for r in requests)

    def stop(self):
        self.process.terminate()
        self.process.wait()


def tunnel_exists():
    return any(Path("/sys/class/net").glob("tun*"))


def assert_nothing_cut_off(window):
    """Checks the sides only, because pages scroll up and down."""
    cut = [
        f"{role} {name!r} {window.bounds(node)}"
        for role, name, node in window.controls()
        if role in CLICKABLE_ROLES and name and window.cut_off_sideways(node)
    ]
    assert not cut, f"cut off in the {window.size()} window:\n" + "\n".join(cut)


def wait_connected(home):
    home.wait("VPN status: Connected", timeout=40)
    assert tunnel_exists(), "the window says Connected without a tunnel"


def disconnect(home):
    home.click("Connected. Disconnect")
    home.wait("VPN status: Disconnected", timeout=20)
    wait_for("the tunnel to close", lambda: not tunnel_exists())


def scenario_gui_browser_connect(start):
    """First use: type an address, connect, sign in with the browser, disconnect."""
    server = start.server("browser")
    app = start.app()
    home = app.window(HOME_TITLE)

    home.click("Server address")
    home.type(server.address)
    home.key("Return")
    home.click("Disconnected. Connect")
    wait_connected(home)
    assert server.count("idp_login", "ok") == 1

    disconnect(home)
    app.assert_running()


def scenario_gui_password_connect(start):
    """A wrong password can be corrected, then the VPN connects."""
    server = start.server("password")
    app = start.app(
        f"""active = "Test VPN"

[[profiles]]
name = "Test VPN"
portal = "{server.address}"
username = "{USERNAME}"

[profiles.options]
auth_method = "password"
"""
    )
    home = app.window(HOME_TITLE)

    home.click("Disconnected. Connect")
    home.wait("VPN password")
    home.type("wrong")
    home.click("Sign in")
    home.wait("VPN status: Error", timeout=40)
    assert not tunnel_exists()

    # The error message covers the round button.
    home.click("Retry")
    home.wait("VPN password")
    home.type(PASSWORD)
    home.click("Sign in")
    wait_connected(home)

    disconnect(home)
    assert PASSWORD not in app.config()
    assert PASSWORD not in app.output()


def scenario_gui_servers(start):
    """Add an organisation, save it, close the message, then delete the only server."""
    app = start.app()
    app.window(HOME_TITLE).click("Open Settings")
    settings = app.window(SETTINGS_TITLE)

    settings.click("Servers")
    settings.click("Add server")
    settings.click("Search organisations")
    settings.type("iscte")
    settings.wait("Organisations")
    settings.key("Return")
    settings.click("Add server", last=True)
    settings.click("User")
    assert_nothing_cut_off(settings)
    settings.type(USERNAME)
    settings.click("Save changes")
    settings.wait("Saved 'Iscte*")
    settings.click("Close")
    settings.wait_gone("Saved 'Iscte*", timeout=3)
    assert "vpn.iscte-iul.pt" in app.config()
    assert USERNAME in app.config()

    settings.resize(*NARROW)
    assert_nothing_cut_off(settings)
    settings.click("Back to servers")
    settings.wait("Active. Iscte*")
    assert_nothing_cut_off(settings)

    settings.click("Active. Iscte*")
    settings.click("Delete server")
    settings.wait("Delete server 'Iscte*")
    assert_nothing_cut_off(settings)
    settings.click("Delete server", last=True)
    settings.wait("Deleted 'Iscte*")
    assert_nothing_cut_off(settings)
    wait_for("the server to leave the config", lambda: "vpn.iscte-iul.pt" not in app.config())
    settings.wait_gone("Deleted 'Iscte*", timeout=15)
    app.assert_running()


class Start:
    """Starts what a scenario needs and stops it afterwards."""

    def __init__(self, name):
        self.name = name
        self.running = []

    def server(self, sign_in):
        server = FakeServer(self.name, sign_in)
        self.running.append(server)
        return server

    def app(self, config=None):
        app = App(tempfile.mkdtemp(prefix="portalis-e2e-"), config)
        self.running.append(app)
        return app

    def stop(self):
        for item in reversed(self.running):
            item.stop()


def main():
    name = sys.argv[1]
    start = Start(name)
    try:
        globals()[name](start)
    except Exception:
        traceback.print_exc()
        subprocess.run(["import", "-window", "root", LOGS / f"{name}.png"], check=False)
        for item in start.running:
            if isinstance(item, App):
                print(f"--- app output ---\n{item.output()}")
        return 1
    finally:
        start.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
