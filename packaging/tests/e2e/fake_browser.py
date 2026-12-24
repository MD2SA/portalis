#!/usr/bin/env python3
"""Stand-in for Firefox that signs in on the fake identity provider page.

gpauth starts it like a real browser. It follows the page, fills in the form and
opens the globalprotectcallback link through GIO, so the real desktop
handler hands the result back to gpauth.
"""

import os
import subprocess
import sys
from html.parser import HTMLParser
from urllib.parse import urlencode, urljoin
from urllib.request import Request, urlopen

USERNAME = "portalis-e2e"
PASSWORD = "portalis-e2e-pass"
CALLBACK_SCHEME = "globalprotectcallback:"
MAX_PAGES = 5
# gpauth discards the output of the browser it starts.
LOG = "/tmp/portalis-e2e-browser.log"
# Tells the browser to stay open on the login page, like a user who walks away.
IDLE_FLAG = "/tmp/portalis-e2e-browser-idle"


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.action = None
        self.fields = {}
        self.links = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "form":
            self.action = attrs.get("action", "")
        elif tag == "input" and attrs.get("name"):
            self.fields[attrs["name"]] = attrs.get("value", "")
        elif tag == "a" and attrs.get("href"):
            self.links.append(attrs["href"])


def fetch(url, form=None):
    data = urlencode(form).encode("ascii") if form is not None else None
    with urlopen(Request(url, data=data), timeout=10) as response:
        page = Page()
        page.feed(response.read().decode("utf-8"))
        return response.geturl(), page


def main():
    sys.stderr = open(LOG, "a", buffering=1, encoding="utf-8")
    url, page = fetch(sys.argv[-1])
    for _ in range(MAX_PAGES):
        callback = next((link for link in page.links if link.startswith(CALLBACK_SCHEME)), None)
        if callback:
            # Firefox and Chrome use GIO too. xdg-open cannot read the quoted Exec of gpclient 3.0.5.
            subprocess.run(["gio", "open", callback], check=True)
            return
        if page.action is None:
            sys.exit("no form or callback on the page")
        if "password" in page.fields:
            if os.path.exists(IDLE_FLAG):
                return
            page.fields.update(username=USERNAME, password=PASSWORD)
        url, page = fetch(urljoin(url, page.action), page.fields)
    sys.exit("too many pages")


if __name__ == "__main__":
    main()
