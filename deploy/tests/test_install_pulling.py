"""INST-U-056 (found on 22 Dec 2026): while the installer pulls the release's images it names each one as it starts, one
line each, on a terminal or not. It said "a few minutes" and then nothing until the last image was here."""
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pull_output import EXPORTS  # noqa: E402
from test_install import ROOT, Case, FakeSystem, install, shell  # noqa: E402

PULLING = "== 10:00:00 pulling ghcr.io/tensorquay/tensorquay-agent-{}:18.6.0\n"
WORDS = {"runtime": "the Minimal environment", "gateway": "the gateway", "web": "the web app",
         "workstation": "the Workstation environment", "desktop": "the Desktop environment",
         "fake-model": "the test model"}


class Pulls(FakeSystem):
    """A host whose pull-images.sh prints what the script prints for the images asked for."""

    def run(self, args, **options):
        printed = super().run(args, **options)
        if not str(args[0]).endswith("pull-images.sh"):
            return printed
        names = ["runtime", "gateway", "web"]
        if "--workstation" in args or "--desktop" in args:
            names.append("workstation")
        names += [name for name in ("desktop", "fake-model") if "--" + name in args]
        return "".join(PULLING.format(name) for name in names) + EXPORTS[EXPORTS.index("== 10:00:01 done"):]


class EachImageNamed(Case):
    def test_one_line_for_each_image_with_its_place(self):
        for more, names in (([], ["runtime", "gateway", "web", "workstation", "fake-model"]),
                            (["--no-workstation"], ["runtime", "gateway", "web", "fake-model"]),
                            (["--desktop"], ["runtime", "gateway", "web", "workstation", "desktop", "fake-model"])):
            with self.subTest(more=more):
                self.install_dir = self.home / ("-".join(more) or "plain")
                code, out, _ = self.run_installer(self.yes() + more, system=Pulls())
                self.assertEqual(code, 0, out.text)
                expected = ["Pulling {} ({} of {})…".format(WORDS[name], place, len(names))
                            for place, name in enumerate(names, 1)]
                start = out.lines.index("Pulling the release's images (a few minutes)…")
                self.assertEqual(out.lines[start + 1:start + 1 + len(names)], expected)
                self.assertNotIn("ghcr.io", out.text)


class RealHost(unittest.TestCase):
    """The real host's `run_saying`: each line as it is printed, the whole output, and the command's own failures."""

    def saying(self, script, timeout=30):
        heard = []
        begun = time.monotonic()
        try:
            out = install.HostSystem(ROOT).run_saying(["sh", "-c", script], timeout=timeout,
                                                      said=lambda line: heard.append((line, time.monotonic() - begun)))
        except subprocess.CalledProcessError as error:
            return heard, error
        return heard, out

    def test_a_line_is_said_before_the_command_ends(self):
        with tempfile.TemporaryDirectory() as folder:
            # The command waits for a file that only the first line's hearing makes: no timing in the proof.
            gate = Path(folder) / "heard"
            out = install.HostSystem(ROOT).run_saying(
                ["sh", "-c", "echo one; until [ -e {} ]; do sleep 0.05; done; echo two".format(gate)], timeout=30,
                said=lambda line: gate.touch())
        self.assertEqual(out, "one\ntwo\n")

    def test_a_failure_carries_its_error_and_a_long_error_never_blocks(self):
        noise = "head -c 300000 /dev/zero | tr '\\0' x >&2"
        heard, error = self.saying("echo one; {}; echo no such release >&2; exit 4".format(noise))
        self.assertIsInstance(error, shell.CommandFailed)
        self.assertEqual(([line for line, _ in heard], error.returncode), (["one"], 4))
        self.assertTrue(error.stderr.endswith("no such release\n"))

    def test_a_command_past_its_bound_is_stopped_and_named(self):
        begun = time.monotonic()
        _, error = self.saying("echo one; exec sleep 30", timeout=1)
        self.assertIsInstance(error, shell.CommandFailed)
        self.assertIn("timed out after 1 s", error.stderr)
        self.assertLess(time.monotonic() - begun, 20)


if __name__ == "__main__":
    unittest.main()
