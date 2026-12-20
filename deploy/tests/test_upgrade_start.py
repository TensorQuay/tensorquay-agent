"""Bound every start by one monotonic deadline, even after an early Compose failure."""
import contextlib
import io
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "deploy/tools"))
from shell import Refused, StepFailed

COMPOSE = ["docker", "compose", "-p", "blue", "--env-file", "/install/compose.env", "-f", "/release/docker.yml"]
IDS = dict(gateway="gateway-id", web="web-id", runtime="runtime-id")


class Clock:
    def __init__(self):
        self.time = 0
        self.ready_at = 0
        self.status = 0
        self.running = True
        self.alias = None
        self.asked = []
        self.starts = []
        self.calls = []
        self.revision = "17"
        self.terminate_called = False

    def now(self):
        return self.time

    def sleep(self, seconds):
        self.time += seconds
        assert self.time <= 4000, "unbounded wait"

    def launch(self, args):
        self.starts.append(args)
        return self

    def poll(self):
        return self.status

    def terminate(self):
        self.terminate_called = True
        self.status = 1

    def wait(self, timeout):
        assert timeout > 0 and self.status is not None
        return self.status

    def ask(self, text):
        self.asked.append(text)
        return len(self.asked) == 1 and self.ready_at < 4000

    def services(self, project, timeout):
        assert project == "blue" and timeout > 0
        return {name: {"Image": "wrong" if self.alias == name else IDS[name],
                       "State": {"Running": self.running, "Status": "running" if self.running else "exited",
                                 "Health": {"Status": "healthy" if self.time >= self.ready_at else "unhealthy"}}}
                for name in ("gateway", "web")}

    def ready(self, port, timeout):
        assert port == 8181 and 0 < timeout <= 15
        self.calls.append(self.time)
        return self.running and self.time >= self.ready_at

    def runtime(self, path, timeout):
        assert timeout > 0 and path == Path("/install")
        if self.alias == "missing":
            raise StepFailed("no runtime")
        return ("wrong" if self.alias == "runtime" else IDS["runtime"]), self.revision


