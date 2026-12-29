"""WEB-E2E-310 to 313: Settings › Status while something is broken, on the real stack. The gateway reaches the engine
through a proxy (engine_proxy.py) that, on the spec's request, is away, knows the agent's image no more, or gives it the
label of an earlier version; the database is really stopped. Nothing on the shared engine is changed."""

import http.client
import json
import os
from pathlib import Path
import re
import socket
import tempfile
import threading
import time
from urllib.parse import unquote

import compose
from demo_task_page_recovery import scale
from engine_proxy import EngineProxy

WANTED, SET, FAILED = "fault-wanted", "fault-set", "fault-failed"
FAULTS = ("engine", "image", "old", "database")
NONE = "none"
LABEL = "org.tensorquay.protocol-revision"
INSPECT = re.compile(r"^(?:/v[\d.]+)?/images/(.+)/json$")

_proxy = None
_faults = None


def reply(status, body):
    raw = json.dumps(body).encode()
    return ("HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n".format(status, len(raw))
            .encode() + raw)


class FaultyEngine(EngineProxy):
    """The engine as the gateway sees it, with one fault at a time."""

    def __init__(self, listen, upstream, image):
        super().__init__(listen, upstream)
        self.image, self.fault = image, NONE

    def answer(self, request):
        if self.fault == "engine":
            raise ConnectionResetError("the engine is away")
        asked = INSPECT.match(request.path)
        if request.method != "GET" or not asked or unquote(asked.group(1)) != self.image:
            return None
        if self.fault == "image":
            return reply("404 Not Found", {"message": "No such image: " + self.image})
        if self.fault == "old":
            found = self.inspect(request.path)
            found["Config"]["Labels"][LABEL] = "1"
            return reply("200 OK", found)
        return None

    def inspect(self, path):
        """The engine's own answer, over a connection of its own."""
        connection = http.client.HTTPConnection("engine", timeout=30)
        connection.sock = socket.socket(socket.AF_UNIX)
        try:
            connection.sock.settimeout(30)
            connection.sock.connect(str(self.upstream))
            connection.request("GET", path, headers={"Connection": "close"})
            answer = connection.getresponse()
            if answer.status != 200:
                raise OSError("the engine answered {} for the agent's image".format(answer.status))
            return json.loads(answer.read())
        finally:
            connection.close()


def configure(directory, env, image):
    """The gateway's engine socket is the proxy's, in a directory only this user can enter."""
    global _proxy
    upstream = env.get("TQA_DOCKER_SOCKET") or env.get("DOCKER_HOST", "").removeprefix("unix://")
    if not upstream.startswith("/"):
        raise ValueError("TQA_DOCKER_SOCKET or DOCKER_HOST must name the engine's socket")
    private = directory.parent / "engine"
    private.mkdir(mode=0o700)
    _proxy = FaultyEngine(private / "proxy.sock", upstream, image)
    _proxy.start()
    env["TQA_DOCKER_SOCKET"] = str(private / "proxy.sock")


def stop():
    if _proxy is not None:
        _proxy.stop()


class Faults:
    """Sets the fault the spec asks for in `fault-wanted` ("none" mends everything), then writes `fault-set`."""

    def __init__(self, markers, proxy, configuration, env):
        self.markers, self.proxy = Path(markers), proxy
        self.configuration, self.env = configuration, env
        self.ended = threading.Event()
        self.made, self.outcome, self.database_away = [], None, False
        self.thread = threading.Thread(target=self.run, name="status-faults", daemon=True)

    def start(self):
        self.markers.mkdir(mode=0o700, exist_ok=True)
        self.thread.start()
        return self

    def run(self):
        deadline = time.monotonic() + 1800 * scale(self.env)
        wanted = self.markers / WANTED
        while not self.ended.wait(0.2) and time.monotonic() < deadline:
            if not wanted.exists():
                continue
            try:
                fault = wanted.read_text().strip()
                self.set(fault)
                wanted.unlink()
                self.mark(SET, fault)
            except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
                self.outcome = "the fault could not be set: {}".format(compose.redact(str(error), self.env))
                self.mark(FAILED, self.outcome)
                return

    def set(self, fault):
        if fault not in FAULTS + (NONE,):
            raise ValueError("unknown fault {!r}".format(fault))
        self.proxy.fault = fault if fault in ("engine", "image", "old") else NONE
        if fault == "database":
            compose.command(self.configuration + ["stop", "postgres"], self.env, timeout=120)
            self.database_away = True
        elif self.database_away:
            compose.command(self.configuration + ["up", "-d", "--no-build", "--no-recreate", "--wait", "--wait-timeout",
                                                  "60", "postgres"], self.env, timeout=120)
            self.database_away = False
        if fault != NONE:
            self.made.append(fault)

    def mark(self, name, text):
        """Whole or not at all: the spec waits for the file to exist and then reads it."""
        partial = self.markers / (name + ".partial")
        partial.write_text(text)
        os.replace(partial, self.markers / name)

    def finish(self):
        self.ended.set()
        self.thread.join(timeout=10)
        return self


def start(configuration, env):
    global _faults
    markers = Path(tempfile.mkdtemp(prefix="tqa-status-")) / "markers"
    env["TQA_STATUS_MARKERS"] = str(markers)
    _faults = Faults(markers, _proxy, configuration, env).start()


def verify_result(env):
    faults = _faults.finish()
    assert faults.outcome is None and sorted(faults.made) == sorted(FAULTS), "Faults made: {}: {}".format(
        faults.made, faults.outcome)
    print("Status: the engine away, the agent's image gone and too old, and the database away were each said as what "
          "they are", flush=True)
