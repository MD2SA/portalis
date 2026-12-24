"""Drives the real Portalis window: finds controls by accessible name, clicks with the mouse."""

import os
import subprocess
import time
from pathlib import Path

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib  # noqa: E402

HOME_TITLE = "portalis"
SETTINGS_TITLE = "portalis Settings"
MAX_CHILDREN = 400


def xdotool(*args):
    return subprocess.run(
        ["xdotool", *map(str, args)], check=True, capture_output=True, text=True, timeout=15
    ).stdout


def wait_for(what, check, timeout=10):
    deadline = time.monotonic() + timeout
    while True:
        result = check()
        if result:
            return result
        if time.monotonic() > deadline:
            raise AssertionError(f"timed out after {timeout}s waiting for {what}")
        time.sleep(0.1)


def enable_accessibility():
    """Apps publish their controls only while the session says a screen reader may need them."""
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    bus.call_sync(
        "org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set",
        GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", True))),
        None, Gio.DBusCallFlags.NONE, 5000,
    )  # fmt: skip


class AppWindow:
    """One window of the running app."""

    def __init__(self, title):
        self.title = title
        self.id = wait_for(f"window {title!r}", self._find_id, timeout=30)
        # Nothing manages focus on the bare X server. xdotool --sync stalls when nothing changes.
        xdotool("windowfocus", self.id)
        wait_for(f"focus on {title!r}", lambda: xdotool("getwindowfocus").strip() == self.id)

    def _find_id(self):
        found = subprocess.run(
            ["xdotool", "search", "--onlyvisible", "--name", f"^{self.title}$"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout.split()
        return found[0] if found else None

    def size(self):
        lines = xdotool("getwindowgeometry", "--shell", self.id).splitlines()
        values = dict(line.split("=", 1) for line in lines if "=" in line)
        return int(values["WIDTH"]), int(values["HEIGHT"])

    def position(self):
        lines = xdotool("getwindowgeometry", "--shell", self.id).splitlines()
        values = dict(line.split("=", 1) for line in lines if "=" in line)
        return int(values["X"]), int(values["Y"])

    def resize(self, width, height):
        xdotool("windowsize", self.id, width, height)
        wait_for(f"{self.title!r} at {width}x{height}", lambda: self.size() == (width, height))
        time.sleep(0.3)

    def _root(self):
        desktop = Atspi.get_desktop(0)
        for app_index in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(app_index)
            if app is None:
                continue
            app.clear_cache()
            for index in range(app.get_child_count()):
                frame = app.get_child_at_index(index)
                if frame is not None and frame.get_name() == self.title:
                    return frame
        return None

    def controls(self):
        """Every node of the window as (role, name, node)."""
        found = []

        def walk(node):
            found.append((node.get_role_name(), node.get_name() or "", node))
            for index in range(min(node.get_child_count(), MAX_CHILDREN)):
                child = node.get_child_at_index(index)
                if child is not None:
                    walk(child)

        try:
            root = self._root()
            if root is not None:
                walk(root)
        except GLib.Error:
            # The tree changed while it was read. Callers poll again.
            return []
        return found

    def find(self, name, last=False):
        """Finds a control. A trailing * matches the start, last picks the topmost dialog."""
        matches = [
            node
            for _, found, node in self.controls()
            if found == name or (name.endswith("*") and found.startswith(name[:-1]))
        ]
        return matches[-1 if last else 0] if matches else None

    def wait(self, name, timeout=10):
        try:
            return wait_for(repr(name), lambda: self.find(name), timeout)
        except AssertionError as error:
            raise AssertionError(f"{error}\nwindow {self.title!r} shows:\n{self.describe()}") from None

    def wait_gone(self, name, timeout=10):
        wait_for(f"{name!r} to disappear", lambda: self.controls() and not self.find(name), timeout)

    def bounds(self, node):
        rect = node.get_extents(Atspi.CoordType.WINDOW)
        return rect.x, rect.y, rect.width, rect.height

    def cut_off_sideways(self, node):
        x, _, width, _ = self.bounds(node)
        return x < 0 or width <= 0 or x + width > self.size()[0] + 1

    def cut_off(self, node):
        _, y, _, height = self.bounds(node)
        return self.cut_off_sideways(node) or y < 0 or y + height > self.size()[1] + 1

    def click(self, name, last=False):
        self.wait(name)
        time.sleep(0.2)
        node = self.find(name, last)
        assert not self.cut_off(node), (
            f"{name!r} is outside the {self.size()} window: {self.bounds(node)}"
        )
        x, y, w, h = self.bounds(node)
        left, top = self.position()
        xdotool("mousemove", left + x + w // 2, top + y + h // 2)
        time.sleep(0.1)
        xdotool("click", 1)

    def type(self, text):
        xdotool("type", "--delay", 20, text)

    def key(self, *names):
        xdotool("key", *names)

    def describe(self):
        return "\n".join(
            f"  {role} {name!r} {self.bounds(node)}" for role, name, node in self.controls() if name
        )


class App:
    """The app process with its own home folder."""

    def __init__(self, home, config=None):
        self.home = Path(home)
        self.config_path = self.home / ".config/portalis/config.toml"
        if config is not None:
            self.config_path.parent.mkdir(parents=True)
            self.config_path.write_text(config, encoding="utf-8")
        enable_accessibility()
        self.log = open(self.home / "app.log", "w", encoding="utf-8")
        self.process = subprocess.Popen(
            [os.environ["PORTALIS_E2E_APP"]],
            env={
                **os.environ,
                "HOME": str(self.home),
                "XDG_CONFIG_HOME": str(self.home / ".config"),
                "XDG_CACHE_HOME": str(self.home / ".cache"),
                "XDG_DATA_HOME": str(self.home / ".local/share"),
            },
            stdout=self.log,
            stderr=subprocess.STDOUT,
        )

    def window(self, title):
        window = AppWindow(title)
        self.assert_running()
        return window

    def assert_running(self):
        assert self.process.poll() is None, f"the app closed:\n{self.output()}"

    def output(self):
        return (self.home / "app.log").read_text(encoding="utf-8")

    def config(self):
        return self.config_path.read_text(encoding="utf-8")

    def stop(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.log.close()
