"""PERF-021: idle streams' own arithmetic (keep-alive cost, stream and link faults, growth over the hour), without
Docker."""
import http.server
import socket
import struct
import threading
import time
import tomllib
import unittest
from types import SimpleNamespace
from unittest import mock

import perf_idle
from soak_growth import judge

MINUTE = 60


def gateway(minutes, cpu_per_minute=0.06, rss=lambda m: 80_000_000, fds=lambda m: 120, connections=lambda m: 6):
    """One sample a minute, as the harness takes them: cumulative CPU microseconds and the three growth metrics."""
    return [{"at": 1000.0 + m * MINUTE, "usage_usec": round(m * cpu_per_minute * 1e6), "gateway_rss_bytes": rss(m),
             "open_fds": fds(m), "database_connections": connections(m)} for m in range(minutes + 1)]


def stream(seconds=3600, keepalives=240, bytes_received=240 * 14, longest_silence=15.0, open_at_end=True, events=0):
    return {"conversation": "c", "seconds": seconds, "keepalives": keepalives, "bytes": bytes_received,
            "longest_silence": longest_silence, "open_at_end": open_at_end, "events": events, "failure": None}


class KeepAliveCost(unittest.TestCase):
    def test_the_warm_up_is_left_out_and_cpu_is_per_minute_and_per_hour(self):
        samples = gateway(60)
        cost = perf_idle.keepalive_cost(samples, [stream()] * 64)
        self.assertEqual(cost["minutes"], 55, "5 minutes of warm-up, then 55 one-minute intervals")
        self.assertAlmostEqual(cost["cpu_seconds_per_minute_p50"], 0.06)
        self.assertAlmostEqual(cost["cpu_seconds_per_minute_p99"], 0.06)
        self.assertAlmostEqual(cost["cpu_seconds_per_hour"], 3.6)

    def test_a_busy_warm_up_does_not_count(self):
        samples = gateway(60)
        for sample in samples[1:]:
            sample["usage_usec"] += 30_000_000  # 30 s of CPU in the first minute only
        self.assertAlmostEqual(perf_idle.keepalive_cost(samples, [stream()])["cpu_seconds_per_hour"], 3.6)

    def test_cpu_per_minute_is_normalised_to_sixty_seconds(self):
        samples = [{"at": 0.0, "usage_usec": 0}, {"at": 30.0, "usage_usec": 50_000}]
        self.assertAlmostEqual(perf_idle.cpu_seconds_per_minute(samples)[0], 0.1)

    def test_bytes_are_per_stream_per_minute_at_the_median(self):
        streams = [stream(bytes_received=60 * 14), stream(bytes_received=60 * 20), stream(bytes_received=60 * 99)]
        self.assertAlmostEqual(perf_idle.keepalive_cost(gateway(60), streams)["bytes_per_stream_per_minute_p50"], 20.0)

    def test_too_short_a_run_is_refused(self):
        with self.assertRaises(perf_idle.AuditError):
            perf_idle.keepalive_cost(gateway(5), [stream()])


class StreamFaults(unittest.TestCase):
    def test_a_sign_of_life_is_the_event_or_an_older_gateways_comment(self):
        lines = (b"event: alive\n", b": keep-alive\r\n", b'data: {"type":"alive"}\n', b"data: {}\n", b"id: 7\n", b"\n")
        self.assertEqual([perf_idle.sign_of_life(line) for line in lines], [True, True, False, False, False, False])

    def test_an_hour_of_keep_alives_is_no_fault(self):
        self.assertEqual(perf_idle.stream_faults([stream()] * 64), [])

    def test_each_fault_is_named_in_plain_words(self):
        faults = perf_idle.stream_faults([
            stream(open_at_end=False, seconds=1800),
            stream(longest_silence=40.0),
            stream(keepalives=100),
        ])
        self.assertEqual(faults, [
            "stream 1 (conversation c) closed after 1800 s of 3600",
            "stream 2 (conversation c) was silent for 40 s (keep-alive every 15 s)",
            "stream 3 (conversation c) got 100 keep-alives in 3600 s (expected at least 230)",
        ])

    def test_a_client_failure_is_reported_with_its_reason(self):
        failed = dict(stream(), failure="connection reset")
        self.assertEqual(perf_idle.stream_faults([failed]),
                         ["stream 1 (conversation c) failed: connection reset"])

    def test_events_on_an_idle_stream_are_reported_not_failed(self):
        self.assertEqual(perf_idle.stream_faults([stream(events=2)]), [])