class Start(unittest.TestCase):
    def setUp(self):
        self.clock = Clock()
        self.seen = []
        self.output = io.StringIO()

    def attempt(self, seconds=900, interactive=False):
        import upgrade_start
        with contextlib.redirect_stdout(self.output):
            upgrade_start.start(self.clock, COMPOSE, Path("/install"), IDS, 10, 8181, seconds,
                                "18.5.0", "18.5.1", interactive, lambda: self.seen.append(self.clock.now()))
        return self.output.getvalue()

    def test_inst_u_034_start_exactly_the_selected_pair(self):
        self.attempt()
        self.assertEqual(self.clock.starts, [COMPOSE + ["up", "-d", "--no-build", "--no-deps", "--wait",
                                                        "--wait-timeout", "900", "web", "gateway"]])
        self.assertEqual(self.seen, [0])
        self.assertEqual(self.clock.calls, [0])

    def test_inst_u_038_observe_same_process_on_unhealthy_and_on_extension(self):
        self.clock.status = 1
        self.clock.ready_at = 915
        report = self.attempt(interactive=True)
        self.assertEqual(len(self.clock.asked), 1)
        self.assertEqual(len(self.clock.starts), 1)
        self.assertEqual(self.seen, [915])
        for seconds in range(15, 901, 15):
            self.assertIn(f"{seconds}s /", report)
        self.assertIn("migrating", report)
        self.assertIn("18.5.0", report)
        self.assertIn("18.5.1", report)

    def test_inst_u_038_decline_extension_or_never_ask_unattended(self):
        for seconds, interactive, status in ((900, True, None), (1800, False, 0), (900, False, None)):
            with self.subTest(timeout=seconds, terminal=interactive, status=status):
                self.clock = Clock()
                self.clock.status = status
                self.clock.ready_at = 5000
                with self.assertRaises(StepFailed):
                    self.attempt(seconds, interactive)
                self.assertEqual(self.clock.time, seconds)
                self.assertEqual(self.clock.terminate_called, status is None)
                self.assertEqual(len(self.clock.asked), int(interactive))
                self.assertFalse(self.seen)

    def test_inst_u_038_compose_replaces_containers_between_polls(self):
        self.clock.ready_at = 4
        self.clock.poll = lambda: None if self.clock.time < 4 else 0
        stable = self.clock.services
        def replacing(project, timeout):
            if self.clock.time == 0:
                raise Refused("two containers temporarily have the same service label")
            if self.clock.time == 2:
                raise StepFailed("old container vanished between list and inspect")
            return stable(project, timeout)
        self.clock.services = replacing
        self.attempt()
        self.assertFalse(self.clock.terminate_called)
        self.assertEqual(self.clock.calls, [0, 2, 4])
        self.assertEqual(self.seen, [4])
        self.assertEqual(len(self.clock.starts), 1)
        self.clock.time = 0
        self.clock.poll = lambda: 0
        with self.assertRaises(Refused):
            self.attempt()

    def test_inst_u_038_real_service_labels_overlap_for_three_polls(self):
        import upgrade
        from upgrade_host import COMPOSE as label
        system = upgrade.System(Path.cwd())
        system.folder = system.repository
        def service(name, uid, running):
            labels = {label + "project": "blue", label + "service": name,
                      label + "project.environment_file": str(system.folder / "compose.env")}
            return dict(Id=uid, Image=uid, Config=dict(Labels=labels),
                        State=dict(Running=running, Health=dict(Status="healthy" if running else "unhealthy")))
        web = service("web", IDS["web"], True)
        old = service("gateway", "old-id", False)
        new = service("gateway", IDS["gateway"], True)
        for final in ("stable", "ambiguous", "wrong"):
            with self.subTest(final=final):
                clock = self.clock = Clock()
                self.seen.clear()
                clock.services = system.services
                clock.ready_at = 2
                clock.poll = lambda: None if clock.time < 6 else 0
                inspected = []
                def docker(*args, timeout):
                    self.assertGreater(timeout, 0)
                    items = [old, new] if clock.time != 2 else [new, old]
                    if clock.time == 6 and final != "ambiguous":
                        items = [new] if final == "stable" else [service("gateway", "old-id", True)]
                    items.append(web)
                    ids = [row["Id"] for row in items]
                    if args == ("docker", "ps", "-aq", "--filter", "label=" + label + "project=blue"):
                        return " ".join(ids)
                    self.assertEqual(args, ("docker", "container", "inspect", *ids))
                    inspected.append((clock.time, len(items)))
                    return json.dumps(items)
                system.run = docker
                if final == "stable":
                    self.attempt()
                else:
                    with self.assertRaises(Refused if final == "ambiguous" else StepFailed):
                        self.attempt()
                self.assertEqual(inspected[:3], [(0, 3), (2, 3), (4, 3)])
                self.assertEqual(clock.time, 6)
                self.assertEqual(self.seen, [2])
                self.assertEqual(len(clock.starts), 1)

    def test_inst_u_038_gateway_exited(self):
        self.clock.running = False
        self.clock.status = 1
        with self.assertRaises(StepFailed):
            self.attempt(interactive=True)
        self.assertFalse(self.clock.asked)
        self.assertFalse(self.seen)
        self.assertEqual(self.clock.time, 0)

    def test_inst_u_038_ready_is_recorded_even_if_the_image_check_fails(self):
        for wrong in ("gateway", "web", "runtime", "missing"):
            with self.subTest(wrong=wrong):
                self.seen.clear()
                self.clock.alias = wrong
                with self.assertRaises(StepFailed):
                    self.attempt()
                self.assertEqual(self.seen, [0])
                self.assertNotIn("Upgraded", self.output.getvalue())

    def test_inst_u_038_bad_runtime_revision(self):
        for invalid in (None, "", "1", "9", "010", "16.0", "65536", "-2", "١٢"):
            with self.subTest(revision=invalid), self.assertRaises(StepFailed):
                self.clock.revision = invalid
                self.attempt()
        for valid in ("10", "65535"):
            self.clock.revision = valid
            self.attempt()

    def test_inst_u_038_reject_invalid_limit(self):
        import upgrade_start
        for invalid in ("899", "1800.0", "0", "-1", "unlimited"):
            with self.subTest(seconds=invalid), self.assertRaises(Refused):
                upgrade_start.timeout(invalid)
        self.assertEqual(upgrade_start.timeout("1800"), 1800)
