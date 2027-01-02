"""PERF-021: idle streams. 16 conversations each run one short task, then sit idle with their runtime links open while
64 SSE clients (4 a conversation) stay connected, for one hour. Every 60 s the gateway's cgroup CPU, RSS, open file
descriptors and database connections are sampled; each client counts its keep-alives and bytes.
- Keep-alive cost: the gateway's CPU per minute (p50, p99) and per hour, and bytes per stream per minute, after a
  5-minute warm-up.
- No growth: SOAK-001's rule (soak_growth.judge_metric) scaled to the hour, the 5-minute warm-up left out: RSS and
  the fds other than DB connections under 5 % (the median of the 10 minutes after the warm-up against the last 10's,
  and the slope projected over an hour); the gateway's DB connections within the pool and not stuck at its maximum
  (its floor test needs a 12 h lifetime, so an hour doesn't judge it).
- Every stream still open and kept alive at the end; every runtime link the same session (the sandboxes and the
  gateway unchanged).
- Beside them, the same hour (GW-I-460): one of the 16 tasks is a Desktop task and its screen is open, looked at; one
  web preview's link is open, loaded every 5 minutes, since a link nobody loads ends after 15 by design; and a colleague
  has a stream of their own. At the end the screen still draws and the link still answers. Then the person signs out:
  within 10 s all their streams end, the screen closes with 4401 and the link answers 404, and the colleague's stream
  goes on.
Run from the repository root, with no other stack running on the host (it holds the stack for about 70 minutes);
TQA_DESKTOP_TEST_IMAGE names the Desktop image under test:
    TQA_DOCKER_TESTS=1 python3 deploy/tests/perf_idle.py
`--minutes 4` first, on new images: a rehearsal of the whole run with shorter windows (a sample every 10 s, the preview
loaded every minute, keep-alives every 5 s). It finds the run's own faults early and is never evidence: growth isn't
judged, and its result is kept as PERF-021-rehearsal, never with the verdict `pass`.
"""
import argparse
import base64
import dataclasses
import http.client
import http.cookiejar
import json
import os
import re
import secrets
import socket
import struct
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path
from types import SimpleNamespace

import compose
import perf_common
from perf_concurrency import Cgroup, Client, sandbox_budget
from perf_start import StartStack, last_seq
from soak_stack import cleanup_actions
from soak_audit import AuditError, require
from soak_growth import LIMIT, judge_metric

__all__ = ["AuditError", "growth", "keepalive_cost", "link_faults", "sign_out_faults", "stream_faults",
           "verdict"]

MINUTE = 60
DURATION = 3600
WARM_UP = 5 * MINUTE
CONVERSATIONS, CLIENTS_PER_CONVERSATION = 16, 4
KEEPALIVE = 15  # the gateway's default stream_keepalive, seconds
KEEPALIVE_SLACK = 10  # keep-alives a stream may be short over the hour, for timer drift
IDLE_SECONDS = DURATION + 30 * MINUTE  # the sandboxes' idle window outlasts the measurement
FINISH_WITHIN = 300
PREVIEW_EVERY = 5 * MINUTE  # between loads of the preview's link; the gateway ends one unused for 15
SCREEN_OPENS_WITHIN = 60  # the gateway waits 35 s for the sandbox's end of a screen
SIGNED_OUT_WITHIN = 10  # GW-I-460: what a person has open ends within this many seconds of their sign-out
SIGNED_OUT = [4401, "unauthorized"]
MAX_FRAME = 16 * 1024 * 1024
PREVIEW_PAGE = b"<!doctype html><html><head><title>Idle</title></head><body>A preview</body></html>"
GROWTH_METRICS = ("gateway_rss_bytes", "open_fds", "database_connections")
GROWTH_RULE = {"warm_up": WARM_UP, "window": 10 * MINUTE, "min_lifetime": 50 * MINUTE, "horizon": DURATION}