class LinkFaults(unittest.TestCase):
    def test_the_same_sandboxes_and_gateway_at_the_end_are_no_fault(self):
        before = {"gateway_started": "t0", "sandboxes": {"a": "s1", "b": "s2"}}
        self.assertEqual(perf_idle.link_faults(before, dict(before)), [])

    def test_a_replaced_or_lost_sandbox_and_a_restarted_gateway_are_faults(self):
        before = {"gateway_started": "t0", "sandboxes": {"a": "s1", "b": "s2"}}
        after = {"gateway_started": "t1", "sandboxes": {"a": "s9"}}
        self.assertEqual(perf_idle.link_faults(before, after), [
            "the gateway restarted during the hour",
            "conversation a's sandbox changed (s1 -> s9): its runtime link did not stay up",
            "conversation b's sandbox is gone: its runtime link did not stay up",
        ])


class Growth(unittest.TestCase):
    def test_the_soak_rule_with_its_own_defaults_is_unchanged(self):
        self.assertIsNone(judge([{"at": 0, "m": 1}, {"at": 3600, "m": 1}], "m"), "M5 still needs 4 h")

    def test_flat_metrics_over_the_hour_pass(self):
        result = perf_idle.growth(gateway(60))
        self.assertTrue(result["passed"], result)
        self.assertEqual(set(result["metrics"]), {"gateway_rss_bytes", "open_fds", "database_connections"})

    def test_a_steady_leak_fails_and_names_the_metric(self):
        result = perf_idle.growth(gateway(60, fds=lambda m: 120 + m))
        self.assertFalse(result["passed"])
        self.assertEqual(result["reason"], "over its limit in the hour: open_fds")

    def test_the_pools_swings_pass_and_a_pool_stuck_at_its_maximum_fails(self):
        # SOAK-001's rule: connections by the pool's bound, not by growth (the probe's own session counts one more).
        swinging = perf_idle.growth(gateway(60, connections=lambda m: 4 + m % 13))
        self.assertTrue(swinging["passed"], swinging)
        stuck = perf_idle.growth(gateway(60, connections=lambda m: 17 if m >= 50 else 6))
        self.assertFalse(stuck["passed"])
        self.assertEqual(stuck["reason"], "over its limit in the hour: database_connections")

    def test_warm_up_growth_does_not_count(self):
        result = perf_idle.growth(gateway(60, rss=lambda m: 60_000_000 + min(m, 4) * 5_000_000))
        self.assertTrue(result["passed"], result)

    def test_a_run_shorter_than_its_judged_span_is_not_judged_and_fails(self):
        result = perf_idle.growth(gateway(30))
        self.assertFalse(result["passed"])
        self.assertIn("not judged", result["reason"])


class Verdict(unittest.TestCase):
    def test_pass_needs_no_fault_and_no_growth(self):
        flat = perf_idle.growth(gateway(60))
        self.assertEqual(perf_idle.verdict(flat, [], []), ("pass", []))
        self.assertEqual(perf_idle.verdict(flat, ["stream 1 ..."], []), ("fail", ["stream 1 ..."]))
        leak = perf_idle.growth(gateway(60, fds=lambda m: 120 + m))
        self.assertEqual(perf_idle.verdict(leak, [], ["x"]), ("fail", ["x", leak["reason"]]))


class Settings(unittest.TestCase):
    def test_every_conversation_is_admitted_and_the_idle_window_outlasts_the_hour(self):
        text = perf_idle.idle_settings("[sandbox]\nmax_live=8\nnetwork=\"n\"\n")
        self.assertEqual(text, "[sandbox]\nidle_seconds=5400\nmax_live=16\nnetwork=\"n\"\n")
        self.assertGreater(perf_idle.IDLE_SECONDS, perf_idle.DURATION)

    def test_an_idle_window_already_written_is_replaced_not_doubled(self):
        # The start stack writes the returning task's window (the c14b Gate 9 run, 5 Oct 2026: PERF-021 refused it).
        text = perf_idle.idle_settings("[sandbox]\nmax_live=8\nidle_seconds=60\n")
        self.assertEqual(text, "[sandbox]\nidle_seconds=5400\nmax_live=16\n")
        with self.assertRaises(perf_idle.AuditError):
            perf_idle.idle_settings("[sandbox]\nidle_seconds=60\nidle_seconds=70\n")


