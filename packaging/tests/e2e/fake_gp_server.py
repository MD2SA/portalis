#!/usr/bin/env python3
"""Minimal fake GlobalProtect portal and gateway for Portalis end-to-end tests."""

import argparse
import base64
import json
import os
import secrets
import signal
import ssl
import struct
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit
from xml.sax.saxutils import escape, quoteattr

USERNAME = "portalis-e2e"
PASSWORD = "portalis-e2e-pass"
CLIENT_IP = "10.99.0.2"
CLIENT_NETMASK = "255.255.255.0"
FAKE_DNS = "10.99.0.53"
FAKE_DOMAIN = "portalis.test"
FAKE_ROUTE = "10.99.0.0/24"
LOGIN_PATH = "/idp/login"
TUNNEL_PATH = "/ssl-tunnel-connect.sslvpn"
PACKET_MAGIC = b"\x1a\x2b\x3c\x4d"
DPD_RESPONSE = PACKET_MAGIC + b"\x00" * 12


class ServerState:
    def __init__(self, log_path, host, sign_in, idp):
        self.log_path = log_path
        self.sign_in = sign_in
        self.idp = idp
        self.prelogin_cookies = set()
        self.host = host
        self.lock = threading.Lock()
        self.requests = []
        self.portal_cookies = set()
        self.auth_cookies = set()
        self.tunnel_started = 0
        self.tunnel_closed = 0
        self.dpd_requests = 0
        self.data_frames = 0
        self.active_tunnels = 0
        self.write_log()

    def write_log(self):
        if not self.log_path:
            return
        data = {
            "requests": self.requests,
            "tunnels": {
                "started": self.tunnel_started,
                "closed": self.tunnel_closed,
                "dpd_requests": self.dpd_requests,
                "data_frames": self.data_frames,
                "active": self.active_tunnels,
            },
        }
        tmp = self.log_path + ".tmp"
        try:
            with open(tmp, "w", encoding="utf-8") as handle:
                json.dump(data, handle, sort_keys=True)
                handle.flush()
                os.fsync(handle.fileno())
            os.replace(tmp, self.log_path)
        except OSError:
            pass

    def record_request(self, method, path, endpoint, outcome, status):
        with self.lock:
            self.requests.append(
                {
                    "seq": len(self.requests) + 1,
                    "method": method,
                    "path": path,
                    "endpoint": endpoint,
                    "outcome": outcome,
                    "status": status,
                }
            )
            self.write_log()

    def new_portal_cookie(self):
        cookie = secrets.token_hex(16)
        with self.lock:
            self.portal_cookies.add(cookie)
        return cookie

    def valid_portal_cookie(self, cookie):
        with self.lock:
            return bool(cookie) and cookie in self.portal_cookies

    def new_prelogin_cookie(self):
        cookie = secrets.token_hex(16)
        with self.lock:
            self.prelogin_cookies.add(cookie)
        return cookie

    def valid_prelogin_cookie(self, cookie):
        with self.lock:
            return bool(cookie) and cookie in self.prelogin_cookies

    def new_auth_cookie(self):
        cookie = secrets.token_hex(16)
        with self.lock:
            self.auth_cookies.add(cookie)
        return cookie

    def valid_auth_cookie(self, cookie):
        with self.lock:
            return bool(cookie) and cookie in self.auth_cookies

    def invalidate_auth_cookie(self, cookie):
        with self.lock:
            self.auth_cookies.discard(cookie)

    def tunnel_started_event(self):
        with self.lock:
            self.tunnel_started += 1
            self.active_tunnels += 1
            self.write_log()

    def tunnel_closed_event(self):
        with self.lock:
            self.tunnel_closed += 1
            self.active_tunnels = max(0, self.active_tunnels - 1)
            self.write_log()

    def dpd_event(self):
        with self.lock:
            self.dpd_requests += 1
            self.write_log()

    def data_event(self):
        with self.lock:
            self.data_frames += 1
            self.write_log()


def first(form, key, default=""):
    values = form.get(key)
    if not values:
        return default
    return values[0]


def credentials_valid(state, form):
    user = first(form, "user")
    password = first(form, "passwd")
    portal_cookie = first(form, "portal-userauthcookie")
    if user != USERNAME:
        return False
    if state.valid_portal_cookie(portal_cookie):
        return True
    if state.sign_in == "browser":
        return state.valid_prelogin_cookie(first(form, "prelogin-cookie"))
    return password == PASSWORD


def prelogin_xml(state, host, is_gateway):
    if state.sign_in == "browser":
        return browser_prelogin_xml(host, is_gateway)
    return (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<prelogin-response>"
        "<status>Success</status>"
        "<msg></msg>"
        "<authentication-message>Enter login credentials</authentication-message>"
        "<username-label>Username</username-label>"
        "<password-label>Password</password-label>"
        "<region>US</region>"
        "<panos-version>1</panos-version>"
        "</prelogin-response>"
    )


