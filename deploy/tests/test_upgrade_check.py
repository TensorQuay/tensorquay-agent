"""Image checks across the fixture's private registry."""
import argparse
import contextlib
import io
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import upgrade_check as check


class RegistryRoundTrip(unittest.TestCase):
    def test_registry_start_failure_shows_redacted_stderr_and_still_fails(self):
        host = check.fixture.Check(Path.cwd(), {"TQA_STACK_PASSWORD": "test-only-value"})
        self.addCleanup(host.scratch.rmdir)
        def refuse(args):
            self.assertEqual(args[:2], ["docker", "run"])
            self.assertEqual(args[-1], check.fixture.REGISTRY)
            detail = "port already allocated " + host.password + " test-only-value"
            raise check.fixture.shell.CommandFailed(args, 125, detail)
        error = io.StringIO()
        with patch.object(check.fixture, "run", refuse), contextlib.redirect_stderr(error):
            with self.assertRaises(check.fixture.shell.CommandFailed) as failed:
                check.exercise(host, "016", "1.2.3", "1.2.4")
        self.assertEqual(host.version, "1.2.3")
        self.assertEqual(failed.exception.returncode, 125)
        self.assertIn("port already allocated [REDACTED] [REDACTED]", error.getvalue())
        self.assertNotIn(host.password, error.getvalue())
        self.assertNotIn("test-only-value", error.getvalue())

    def test_the_versions_are_the_callers(self):
        self.assertEqual(check.version("18.6.4"), "18.6.4")
        for wrong in ("v18.6.4", "18.6", "18.6.4-rc1", ""):
            with self.subTest(wrong=wrong), self.assertRaises(argparse.ArgumentTypeError):
                check.version(wrong)
        given = ["upgrade_check.py", "--output", "unused", "--case", "010"]
        for missing in (["--from", "1.2.3"], ["--to", "1.2.4"]):
            with self.subTest(missing=missing), patch("sys.argv", given + missing):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    check.main()

    def compare(self, pulled, source):
        def inspect(command, check=True):
            prefix = ["docker", "image", "inspect", "--format"]
            images = {"pulled-id": pulled, "release": source}
            self.assertIn(command[-1], images)
            if command == prefix + ["{{.Id}}", "release"]:
                output = "source-id"
            else:
                self.assertEqual(command, prefix + ["{{json .RootFS.Layers}}", command[-1]])
                output = json.dumps(images[command[-1]])
            return subprocess.CompletedProcess(command, 0, stdout=output + "\n")

        with patch.object(check, "run", inspect), patch.object(check.fixture, "run", inspect):
            check.check_image("gateway", "pulled-id", "release")

    def test_new_registry_id_with_the_same_layers(self):
        self.compare(["base", "gateway"], ["base", "gateway"])

    def test_wrong_order_changed_or_unavailable_layers(self):
        for pulled in (["gateway", "base"], ["base", "web"], [], None):
            with self.subTest(pulled=pulled), self.assertRaises(check.fixture.CheckFailed):
                self.compare(pulled, ["base", "gateway"])
        with self.assertRaises(check.fixture.CheckFailed):
            self.compare([], [])
