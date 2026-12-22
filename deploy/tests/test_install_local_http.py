"""INST-U-011: the installer's calls to its own gateway on this computer go straight to it: never through an HTTP proxy
from the environment (http_proxy, without 127.0.0.1 in no_proxy), and never after a redirect away from it. The whole
path runs here: the scripted host answers the commands, and the HTTP calls are real, to a stand-in gateway on
127.0.0.1 and, beside it, a recorder that answers 200 to everything as the gateway would. The recorder must see
nothing. Made-up values only; the recorder keeps the method and target of each request and whether the made-up
password was in it, never a body."""
import http.server
import json
import os
from pathlib import Path
import sys
import threading
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import ADMIN_PASSWORD, ROOT, Case, FakeSystem, install  # noqa: E402


class Server:
    """A small HTTP server on 127.0.0.1 in a thread: `answer(method, path)` gives (status, headers, JSON body)."""

    def __init__(self, answer):
        self.seen = []
        server = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def handle_one(self):
                length = int(self.headers.get("Content-Length") or 0)
                body = self.rfile.read(length) if length else b""
                server.seen.append((self.command, self.path, ADMIN_PASSWORD.encode() in body))
                status, headers, data = answer(self.command, self.path)
                text = json.dumps(data).encode()
                self.send_response(status)
                for name, value in headers.items():
                    self.send_header(name, value)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(text)))
                self.end_headers()
                self.wfile.write(text)

            do_GET = do_POST = do_CONNECT = handle_one

            def log_message(self, *args):
                pass

        self.http = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.http.server_address[1]
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def close(self):
        self.http.shutdown()
        self.http.server_close()


def as_the_gateway(method, path):
    """What a new gateway answers: ready, an administrator still to create, created."""
    target = path.split("://", 1)[-1].split("/", 1)[-1]
    if target.startswith("api/v1/auth/setup"):
        return 200, {}, {"required": True}
    if target.startswith("api/v1/auth/bootstrap"):
        return 201, {}, {}
    return 200, {}, {"checks": {}}


class RealHttp(FakeSystem):
    """The scripted host, with the installer's own HTTP client for its calls to the gateway."""

    def __init__(self, **options):
        super().__init__(**options)
        self.real = install.HostSystem(ROOT)

    def http(self, method, url, *, body=None, headers=None, timeout=None):
        self.requests.append((method, url, body, dict(headers or {})))
        return self.real.http(method, url, body=body, headers=headers, timeout=timeout)


class LocalCalls(Case):
    def setUp(self):
        super().setUp()
        self.recorder = Server(as_the_gateway)
        self.addCleanup(self.recorder.close)
        proxy = "http://127.0.0.1:{}".format(self.recorder.port)
        environment = {name: value for name, value in os.environ.items() if name.lower() != "no_proxy"}
        environment.update(http_proxy=proxy, HTTP_PROXY=proxy, https_proxy=proxy, HTTPS_PROXY=proxy)
        patched = mock.patch.dict(os.environ, environment, clear=True)
        patched.start()
        self.addCleanup(patched.stop)

    def install_against(self, gateway):
        self.addCleanup(gateway.close)
        port = str(gateway.port)
        return self.run_installer(self.yes("--port", port, "--address", "http://localhost:" + port),
                                  system=RealHttp())

    def test_a_proxy_in_the_environment_is_never_used_for_the_gateway(self):
        gateway = Server(as_the_gateway)
        code, out, _ = self.install_against(gateway)
        self.assertEqual(self.recorder.seen, [], "the proxy was asked")
        self.assertEqual(code, 0, out.text)
        self.assertIn(("POST", "/api/v1/auth/bootstrap", True), gateway.seen)

    def test_a_redirect_away_from_the_gateway_is_never_followed(self):
        away = "http://127.0.0.1:{}/elsewhere".format(self.recorder.port)

        def redirecting(method, path):
            if path.startswith(("/readyz", "/api/v1/auth/setup")):
                return 302, {"Location": away}, {}
            return as_the_gateway(method, path)

        with mock.patch.dict(os.environ, {"no_proxy": "*", "NO_PROXY": "*"}):
            code, out, _ = self.install_against(Server(redirecting))
        self.assertEqual(self.recorder.seen, [], "a redirect was followed")
        self.assertNotEqual(code, 0, out.text)


if __name__ == "__main__":
    unittest.main()