def browser_prelogin_xml(host, is_gateway):
    """Portals redirect to the identity provider and gateways post a form, to cover both bindings."""
    login_url = f"https://{host}{LOGIN_PATH}"
    if is_gateway:
        method = "POST"
        request = (
            f"<html><body onload=\"document.forms[0].submit()\"><form method=\"post\" action={quoteattr(login_url)}>"
            "<input type=\"hidden\" name=\"SAMLRequest\" value=\"fake\"/></form></body></html>"
        )
    else:
        method = "REDIRECT"
        request = f"{login_url}?SAMLRequest=fake"
    encoded = base64.b64encode(request.encode("utf-8")).decode("ascii")
    return (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<prelogin-response>"
        "<status>Success</status>"
        "<msg></msg>"
        "<saml-auth-status>0</saml-auth-status>"
        f"<saml-auth-method>{method}</saml-auth-method>"
        "<saml-request-timeout>600</saml-request-timeout>"
        "<saml-request-id>0</saml-request-id>"
        f"<saml-request>{encoded}</saml-request>"
        "<saml-default-browser>yes</saml-default-browser>"
        "<region>US</region>"
        "</prelogin-response>"
    )


def login_page():
    return (
        "<html><body><form method=\"post\" action=\"/idp/login\">"
        "<input type=\"text\" name=\"username\"/>"
        "<input type=\"password\" name=\"password\"/>"
        "</form></body></html>"
    )


def callback_page(prelogin_cookie):
    """An empty cookie reports a sign-in that the identity provider refused."""
    if prelogin_cookie:
        result = (
            "<saml-auth-status>1</saml-auth-status>"
            f"<prelogin-cookie>{prelogin_cookie}</prelogin-cookie>"
            f"<saml-username>{USERNAME}</saml-username>"
        )
    else:
        result = "<saml-auth-status>-1</saml-auth-status>"
    encoded = base64.b64encode(f"<html>{result}</html>".encode("utf-8")).decode("ascii")
    return f"<html><body><a href=\"globalprotectcallback:{encoded}\">Continue</a></body></html>"


def portal_config_xml(state, host, portal_cookie, prelogon_cookie):
    gateway = escape(host)
    cookie = escape(portal_cookie)
    prelogon = escape(prelogon_cookie)
    return (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<policy>"
        f"<portal-name>{gateway}</portal-name>"
        "<version>6.3.3-619</version>"
        "<gateways><external><list>"
        f"<entry name=\"{gateway}\">"
        "<description>Fake Gateway</description>"
        "<priority>1</priority>"
        "<priority-rule><entry name=\"Any\"><priority>1</priority></entry></priority-rule>"
        "</entry>"
        "</list></external></gateways>"
        "<hip-collection>"
        "<hip-report-interval>3600</hip-report-interval>"
        "<collect-hip-data>no</collect-hip-data>"
        "</hip-collection>"
        f"<portal-userauthcookie>{cookie}</portal-userauthcookie>"
        f"<portal-prelogonuserauthcookie>{prelogon}</portal-prelogonuserauthcookie>"
        "<config-digest>00000000000000000000000000000000</config-digest>"
        "<allow-extend-session>no</allow-extend-session>"
        "<default-browser>no</default-browser>"
        "</policy>"
    )


def gateway_login_xml(state, host, form, auth_cookie):
    persistent = secrets.token_hex(20)
    portal_cookie = first(form, "portal-userauthcookie")
    if not portal_cookie or portal_cookie == "empty":
        portal_cookie = ""
    arguments = [
        "",
        auth_cookie,
        persistent,
        host,
        USERNAME,
        "LDAP",
        "vsys1",
        "e2e.local",
        "",
        "",
        "",
        "",
        "tunnel",
        "-1",
        "4100",
        "",
        portal_cookie,
        portal_cookie,
        "",
        "4",
        "unknown",
    ]
    rendered = "".join(f"<argument>{escape(value)}</argument>" for value in arguments)
    return (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<jnlp status=\"success\">"
        "<application-desc>"
        f"{rendered}"
        "</application-desc>"
        "</jnlp>"
    )


def gateway_config_xml(state, host):
    return (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
        "<response status=\"success\">"
        f"<ip-address>{CLIENT_IP}</ip-address>"
        f"<netmask>{CLIENT_NETMASK}</netmask>"
        "<mtu>0</mtu>"
        f"<gw-address>{escape(host)}</gw-address>"
        f"<connected-gw-ip>{escape(host)}</connected-gw-ip>"
        f"<ssl-tunnel-url>{TUNNEL_PATH}</ssl-tunnel-url>"
        "<timeout>1800</timeout>"
        "<lifetime>3600</lifetime>"
        "<disconnect-on-idle>0</disconnect-on-idle>"
        f"<dns><member>{FAKE_DNS}</member></dns>"
        f"<dns-suffix><member>{FAKE_DOMAIN}</member></dns-suffix>"
        f"<access-routes><member>{FAKE_ROUTE}</member></access-routes>"
        f"<portal>{escape(host)}</portal>"
        f"<user>{USERNAME}</user>"
        "</response>"
    )


class FakeGPHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "PortalisFakeGP"
    sys_version = ""

    def log_message(self, format_string, *args):
        return

    def handle_error(self, request, client_address):
        return

    @property
    def state(self):
        return self.server.state

    def read_body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            chunks = []
            while True:
                line = self.rfile.readline().strip()
                size = int(line.split(b";", 1)[0], 16)
                if size == 0:
                    while self.rfile.readline() not in (b"\r\n", b"\n", b""):
                        pass
                    break
                chunks.append(self.rfile.read(size))
                self.rfile.read(2)
            return b"".join(chunks)
        length = int(self.headers.get("Content-Length", "0") or "0")
        return self.rfile.read(length) if length > 0 else b""

    def send_xml(self, status, body, extra_headers=None):
        payload = body.encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "text/xml")
        self.send_header("Content-Length", str(len(payload)))
        if extra_headers:
            for name, value in extra_headers.items():
                self.send_header(name, value)
        self.end_headers()
        self.wfile.write(payload)
        self.wfile.flush()

    def send_html(self, status, body):
        payload = body.encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)
        self.wfile.flush()

    def handle_login(self, form):
        if "username" not in form:
            self.state.record_request("POST", LOGIN_PATH, "idp_page", "ok", 200)
            self.send_html(200, login_page())
            return
        accepted = (
            self.state.idp == "accept"
            and first(form, "username") == USERNAME
            and first(form, "password") == PASSWORD
        )
        outcome = "ok" if accepted else "rejected_credentials"
        self.state.record_request("POST", LOGIN_PATH, "idp_login", outcome, 200)
        self.send_html(200, callback_page(self.state.new_prelogin_cookie() if accepted else ""))

    def reject_credentials(self, endpoint, path):
        self.state.record_request("POST", path, endpoint, "rejected_credentials", 403)
        body = "<response status=\"error\"><error>Invalid username or password</error></response>"
        self.send_xml(
            403,
            body,
            {"x-private-pan-globalprotect": "Invalid username or password"},
        )

    def do_GET(self):
        parsed = urlsplit(self.path)
        path = parsed.path
        query = parse_qs(parsed.query, keep_blank_values=True)
        if path == TUNNEL_PATH:
            self.handle_tunnel(query)
            return
        if path in ("/global-protect/prelogin.esp", "/ssl-vpn/prelogin.esp"):
            endpoint = "portal_prelogin" if path.startswith("/global-protect") else "gateway_prelogin"
            host = self.headers.get("Host") or self.server.host
            self.state.record_request("GET", path, endpoint, "ok", 200)
            self.send_xml(200, prelogin_xml(self.state, host, endpoint == "gateway_prelogin"))
            return
        if path == LOGIN_PATH:
            self.state.record_request("GET", path, "idp_page", "ok", 200)
            self.send_html(200, login_page())
            return
        self.state.record_request("GET", path, "unknown", "not_found", 404)
        self.send_xml(404, "<response status=\"error\"><error>Not found</error></response>")

    def do_POST(self):
        parsed = urlsplit(self.path)
        path = parsed.path
        body = self.read_body()
        form = parse_qs(body.decode("utf-8", "replace"), keep_blank_values=True)
        host = self.headers.get("Host") or self.server.host
        if path == "/global-protect/prelogin.esp":
            self.state.record_request("POST", path, "portal_prelogin", "ok", 200)
            self.send_xml(200, prelogin_xml(self.state, host, False))
            return
        if path == "/ssl-vpn/prelogin.esp":
            self.state.record_request("POST", path, "gateway_prelogin", "ok", 200)
            self.send_xml(200, prelogin_xml(self.state, host, True))
            return
        if path == LOGIN_PATH:
            self.handle_login(form)
            return
        if path == "/global-protect/getconfig.esp":
            if not credentials_valid(self.state, form):
                self.reject_credentials("portal_getconfig", path)
                return
            portal_cookie = self.state.new_portal_cookie()
            prelogon_cookie = self.state.new_portal_cookie()
            self.state.record_request("POST", path, "portal_getconfig", "ok", 200)
            self.send_xml(200, portal_config_xml(self.state, host, portal_cookie, prelogon_cookie))
            return
        if path == "/ssl-vpn/login.esp":
            if not credentials_valid(self.state, form):
                self.reject_credentials("gateway_login", path)
                return
            auth_cookie = self.state.new_auth_cookie()
            self.state.record_request("POST", path, "gateway_login", "ok", 200)
            self.send_xml(200, gateway_login_xml(self.state, host, form, auth_cookie))
            return
        if path == "/ssl-vpn/getconfig.esp":
            auth_cookie = first(form, "authcookie")
            user = first(form, "user")
            if user != USERNAME or not self.state.valid_auth_cookie(auth_cookie):
                self.state.record_request("POST", path, "gateway_getconfig", "rejected_cookie", 403)
                self.send_xml(
                    403,
                    "<response status=\"error\"><error>Invalid authentication cookie</error></response>",
                    {"x-private-pan-globalprotect": "Invalid authentication cookie"},
                )
                return
            self.state.record_request("POST", path, "gateway_getconfig", "ok", 200)
            self.send_xml(200, gateway_config_xml(self.state, host))
            return
        if path == "/ssl-vpn/hipreportcheck.esp":
            self.state.record_request("POST", path, "hip_check", "ok", 200)
            self.send_xml(200, "<response><hip-report-needed>no</hip-report-needed><delay>0</delay></response>")
            return
        if path == "/ssl-vpn/hipreport.esp":
            self.state.record_request("POST", path, "hip_report", "ok", 200)
            self.send_xml(200, "<response status=\"success\"/>")
            return
        if path == "/ssl-vpn/logout.esp":
            auth_cookie = first(form, "authcookie")
            if auth_cookie:
                self.state.invalidate_auth_cookie(auth_cookie)
            self.state.record_request("POST", path, "logout", "ok", 200)
            self.send_xml(200, "<response status=\"success\"/>")
            return
        self.state.record_request("POST", path, "unknown", "not_found", 404)
        self.send_xml(404, "<response status=\"error\"><error>Not found</error></response>")

    def handle_tunnel(self, query):
        auth_cookie = first(query, "authcookie")
        user = first(query, "user")
        if user != USERNAME or not self.state.valid_auth_cookie(auth_cookie):
            self.state.record_request("GET", TUNNEL_PATH, "tunnel_get", "rejected_cookie", 403)
            self.send_xml(
                403,
                "<response status=\"error\"><error>Invalid authentication cookie</error></response>",
                {"x-private-pan-globalprotect": "Invalid authentication cookie"},
            )
            return
        self.state.record_request("GET", TUNNEL_PATH, "tunnel_get", "started", 101)
        self.state.tunnel_started_event()
        self.close_connection = True
        self.wfile.write(b"START_TUNNEL")
        self.wfile.flush()
        try:
            self.serve_tunnel()
        finally:
            self.state.tunnel_closed_event()

    def read_exact(self, count):
        chunks = []
        remaining = count
        while remaining > 0:
            try:
                chunk = self.rfile.read(remaining)
            except (OSError, TimeoutError):
                return None
            if not chunk:
                return None
            chunks.append(chunk)
            remaining -= len(chunk)
        return b"".join(chunks)

    def serve_tunnel(self):
        try:
            self.connection.settimeout(60)
        except OSError:
            return
        while True:
            header = self.read_exact(16)
            if header is None:
                return
            if header[:4] != PACKET_MAGIC:
                return
            ethertype, length = struct.unpack(">HH", header[4:8])
            if length > 65535:
                return
            payload = self.read_exact(length) if length else b""
            if payload is None:
                return
            if ethertype == 0 and length == 0:
                self.state.dpd_event()
                try:
                    self.wfile.write(DPD_RESPONSE)
                    self.wfile.flush()
                except (OSError, BrokenPipeError):
                    return
            else:
                self.state.data_event()


class FakeGPServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, state, context):
        self.state = state
        self.context = context
        super().__init__(address, FakeGPHandler)
        self.host = f"{address[0]}:{self.server_address[1]}"

    def get_request(self):
        sock, address = super().get_request()
        return self.context.wrap_socket(sock, server_side=True), address

    def handle_error(self, request, client_address):
        return


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cert", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--log", required=True)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--sign-in", choices=("password", "browser"), default="password")
    parser.add_argument("--idp", choices=("accept", "reject"), default="accept")
    args = parser.parse_args()

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(args.cert, args.key)
    host = args.host
    state = ServerState(args.log, host, args.sign_in, args.idp)
    server = FakeGPServer((host, args.port), state, context)
    server.host = f"{host}:{server.server_address[1]}"
    print(server.server_address[1], flush=True)

    def stop(signum, frame):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    try:
        server.serve_forever(poll_interval=0.1)
    except (KeyboardInterrupt, SystemExit):
        pass
    finally:
        with state.lock:
            state.write_log()
        server.server_close()


if __name__ == "__main__":
    main()
