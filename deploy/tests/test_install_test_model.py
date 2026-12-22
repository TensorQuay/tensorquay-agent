"""INST-U-055 (found on 22 Dec 2026): the installer checks the test model as it checks a model server, so Settings doesn't
call it "not checked" after the installer said that it needs none. A slow one neither holds the install up nor fails it."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_install import Case, FakeSystem, probe  # noqa: E402

WORKS = "Checking the test model… it works for tasks."
LATER = "Checking the test model… no verdict yet; Settings › Models › Check tries it again."


class Checks(FakeSystem):
    """A host whose check gives each of `answers` in turn, the last one again; it keeps how long each call may take."""

    def __init__(self, *answers):
        super().__init__()
        self.answers = list(answers)
        self.bounds = []

    def http(self, method, url, *, body=None, headers=None, timeout=None):
        if url.endswith("/probe"):
            self.bounds.append(timeout)
            self.probe = self.answers.pop(0) if len(self.answers) > 1 else self.answers[0]
        return super().http(method, url, body=body, headers=headers, timeout=timeout)


class TestModelChecked(Case):
    def install(self, *answers):
        system = Checks(*answers)
        code, out, _ = self.run_installer(["--yes", "--fake-model", "--admin-email", "ana@example.org",
                                           "--admin-password-file", str(self.password_file)], system=system)
        self.assertEqual(code, 0, out.text)
        self.assertTrue(out.lines[-1].startswith("Ready. Open "), out.text)
        said = [line for line in out.lines if "test model" in line]
        return said, system

    def test_a_working_one_is_checked_once_and_said_to_work(self):
        said, system = self.install(probe())
        self.assertEqual((said, len(system.bounds)), ([WORKS], 1))

    def test_one_still_starting_is_asked_again(self):
        unreachable = probe("failed", {"code": "unreachable"})
        said, system = self.install(unreachable, unreachable, probe())
        self.assertEqual((said, len(system.bounds)), ([WORKS], 3))

    def test_a_slow_or_broken_one_ends_the_check_not_the_install(self):
        for answer in (TimeoutError("timed out"), OSError("reset"), probe("failed", {"code": "timeout"}), None):
            with self.subTest(answer=str(answer)[:30]):
                self.install_dir = self.home / str(abs(hash(str(answer))))
                said, system = self.install(answer)
                self.assertEqual(said, [LATER])
                self.assertLessEqual(sum(system.bounds) + 2 * len(system.bounds), 21, "the check holds the install up")


if __name__ == "__main__":
    unittest.main()
