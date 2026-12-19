"""INST-U-012: while the stack starts, the installer says how far the gateway's database migrations are. They can take
minutes on a busy disk or a large installation (GW-I-504 to GW-I-509), and nothing listens before they end, so the
installer reads the gateway's log while `up --wait` runs and says "Updating the database: 26 of 103" each time the
number moves. A log it can't read, or lines it doesn't know, say nothing and change nothing."""
import json
import os
from pathlib import Path
import tempfile
import time
import unittest

from test_install import ROOT, Case, FakeSystem, install
import shell


def progress(done, total=103):
    return json.dumps({"timestamp": "2026-12-19T12:38:26.521387Z", "level": "INFO",
                       "fields": {"message": "database migrations done so far", "done": done, "total": total},
                       "target": "tqa_gateway::db"}) + "\n"


OTHER = ('{"timestamp":"2026-12-19T12:38:20Z","level":"INFO","fields":{"message":"settings loaded"},'
         '"target":"tqa_gateway::settings"}\nnot a JSON line\n')


class WatchedStart(FakeSystem):
    """test_install's scripted host whose `up --wait` lasts while the gateway's log grows: the installer's watch is
    called once for each of `logs`, the log the gateway has written by then."""

    def __init__(self, logs, *, logs_fail=False, **options):
        super().__init__(**options)
        self.logs, self.logs_fail, self.log = list(logs), logs_fail, ""
        self.watches = 0

    def run_watching(self, args, *, env=None, timeout=None, watch, every=5):
        for log in self.logs:
            self.log = log
            watch()
            self.watches += 1
        return self.run(args, env=env, capture=True, timeout=timeout)

    def run(self, args, *, env=None, capture=False, timeout=None):
        if args[:2] == ["docker", "compose"] and "logs" in args:
            self.commands.append(list(args))
            if self.logs_fail:
                raise shell.CommandFailed(args, 1, "Cannot connect to the Docker daemon")
            return self.log
        return super().run(args, env=env, capture=capture, timeout=timeout)


class DatabaseProgress(Case):
    def test_each_new_count_is_said_once_between_starting_and_started(self):
        logs = [OTHER, OTHER + progress(6), OTHER + progress(6), OTHER + progress(6) + progress(26),
                OTHER + progress(6) + progress(26) + progress(103)]
        system = WatchedStart(logs)
        code, out, _ = self.run_installer(self.yes(), system=system)
        self.assertEqual(code, 0, out.text)
        self.assertEqual(system.watches, len(logs), "the installer didn't watch its start")
        lines = out.text.splitlines()
        said = [line for line in lines if line.startswith("Updating the database")]
        self.assertEqual(said, ["Updating the database: 6 of 103", "Updating the database: 26 of 103",
                                "Updating the database: 103 of 103"])
        self.assertLess(lines.index("Starting…"), lines.index(said[0]))
        self.assertLess(lines.index(said[-1]), lines.index("Started."))

    def test_a_log_without_progress_says_nothing(self):
        system = WatchedStart([OTHER, OTHER])
        code, out, _ = self.run_installer(self.yes(), system=system)
        self.assertEqual(code, 0, out.text)
        self.assertEqual(system.watches, 2, "the installer didn't watch its start")
        self.assertNotIn("Updating the database", out.text)

    def test_a_log_that_can_t_be_read_says_nothing_and_the_start_goes_on(self):
        system = WatchedStart([progress(6)], logs_fail=True)
        code, out, _ = self.run_installer(self.yes(), system=system)
        self.assertEqual(code, 0, out.text)
        self.assertEqual(system.watches, 1, "the installer didn't watch its start")
        self.assertNotIn("Updating the database", out.text)


class RealWatching(unittest.TestCase):
    """The real host's `run_watching`: the watch runs while the command does, and the command's own bound holds."""

    def test_the_watch_runs_while_the_command_runs_and_its_output_comes_back(self):
        calls = []
        out = install.HostSystem(ROOT).run_watching(["sh", "-c", "sleep 1; echo done"], timeout=30,
                                                    watch=lambda: calls.append(1), every=0.2)
        self.assertEqual(out, "done\n")
        self.assertGreaterEqual(len(calls), 3)

    def test_a_command_past_its_bound_is_stopped_and_named(self):
        with self.assertRaises(shell.CommandFailed) as raised:
            install.HostSystem(ROOT).run_watching(["sleep", "30"], timeout=1, watch=lambda: None, every=0.2)
        self.assertEqual(raised.exception.returncode, -1)
        self.assertIn("timed out after 1 s", raised.exception.stderr)

    def test_a_watch_that_raises_ends_the_command_at_once(self):
        # A closed terminal: io.say raises BrokenPipeError inside the watch. The child must not outlive it.
        pid_file = Path(tempfile.mkdtemp()) / "pid"

        def broken():
            raise BrokenPipeError("the terminal is gone")
        began = time.monotonic()
        with self.assertRaises(BrokenPipeError):
            install.HostSystem(ROOT).run_watching(["sh", "-c", "echo $$ > {}; exec sleep 30".format(pid_file)],
                                                  timeout=60, watch=broken, every=0.2)
        self.assertLess(time.monotonic() - began, 2)
        pid = int(pid_file.read_text())
        with self.assertRaises(ProcessLookupError):
            os.kill(pid, 0)


if __name__ == "__main__":
    unittest.main()
