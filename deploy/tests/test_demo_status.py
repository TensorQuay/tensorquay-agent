"""The status suite's driver (demo_status.py), against a small engine of its own on a Unix socket."""

import http.client
import json
from pathlib import Path
import socket
import socketserver
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler
from unittest.mock import patch

import demo_status as status

IMAGE = "sha256:" + "a" * 64


class Engine(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        raw = json.dumps({"Id": IMAGE, "Config": {"Labels": {status.LABEL: "18"}}}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def address_string(self):
        return "unix"

    def log_message(self, *arguments):
        pass


class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True


class StatusTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.root.chmod(0o700)
        server = Server(str(self.root / "engine.sock"), Engine)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.proxy = status.FaultyEngine(self.root / "proxy.sock", self.root / "engine.sock", IMAGE)
        self.proxy.start()
        self.addCleanup(self.proxy.stop)

    def ask(self, *paths):
        """The answers to these paths, all on one kept connection as the gateway's client keeps it."""
        connection = http.client.HTTPConnection("engine", timeout=10)
        connection.sock = socket.socket(socket.AF_UNIX)
        connection.sock.settimeout(10)
        connection.sock.connect(str(self.root / "proxy.sock"))
        self.addCleanup(connection.close)
        answers = []
        for path in paths:
            connection.request("GET", path)
            answer = connection.getresponse()
            answers.append((answer.status, json.loads(answer.read())))
        return answers

    def test_only_the_agent_s_image_is_gone_or_old_and_the_connection_goes_on(self):
        mine, other = "/v1.47/images/{}/json".format(IMAGE.replace(":", "%3A")), "/v1.47/images/other/json"
        label = lambda answer: (answer[0], answer[1]["Config"]["Labels"][status.LABEL])
        self.assertEqual(label(self.ask(mine)[0]), (200, "18"))
        self.proxy.fault = "image"
        gone, there = self.ask(mine, other)
        self.assertEqual(gone[0], 404)
        self.assertEqual(label(there), (200, "18"))
        self.proxy.fault = "old"
        old, there = self.ask(mine, other)
        self.assertEqual([label(old), label(there)], [(200, "1"), (200, "18")])

    def test_an_engine_that_is_away_answers_nothing(self):
        self.proxy.fault = "engine"
        with self.assertRaises((http.client.HTTPException, OSError)):
            self.ask("/v1.47/info")
        self.proxy.fault = status.NONE
        self.assertEqual(self.ask("/v1.47/info")[0][0], 200)

    def test_the_database_is_stopped_and_comes_back_with_the_next_request(self):
        faults = status.Faults(self.root / "markers", self.proxy, ["compose"], {})
        with patch.object(status.compose, "command") as command:
            for fault in ("database", status.NONE, "image"):
                faults.set(fault)
        self.assertEqual([call.args[0][1] for call in command.call_args_list], ["stop", "up"])
        self.assertEqual((faults.made, self.proxy.fault), (["database", "image"], "image"))
        with self.assertRaises(ValueError):
            faults.set("other")


if __name__ == "__main__":
    unittest.main()