@dataclasses.dataclass(frozen=True)
class Times:
    """A run's lengths in seconds: the hour's own, or a rehearsal's."""
    duration: int = DURATION
    warm_up: int = WARM_UP
    sample_every: int = MINUTE
    keepalive: int = KEEPALIVE
    preview_every: int = PREVIEW_EVERY
    rehearsal: bool = False

    @property
    def growth_rule(self):
        return dict(GROWTH_RULE) if not self.rehearsal else {
            "warm_up": self.warm_up, "window": self.warm_up, "min_lifetime": 2 * self.warm_up,
            "horizon": self.duration}

    @property
    def suffix(self):
        return "-rehearsal" if self.rehearsal else ""

    @property
    def identity(self):
        return "PERF-021" + self.suffix


HOUR = Times()


def rehearsal(minutes):
    """The whole run in `minutes`: every step of the hour, none of its evidence."""
    require(3 <= minutes <= 15, "a rehearsal takes 3 to 15 minutes")
    return Times(minutes * MINUTE, warm_up=MINUTE, sample_every=10, keepalive=5, preview_every=MINUTE, rehearsal=True)


def arguments(argv=None):
    parser = argparse.ArgumentParser(description="PERF-021: an hour of idle streams, a screen and a preview")
    parser.add_argument("--minutes", type=int, choices=range(3, 16), metavar="3-15",
                        help="a rehearsal this long instead of the hour; never evidence")
    minutes = parser.parse_args(argv).minutes
    return HOUR if minutes is None else rehearsal(minutes)


def settled(samples, times=HOUR):
    """The samples from the end of the warm-up on."""
    start = samples[0]["at"]
    return [sample for sample in samples if sample["at"] >= start + times.warm_up]


def cpu_seconds_per_minute(samples):
    """The gateway's CPU seconds in each interval between samples, scaled to one minute."""
    rates = []
    for before, after in zip(samples, samples[1:]):
        seconds = after["at"] - before["at"]
        require(seconds > 0, "CPU samples out of order")
        rates.append((after["usage_usec"] - before["usage_usec"]) / 1e6 / seconds * MINUTE)
    return rates


def keepalive_cost(samples, streams, times=HOUR):
    """What keeping the streams and links alive costs the gateway, after the warm-up."""
    steady = settled(samples, times)
    require(len(steady) >= 11, "fewer than 10 intervals measured after the warm-up")
    per_minute = cpu_seconds_per_minute(steady)
    seconds = steady[-1]["at"] - steady[0]["at"]
    cpu_seconds = (steady[-1]["usage_usec"] - steady[0]["usage_usec"]) / 1e6
    bytes_per_minute = [item["bytes"] / item["seconds"] * MINUTE for item in streams if item["seconds"] > 0]
    require(bytes_per_minute, "no stream measured")
    return {"minutes": len(per_minute),
            "cpu_seconds_per_minute_p50": perf_common.percentile(per_minute, 50),
            "cpu_seconds_per_minute_p99": perf_common.percentile(per_minute, 99),
            "cpu_seconds_per_hour": cpu_seconds / seconds * 3600,
            "bytes_per_stream_per_minute_p50": perf_common.percentile(bytes_per_minute, 50),
            "bytes_per_stream_per_minute_max": max(bytes_per_minute)}