class KeepAlives(http.server.BaseHTTPRequestHandler):
    """A stream that sends session.ready, then a keep-alive comment every 20 ms until the client leaves."""
    def do_GET(self):  # noqa: N802 (the standard library's name)
        self.server.seen = dict(self.headers)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        try:
            self.wfile.write(b'data: {"type":"session.ready"}\n\n')
            while not self.server.ending.is_set():
                self.wfile.write(b": keep-alive\n\n")
                self.wfile.flush()
                time.sleep(0.02)
        except OSError:
            pass

    def log_message(self, *_arguments):
        pass


class IdleClientTests(unittest.TestCase):
    def setUp(self):
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), KeepAlives)
        self.server.ending = threading.Event()
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        origin = "http://127.0.0.1:{}".format(self.server.server_address[1])
        self.stack = SimpleNamespace(origin=origin, cookie="session=synthetic")

    def test_it_counts_keep_alives_and_resumes_after_the_last_event(self):
        client = perf_idle.IdleClient(self.stack, "c1", 42)
        client.start()
        self.assertTrue(client.connected.wait(5))
        time.sleep(0.3)
        client.stopping.set()
        client.join(5)
        record = client.record()
        self.assertIsNone(record["failure"])
        self.assertTrue(record["open_at_end"])
        self.assertGreaterEqual(record["keepalives"], 5)
        self.assertEqual(record["events"], 1, "session.ready is the only data record")
        self.assertLess(record["longest_silence"], 1.0)
        self.assertEqual(self.server.seen["Last-Event-ID"], "42")

    def test_a_refused_stream_is_a_failure_in_words(self):
        self.stack.origin = "http://127.0.0.1:{}".format(self.server.server_address[1])
        self.server.RequestHandlerClass = type("Refusing", (KeepAlives,), {"do_GET": lambda self: self.send_error(403)})
        client = perf_idle.IdleClient(self.stack, "c1", 0)
        client.start()
        client.join(5)
        self.assertIn("the event stream was refused (403)", client.record()["failure"])
        self.assertFalse(client.record()["open_at_end"])

    def test_followed_it_reads_on_and_says_when_the_stream_ended(self):
        client = perf_idle.IdleClient(self.stack, "c1", 0, follow=True)
        client.start()
        self.assertTrue(client.connected.wait(5))
        client.stopping.set()
        self.assertTrue(client.rested.wait(5))
        measured = client.record()
        time.sleep(0.2)
        self.assertGreater(client.later, 0, "keep-alives after the measurement are counted apart")
        self.assertIsNone(client.ended_at)
        before = time.monotonic()
        self.server.ending.set()
        client.join(5)
        self.assertGreaterEqual(client.ended_at, before)
        self.assertEqual(client.record(), measured, "the measurement stays as it was")


def record(**changed):
    """A sign-out that ended all it should."""
    return {"streams": [0.4] * 64, "screen": 0.3, "screen_closed": [4401, "unauthorized"], "preview": 0.1,
            "colleague_goes_on": True, **changed}