def stream_faults(streams, times=HOUR):
    """Each client stream that failed, closed early, went silent or missed keep-alives, in plain words. Events on an
    idle stream are recorded by the harness, not faults."""
    faults = []
    for number, item in enumerate(streams, 1):
        name = "stream {} (conversation {})".format(number, item["conversation"])
        if item["failure"]:
            faults.append("{} failed: {}".format(name, item["failure"]))
            continue
        if not item["open_at_end"]:
            faults.append("{} closed after {:.0f} s of {}".format(name, item["seconds"], times.duration))
        if item["longest_silence"] > 2 * times.keepalive:
            faults.append("{} was silent for {:.0f} s (keep-alive every {} s)".format(
                name, item["longest_silence"], times.keepalive))
        expected = int(item["seconds"] // times.keepalive) - KEEPALIVE_SLACK
        if item["keepalives"] < expected:
            faults.append("{} got {} keep-alives in {:.0f} s (expected at least {})".format(
                name, item["keepalives"], item["seconds"], expected))
    return faults


def link_faults(before, after):
    """The runtime links stayed up: the gateway never restarted and every conversation kept its sandbox."""
    faults = []
    if before["gateway_started"] != after["gateway_started"]:
        faults.append("the gateway restarted during the hour")
    for conversation, sandbox in sorted(before["sandboxes"].items()):
        now = after["sandboxes"].get(conversation)
        if now is None:
            faults.append("conversation {}'s sandbox is gone: its runtime link did not stay up".format(conversation))
        elif now != sandbox:
            faults.append("conversation {}'s sandbox changed ({} -> {}): its runtime link did not stay up".format(
                conversation, sandbox, now))
    return faults


def sign_out_faults(record):
    """What didn't end with the person's sign-out, ended before it, or ended with it though it is somebody else's."""
    faults = []
    ends = [("stream {}".format(number), after) for number, after in enumerate(record["streams"], 1)]
    ends += [("the Desktop's screen", record["screen"]), ("the preview's link", record["preview"])]
    for name, after in ends:
        if after is None:
            faults.append("{} was still open {} s after the sign-out".format(name, SIGNED_OUT_WITHIN))
        elif after < 0:
            faults.append("{} ended {:.1f} s before the sign-out".format(name, -after))
        elif after > SIGNED_OUT_WITHIN:
            faults.append("{} ended {:.1f} s after the sign-out, not within {}".format(name, after, SIGNED_OUT_WITHIN))
    if record["screen"] is not None and record["screen_closed"] != SIGNED_OUT:
        faults.append("the Desktop's screen closed with {}, not {}".format(record["screen_closed"], SIGNED_OUT))
    if not record["colleague_goes_on"]:
        faults.append("the colleague's stream did not go on after another person's sign-out")
    return faults


def growth(samples, times=HOUR):
    """M5's rule over the hour (GROWTH_RULE), each metric by its own (SOAK-001): RSS and the fds other than DB
    connections under 5 %; the gateway's connections within the pool, not stuck at it (the floor, a 12 h test, isn't
    judged on an hour). One lifetime, since a restart is already a link fault. A rehearsal reckons it and judges
    nothing: minutes say nothing about growth."""
    results = {metric: judge_metric(samples, metric, private=False, **times.growth_rule)
               for metric in GROWTH_METRICS}
    if times.rehearsal:
        return {"passed": None, "metrics": results, "reason": "growth isn't judged in a rehearsal"}
    if any(result is None for result in results.values()):
        return {"passed": False, "metrics": results,
                "reason": "growth not judged: under {} minutes sampled".format(GROWTH_RULE["min_lifetime"] // MINUTE)}
    over = [metric for metric, result in results.items() if not result["passed"]]
    return {"passed": not over, "metrics": results,
            "reason": "over its limit in the hour: {}".format(", ".join(over)) if over
            else "every metric within its limit in the hour"}


def verdict(growth_result, faults_in_streams, faults_in_links):
    """Pass with no stream or link fault and no growth; otherwise every reason, streams first."""
    reasons = list(faults_in_streams) + list(faults_in_links)
    if growth_result["passed"] is False:
        reasons.append(growth_result["reason"])
    return ("fail" if reasons else "pass"), reasons


def idle_settings(text, times=HOUR):
    """gateway.toml admitting every conversation at once, with an idle window longer than the run; a rehearsal's
    shorter keep-alive goes first, since a top-level key after a table header would belong to that table."""
    text = sandbox_budget(text, CONVERSATIONS)
    require(text.count("[sandbox]\n") == 1 and text.count("idle_seconds=") <= 1, "unexpected [sandbox] section")
    # The start stack writes the returning task's short window (perf_start); the hour's idle streams need this one.
    text = re.sub(r"(?m)^idle_seconds=\d+\n", "", text)
    text = text.replace("[sandbox]\n", "[sandbox]\nidle_seconds={}\n".format(IDLE_SECONDS), 1)
    if times.keepalive == KEEPALIVE:
        return text
    require("stream_keepalive" not in text, "gateway.toml already sets stream_keepalive")
    return "stream_keepalive={}\n".format(times.keepalive) + text


class IdleStack(StartStack):
    """The soak stack's installation with 16 sandboxes admitted and kept through the hour."""
    times = HOUR

    def configure(self, rehearsal):
        super().configure(rehearsal)
        config = self.directory / "gateway.toml"
        compose.write(config, idle_settings(config.read_text(), self.times))


def sign_of_life(line):
    """Whether `line` is a quiet stream's: the event `alive` since 18.7.1, a comment before."""
    return line.startswith(b":") or line.strip() == b"event: alive"


class IdleClient(threading.Thread):
    """One idle SSE client from the conversation's last event: counts the signs of life, bytes, data records (the
    stream's session.ready among them) and the longest silence, raw, since the stack's SSE decoder drops them.
    `stopping` ends the measurement; with `follow` it then reads on, to say when the gateway ended the stream."""
    def __init__(self, stack, conversation, after, follow=False, times=HOUR):
        super().__init__(daemon=True)
        self.stack, self.conversation, self.after = stack, conversation, after
        self.stopping, self.connected, self.rested = threading.Event(), threading.Event(), threading.Event()
        self.follow, self.times, self.later, self.ended_at = follow, times, 0, None
        self.keepalives = self.bytes = self.events = 0
        self.longest_silence, self.seconds, self.open_at_end, self.failure = 0.0, 0.0, False, None

    def run(self):
        address = urllib.parse.urlsplit(self.stack.origin)
        connection = http.client.HTTPConnection(address.hostname, address.port, timeout=4 * self.times.keepalive)
        started = time.monotonic()
        try:
            connection.request("GET", "/api/v1/conversations/{}/events?stream=1&protocol=1".format(self.conversation),
                               headers={"Cookie": self.stack.cookie, "Origin": self.stack.origin,
                                        "Accept": "text/event-stream", "Last-Event-ID": str(self.after)})
            response = connection.getresponse()
            require(response.status == 200, "the event stream was refused ({})".format(response.status))
            self.connected.set()
            last = time.monotonic()
            while not self.stopping.is_set():
                line = response.readline(65_537)
                now = time.monotonic()
                require(bool(line), "the stream ended")
                self.longest_silence = max(self.longest_silence, now - last)
                last, self.bytes = now, self.bytes + len(line)
                if sign_of_life(line):
                    self.keepalives += 1
                elif line.strip() == b'data: {"type":"alive"}':
                    pass
                elif line.startswith(b"data:"):
                    self.events += 1
            self.open_at_end, self.seconds = True, time.monotonic() - started
            self.rested.set()
            if self.follow:
                self.read_on(response)
        except BaseException as error:
            self.failure = str(error) or type(error).__name__
        finally:
            if not self.open_at_end:
                self.seconds = time.monotonic() - started
            self.rested.set()
            connection.close()

    def read_on(self, response):
        """After the measurement: counts the keep-alives that still come (`later`) until the stream ends."""
        try:
            while line := response.readline(65_537):
                self.later += sign_of_life(line)
        except TimeoutError:
            return  # silent, not ended
        except (OSError, http.client.HTTPException):
            pass
        self.ended_at = time.monotonic()

    def record(self):
        return {"conversation": self.conversation, "seconds": round(self.seconds, 1), "keepalives": self.keepalives,
                "bytes": self.bytes, "longest_silence": round(self.longest_silence, 1),
                "open_at_end": self.open_at_end, "events": self.events, "failure": self.failure}


def send(person, path, data=b"", kind="application/json"):
    """One POST as `person` (their `origin` and `cookie`): the answer's JSON, or {} for an empty one. Not the stack's
    own `request`, which would sign in again."""
    address = urllib.parse.urlsplit(person.origin)
    connection = http.client.HTTPConnection(address.hostname, address.port, timeout=15)
    try:
        connection.request("POST", path, body=data, headers={
            "Cookie": person.cookie, "Origin": person.origin, "Content-Type": kind,
            "Idempotency-Key": secrets.token_hex(16)})
        response = connection.getresponse()
        body = response.read(1_048_576)
        require(200 <= response.status < 300, "{} answered {}".format(path.split("?")[0], response.status))
        return json.loads(body) if body else {}
    finally:
        connection.close()


def colleague(stack):
    """Another person with a session of their own, and a task that never ran, so it has no sandbox."""
    invited = stack.request("/api/v1/invitations", {"email": "idle-colleague@example.invalid", "role": "member"})
    body = {"token": invited["token"], "password": "synthetic-idle-" + secrets.token_hex(16)}
    jar = http.cookiejar.CookieJar()
    client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    # Accepting signs the new person in: the jar keeps their session.
    client.open(urllib.request.Request(stack.origin + "/api/v1/invitations/accept", data=json.dumps(body).encode(),
                                       headers={"Origin": stack.origin, "Content-Type": "application/json",
                                                "Idempotency-Key": secrets.token_hex(16)}), timeout=15).close()
    person = SimpleNamespace(origin=stack.origin,
                             cookie="; ".join(cookie.name + "=" + cookie.value for cookie in jar))
    task = send(person, "/api/v1/conversations", json.dumps({"title": "perf-021 colleague",
                                                             "model_route": "local"}).encode())
    return person, task["id"]


class Preview:
    """A web preview's link to a page uploaded to the task; the link itself is the right to look, without a cookie."""
    def __init__(self, person, conversation):
        path = "/api/v1/conversations/" + conversation
        send(person, path + "/uploads?name=index.html", PREVIEW_PAGE, "application/octet-stream")
        minted = send(person, path + "/site", json.dumps({"folder": "uploads"}).encode())
        self.url, self.loads = urllib.parse.urljoin(person.origin, minted["url"]), []

    def status(self):
        address = urllib.parse.urlsplit(self.url)
        connection = http.client.HTTPConnection(address.hostname, address.port, timeout=15)
        try:
            connection.request("GET", address.path)
            response = connection.getresponse()
            response.read(1_048_576)
            return response.status
        finally:
            connection.close()

    def load(self):
        self.loads.append(self.status())


def client_frame(opcode, payload):
    """One short WebSocket frame from a client, which must mask it (RFC 6455 section 5.3)."""
    require(len(payload) < 126, "a client frame here is short")
    mask = os.urandom(4)
    return bytes([0x80 | opcode, 0x80 | len(payload)]) + mask + bytes(
        byte ^ mask[index % 4] for index, byte in enumerate(payload))


def server_frame(reader):
    """The server's next WebSocket frame as (opcode, payload)."""
    def exactly(count):
        data = reader.read(count)
        require(len(data) == count, "the screen's connection ended without a close")
        return data
    first, second = exactly(2)
    require(second < 128, "a server's frame is never masked")
    length = second
    if second == 126:
        length = struct.unpack(">H", exactly(2))[0]
    elif second == 127:
        length = struct.unpack(">Q", exactly(8))[0]
    require(length <= MAX_FRAME, "a screen's frame of {} bytes".format(length))
    return first & 0x0f, exactly(length)


class IdleScreen(threading.Thread):
    """One page looking at a Desktop's screen: RFB 3.8 without a password through the gateway's WebSocket, then nothing
    but answers to pings. `draws` asks for a small picture, the proof that the way to the Desktop is still open."""
    def __init__(self, person, conversation):
        super().__init__(daemon=True)
        self.person, self.conversation = person, conversation
        self.connected, self.sending = threading.Event(), threading.Lock()
        self.socket, self.reader, self.waiting = None, None, b""
        self.bytes, self.closed, self.ended_at, self.failure = 0, None, None, None

    def run(self):
        try:
            self.open()
            self.connected.set()
            while True:
                self.bytes += len(self.next_bytes())
        except BaseException as error:
            if self.closed is None:
                self.failure = str(error) or type(error).__name__
        finally:
            self.ended_at = time.monotonic()
            if self.reader is not None:
                self.reader.close()
            if self.socket is not None:
                self.socket.close()

    def open(self):
        address = urllib.parse.urlsplit(self.person.origin)
        self.socket = socket.create_connection((address.hostname, address.port), timeout=SCREEN_OPENS_WITHIN)
        self.reader = self.socket.makefile("rb")
        self.socket.sendall("\r\n".join([
            "GET /api/v1/conversations/{}/screen HTTP/1.1".format(self.conversation), "Host: " + address.netloc,
            "Upgrade: websocket", "Connection: Upgrade", "Sec-WebSocket-Version: 13",
            "Sec-WebSocket-Key: " + base64.b64encode(os.urandom(16)).decode(), "Origin: " + self.person.origin,
            "Cookie: " + self.person.cookie, "", ""]).encode())
        status = self.reader.readline(65_537).split()
        require(len(status) > 1 and status[1] == b"101", "the screen was refused: {}".format(status[1:2]))
        while self.reader.readline(65_537).strip():
            pass
        require(self.take(4) == b"RFB ", "the Desktop doesn't speak RFB")
        self.take(8)
        self.send(2, b"RFB 003.008\n")
        require(1 in self.take(self.take(1)[0]), "the Desktop's server wants a password")
        self.send(2, b"\x01")
        require(self.take(4) == bytes(4), "the Desktop's server refused the page")
        self.send(2, b"\x01")  # shared: other viewers stay
        self.take(struct.unpack(">I", self.take(24)[20:])[0])
        self.socket.settimeout(None)  # an idle screen may say nothing for the whole hour

    def send(self, opcode, payload):
        with self.sending:
            self.socket.sendall(client_frame(opcode, payload))

    def next_bytes(self):
        """The Desktop's next bytes; pings are answered on the way, and a close ends the thread."""
        while True:
            opcode, payload = server_frame(self.reader)
            if opcode in (0, 2):
                return payload
            if opcode == 9:
                self.send(10, payload)
            elif opcode == 8:
                code = struct.unpack(">H", payload[:2])[0] if len(payload) >= 2 else 1005
                self.closed = [code, payload[2:].decode("utf-8", "replace")]
                raise AuditError("the screen closed")

    def take(self, count):
        while len(self.waiting) < count:
            self.waiting += self.next_bytes()
        data, self.waiting = self.waiting[:count], self.waiting[count:]
        return data

    def draws(self, within=10):
        """Whether the Desktop answers a request for its first 16 by 16 pixels, a full picture, not a change."""
        before, deadline = self.bytes, time.monotonic() + within
        try:
            self.send(2, struct.pack(">BBHHHH", 3, 0, 0, 0, 16, 16))
        except OSError:
            return False
        while self.bytes == before and self.is_alive() and time.monotonic() < deadline:
            time.sleep(0.05)
        return self.bytes > before


class Beside:
    """What stays open beside the 64 streams for the same hour: a screen, a preview's link and a colleague's stream."""
    def __init__(self, stack, conversations, times=HOUR):
        self.person = SimpleNamespace(origin=stack.origin, cookie=stack.cookie)
        self.times = times
        self.preview = Preview(self.person, conversations[0])
        self.screen = IdleScreen(self.person, conversations[-1])
        other, task = colleague(stack)
        self.colleague = IdleClient(other, task, 0, follow=True, times=times)
        self.drew_at_end = False

    def open(self):
        self.screen.start()
        self.colleague.start()
        opened = self.screen.connected.wait(SCREEN_OPENS_WITHIN)
        require(opened, "the Desktop's screen did not open: {}".format(self.screen.closed or self.screen.failure))
        require(self.screen.draws(), "the Desktop's screen drew nothing before the hour")
        require(self.colleague.connected.wait(15), "the colleague's stream did not open")
        self.preview.load()
        require(self.preview.loads == [200], "the preview answered {}".format(self.preview.loads))

    def rest(self):
        """The hour is over: the screen draws once more and the link is loaded once more."""
        self.drew_at_end = self.screen.draws()
        self.preview.load()

    def faults(self):
        faults = []
        if not self.drew_at_end:
            faults.append("the Desktop's screen no longer drew at the end: {}".format(
                self.screen.closed or self.screen.failure or "no answer"))
        if set(self.preview.loads) != {200}:
            faults.append("the preview's link answered {}".format(self.preview.loads))
        return faults + ["the colleague's " + fault for fault in stream_faults([self.colleague.record()], self.times)]

    def record(self):
        return {"screen_bytes": self.screen.bytes, "screen_drew_at_end": self.drew_at_end,
                "preview_answers": self.preview.loads, "colleague": self.colleague.record()}

    def sign_out(self, clients):
        """The person signs out: how many seconds later each stream, the screen and the link ended (None: not in time),
        and whether the colleague's stream still gets keep-alives afterwards. `clients` are those open until now."""
        send(self.person, "/api/v1/auth/logout")
        signed_out, preview = time.monotonic(), None
        # One second more than allowed, so an end that comes just too late is told from none.
        while time.monotonic() < signed_out + SIGNED_OUT_WITHIN + 1:
            if preview is None and self.preview.status() == 404:
                preview = time.monotonic() - signed_out
            if preview is not None and all(item.ended_at is not None for item in [*clients, self.screen]):
                break
            time.sleep(0.25)

        def after(item):
            return None if item.ended_at is None else round(item.ended_at - signed_out, 2)
        record = {"streams": [after(client) for client in clients], "screen": after(self.screen),
                  "screen_closed": self.screen.closed, "preview": preview}
        kept, deadline = self.colleague.later, time.monotonic() + SIGNED_OUT_WITHIN + 2 * self.times.keepalive
        while self.colleague.later == kept and self.colleague.is_alive() and time.monotonic() < deadline:
            time.sleep(0.25)
        record["colleague_goes_on"] = self.colleague.later > kept and self.colleague.ended_at is None
        return record


def running_sandbox(stack, conversation):
    """The conversation's running sandbox container (12 characters), or None: a lost one is a fault, not an error."""
    label = "label=tqa.instance=" + stack.env["TQA_SANDBOX_NETWORK"]
    identity = stack.command(["docker", "ps", "-q", "--filter", label, "--filter",
                              "label=tqa.conversation=" + conversation, "--filter", "status=running"])
    return identity.split()[0][:12] if identity else None


def links(stack, conversations):
    """What must not change over the hour: the gateway container's start and each conversation's sandbox."""
    sandboxes = {conversation: running_sandbox(stack, conversation) for conversation in conversations}
    return {"gateway_started": stack.inspect(stack.gateway)["State"]["StartedAt"],
            "sandboxes": {conversation: sandbox for conversation, sandbox in sandboxes.items() if sandbox}}


def settle(stack):
    """16 conversations, each with one finished task, so each has a live sandbox and runtime link; the last one is a
    Desktop task. (Not a 17th: the installation's network pool admits 16 sandboxes.)"""
    conversations = [stack.request("/api/v1/conversations", {"title": "perf-021 {}".format(index),
                                                              "model_route": "local",
                                                              **({"template": "desktop"} if index == CONVERSATIONS - 1
                                                                 else {})})["id"]
                     for index in range(CONVERSATIONS)]
    clients = [Client(stack, conversation) for conversation in conversations]
    for client in clients:
        client.start()
    require(all(client.connected.wait(15) for client in clients), "a stream did not open")
    for index, conversation in enumerate(conversations):
        stack.request("/api/v1/conversations/{}/messages".format(conversation), {"text": "perf-021 {}".format(index)})
    deadline = time.monotonic() + FINISH_WITHIN
    for client in clients:
        client.join(max(0.0, deadline - time.monotonic()))
        require(client.failure is None and client.last == "run.completed",
                "conversation {}'s task did not finish: {}".format(client.conversation, client.failure))
    return conversations


def measure(stack, cgroup, conversations, beside, times=HOUR):
    """The idle hour: 64 clients connected and what is open beside them, one gateway sample a minute; then the person
    signs out. A rehearsal does the same by its own `times`."""
    after = {conversation: last_seq([item for page in stack.stored(conversation) for item in page])
             for conversation in conversations}
    clients = [IdleClient(stack, conversation, after[conversation], follow=True, times=times)
               for conversation in conversations for _ in range(CLIENTS_PER_CONVERSATION)]
    for client in clients:
        client.start()
    require(all(client.connected.wait(15) for client in clients), "an idle stream did not open")
    beside.open()
    before = links(stack, conversations)
    require(len(before["sandboxes"]) == CONVERSATIONS, "a conversation has no running sandbox before the hour")
    samples, started = [], time.monotonic()
    while True:
        samples.append({**stack.resources(), **cgroup.sample()})  # the cgroup's monotonic `at` wins
        if time.monotonic() - started >= times.duration:
            break
        if len(samples) * times.sample_every % times.preview_every == 0:
            beside.preview.load()
        time.sleep(max(0.0, started + len(samples) * times.sample_every - time.monotonic()))
    after_links = links(stack, conversations)
    beside.rest()
    for client in [*clients, beside.colleague]:
        client.stopping.set()
    for client in [*clients, beside.colleague]:
        client.rested.wait(2 * times.keepalive + 5)
    streams, faults, record = [client.record() for client in clients], beside.faults(), beside.record()
    record["sign_out"] = beside.sign_out([client for client in clients if client.open_at_end])
    return samples, streams, before, after_links, (record, faults + sign_out_faults(record["sign_out"]))


def main(argv=None):
    times = arguments(argv)
    compose.teardown_on_signals()  # a SIGTERM (gate9_run's time limit, a stop) tears the stack down like Ctrl-C
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("PERF-021 needs Docker: set TQA_DOCKER_TESTS=1 and run it with no other stack running")
    env = os.environ.copy()
    if not env.get("TQA_DESKTOP_TEST_IMAGE"):
        raise SystemExit("PERF-021 needs TQA_DESKTOP_TEST_IMAGE, the Desktop image under test")
    perf_common.keep_readings(env, "PERF-021" + times.suffix)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-perf-021-")
    directory = Path(temporary.name) / "installation"
    directory.mkdir(mode=0o700)
    stack, failure = IdleStack(directory, env, perf_common.log_directory(times.identity)), None
    stack.times = times
    try:
        stack.prepare(rehearsal=True)
        record = perf_common.environment(env, stack.images)
        cgroup = Cgroup(stack.inspect(stack.gateway)["State"]["Pid"])
        conversations = settle(stack)
        samples, streams, before, after, (beside, beside_faults) = measure(
            stack, cgroup, conversations, Beside(stack, conversations, times), times)
        cost = keepalive_cost(samples, streams, times)
        grew = growth(samples, times)
        result, reasons = verdict(grew, stream_faults(streams, times) + beside_faults, link_faults(before, after))
        if times.rehearsal and result == "pass":
            result = "rehearsal"  # never evidence, whatever it found
        path = perf_common.write(times.identity, record, {
            "conversations": CONVERSATIONS, "clients": CONVERSATIONS * CLIENTS_PER_CONVERSATION,
            "seconds": times.duration, "sample_every_seconds": times.sample_every, "warm_up_seconds": times.warm_up,
            "keepalive_seconds": times.keepalive, "idle_seconds": IDLE_SECONDS, "growth_rule": times.growth_rule,
            "preview_every_seconds": times.preview_every, "rehearsal": times.rehearsal,
            "deviation": "a rehearsal of {} min, never evidence".format(times.duration // MINUTE) if times.rehearsal
            else "one 1 h run, not 50 iterations: the row is a duration measurement"},
            {"gateway": samples, "streams": streams, "links_before": before, "links_after": after,
             "beside": beside},
            dict(cost, growth=grew, events_on_idle_streams=sum(item["events"] for item in streams)),
            {"growth_below": LIMIT, "streams_open": CONVERSATIONS * CLIENTS_PER_CONVERSATION}, result)
        print("{} {} cpu {:.2f} s/h (p50 {:.3f} s/min) bytes/stream/min {:.0f} -> {}".format(
            times.identity, result, cost["cpu_seconds_per_hour"], cost["cpu_seconds_per_minute_p50"],
            cost["bytes_per_stream_per_minute_p50"], path), flush=True)
        if result == "fail":
            failure = AssertionError(times.identity + " missed its target: " + "; ".join(reasons))
    except BaseException as error:
        failure = error
    finally:
        failure = cleanup_actions([stack.save_logs, stack.cleanup_helpers], failure)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)
    if failure is not None:
        raise SystemExit("PERF-021 failed: {}".format(failure))


if __name__ == "__main__":
    main()