class Rehearsal(unittest.TestCase):
    def test_without_minutes_it_is_the_hour_and_with_them_a_rehearsal(self):
        self.assertEqual(perf_idle.arguments([]), perf_idle.HOUR)
        times = perf_idle.arguments(["--minutes", "4"])
        self.assertEqual((times.duration, times.rehearsal, times.identity), (240, True, "PERF-021-rehearsal"))
        self.assertLess(times.keepalive, perf_idle.HOUR.keepalive)
        self.assertLess(times.preview_every, perf_idle.HOUR.preview_every)
        self.assertEqual((perf_idle.HOUR.identity, perf_idle.HOUR.growth_rule), ("PERF-021", perf_idle.GROWTH_RULE))

    def test_its_samples_give_a_cost_and_no_judgement_of_growth(self):
        times = perf_idle.rehearsal(3)
        samples = [{"at": 1000.0 + n * times.sample_every, "usage_usec": n * 10_000, "open_fds": 120 + n,
                    "gateway_rss_bytes": 80_000_000 + n * 9_000_000, "database_connections": 6}
                   for n in range(times.duration // times.sample_every + 1)]
        self.assertAlmostEqual(perf_idle.keepalive_cost(samples, [stream()], times)["cpu_seconds_per_hour"], 3.6)
        result = perf_idle.growth(samples, times)
        self.assertIsNone(result["passed"])
        self.assertEqual(perf_idle.verdict(result, [], []), ("pass", []))
        self.assertEqual(perf_idle.verdict(result, ["x"], []), ("fail", ["x"]), "every other fault still fails it")

    def test_a_stream_is_judged_by_the_rehearsals_keep_alive(self):
        times = perf_idle.rehearsal(4)
        self.assertEqual(perf_idle.stream_faults([stream(240, 47, longest_silence=5.1)], times), [])
        self.assertEqual(len(perf_idle.stream_faults([stream(240, 16, longest_silence=15.0)], times)), 2)

    def test_the_gateway_is_told_the_shorter_keep_alive_at_the_top_level(self):
        text = "public_origin=\"http://x\"\n[sandbox]\nmax_live=8\n"
        self.assertNotIn("stream_keepalive", perf_idle.idle_settings(text))
        parsed = tomllib.loads(perf_idle.idle_settings(text, perf_idle.rehearsal(4)))
        self.assertEqual((parsed["stream_keepalive"], parsed["sandbox"]["idle_seconds"]),
                         (5, perf_idle.IDLE_SECONDS))


class SignOutFaults(unittest.TestCase):
    def test_everything_of_the_person_ended_and_nothing_else(self):
        self.assertEqual(perf_idle.sign_out_faults(record()), [])

    def test_each_that_stays_ends_early_or_ends_late_is_named(self):
        faults = perf_idle.sign_out_faults(record(streams=[0.4, None, -3.0, 10.5], screen=None, screen_closed=None,
                                                  preview=None))
        self.assertEqual(faults, [
            "stream 2 was still open 10 s after the sign-out",
            "stream 3 ended 3.0 s before the sign-out",
            "stream 4 ended 10.5 s after the sign-out, not within 10",
            "the Desktop's screen was still open 10 s after the sign-out",
            "the preview's link was still open 10 s after the sign-out"])

    def test_a_screen_closed_for_another_reason_and_a_colleague_cut_off_are_faults(self):
        faults = perf_idle.sign_out_faults(record(screen_closed=[4409, "screen_unavailable"], colleague_goes_on=False))
        self.assertEqual(faults, [
            "the Desktop's screen closed with [4409, 'screen_unavailable'], not [4401, 'unauthorized']",
            "the colleague's stream did not go on after another person's sign-out"])


def frame(opcode, payload):
    """A server's WebSocket frame."""
    size = bytes([len(payload)]) if len(payload) < 126 else b"\x7e" + struct.pack(">H", len(payload))
    return bytes([0x80 | opcode]) + size + payload


class Desktop(threading.Thread):
    """A gateway's screen socket with a Desktop behind it, for one page."""
    def __init__(self, status=b"101 Switching Protocols"):
        super().__init__(daemon=True)
        self.status, self.listener = status, socket.create_server(("127.0.0.1", 0))
        self.request, self.got, self.pong, self.page, self.failure = b"", [], None, None, None

    def message(self, reader):
        first, second = reader.read(2)
        assert second & 0x80, "a client masks its frames"
        mask, body = reader.read(4), reader.read(second & 0x7f)
        return first & 0x0f, bytes(byte ^ mask[index % 4] for index, byte in enumerate(body))

    def run(self):
        try:
            self.page, _ = self.listener.accept()
            reader = self.page.makefile("rb")
            while (line := reader.readline()).strip():
                self.request += line
            self.page.sendall(b"HTTP/1.1 " + self.status + b"\r\nUpgrade: websocket\r\n\r\n")
            if not self.status.startswith(b"101"):
                return self.page.close()
            # The first words come in pieces, and the holder's text frame before them.
            self.page.sendall(frame(1, b'{"type":"control","holder":"none"}') + frame(2, b"RFB 003")
                              + frame(2, b".008\n"))
            self.got.append(self.message(reader))
            self.page.sendall(frame(2, b"\x01\x01"))
            self.got.append(self.message(reader))
            self.page.sendall(frame(2, bytes(4)))
            self.got.append(self.message(reader))
            self.page.sendall(frame(2, bytes(20) + struct.pack(">I", 7) + b"Desktop") + frame(9, b"still there?"))
            while True:
                opcode, body = self.message(reader)
                if opcode == 10:
                    self.pong = body
                else:
                    self.got.append((opcode, body))
                    self.page.sendall(frame(2, bytes(1040)))
        except (OSError, ValueError):
            pass
        except BaseException as error:
            self.failure = error


class IdleScreenTests(unittest.TestCase):
    def open(self, **desktop):
        self.desktop = Desktop(**desktop)
        self.addCleanup(self.desktop.listener.close)
        self.addCleanup(lambda: self.desktop.page and self.desktop.page.close())
        self.desktop.start()
        origin = "http://127.0.0.1:{}".format(self.desktop.listener.getsockname()[1])
        screen = perf_idle.IdleScreen(SimpleNamespace(origin=origin, cookie="session=synthetic"), "c1")
        screen.start()
        return screen

    def test_it_opens_answers_pings_draws_and_says_how_it_was_closed(self):
        screen = self.open()
        self.assertTrue(screen.connected.wait(5), screen.failure)
        self.assertIn(b"GET /api/v1/conversations/c1/screen HTTP/1.1", self.desktop.request)
        self.assertIn(b"Cookie: session=synthetic", self.desktop.request)
        self.assertTrue(screen.draws(within=5))
        self.assertEqual(self.desktop.got, [(2, b"RFB 003.008\n"), (2, b"\x01"), (2, b"\x01"),
                                            (2, bytes([3, 0, 0, 0, 0, 0, 0, 16, 0, 16]))])
        self.assertEqual(self.desktop.pong, b"still there?")
        self.assertIsNone(screen.ended_at)
        self.desktop.page.sendall(frame(8, struct.pack(">H", 4401) + b"unauthorized"))
        screen.join(5)
        self.assertEqual((screen.closed, screen.failure), ([4401, "unauthorized"], None))
        self.assertIsNotNone(screen.ended_at)
        self.assertIsNone(self.desktop.failure)

    def test_a_connection_that_drops_is_no_close(self):
        screen = self.open()
        self.assertTrue(screen.connected.wait(5), screen.failure)
        self.desktop.page.shutdown(socket.SHUT_RDWR)
        screen.join(5)
        self.assertEqual((screen.closed, screen.failure), (None, "the screen's connection ended without a close"))
        self.assertFalse(screen.draws(within=1))

    def test_a_refused_screen_is_a_failure_in_words(self):
        screen = self.open(status=b"401 Unauthorized")
        screen.join(5)
        self.assertFalse(screen.connected.is_set())
        self.assertIn("the screen was refused", screen.failure)


class SignOutTests(unittest.TestCase):
    """`Beside.sign_out` on stand-ins: who ends, when, and who goes on."""
    def beside(self, preview, colleague_grows=True):
        beside = object.__new__(perf_idle.Beside)
        beside.person, beside.times = None, perf_idle.HOUR
        answers = iter(preview)
        beside.preview = SimpleNamespace(status=lambda: next(answers, preview[-1]))
        beside.screen = SimpleNamespace(ended_at=None, closed=None)

        class Colleague:
            ended_at, reads = None, 0

            @property
            def later(self):
                self.reads += colleague_grows
                return self.reads

            def is_alive(self):
                return colleague_grows
        beside.colleague = Colleague()
        return beside

    def run_with(self, beside, clients, ends):
        def signs_out(_person, path):
            self.assertEqual(path, "/api/v1/auth/logout")
            for item in ends:
                item.ended_at = time.monotonic() + 0.01
            beside.screen.closed = [4401, "unauthorized"] if beside.screen in ends else None
        with mock.patch.object(perf_idle, "send", signs_out), mock.patch.object(perf_idle, "SIGNED_OUT_WITHIN", 0.2):
            return beside.sign_out(clients)

    def test_all_that_ended_is_timed_and_the_colleague_goes_on(self):
        beside, clients = self.beside([200, 404]), [SimpleNamespace(ended_at=None) for _ in range(3)]
        result = self.run_with(beside, clients, [*clients, beside.screen])
        self.assertEqual(perf_idle.sign_out_faults(result), [])
        self.assertGreater(result["preview"], 0)

    def test_a_stream_a_link_and_a_colleague_that_are_wrong_are_faults(self):
        beside, clients = self.beside([200], colleague_grows=False), [SimpleNamespace(ended_at=None) for _ in range(2)]
        result = self.run_with(beside, clients, [clients[0], beside.screen])
        self.assertEqual((result["streams"][1], result["preview"], result["colleague_goes_on"]), (None, None, False))
        self.assertEqual(len(perf_idle.sign_out_faults(result)), 3)


if __name__ == "__main__":
    unittest.main()
