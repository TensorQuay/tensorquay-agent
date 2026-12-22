"""INST-U-008: a rerun after a failed start keeps the first administrator it was given. The first run writes the email
and the password file's full path (never the password) into its mark; the rerun the installer prints then finishes
without a question and without a terminal. A password that was typed is asked again, and only that. A flag given to
the rerun wins over the kept answer; a kept file that can't be read any more is said, with the option to give another.
Before 18.6.0 the mark kept neither, and a rerun asked both again: without a terminal it couldn't finish, and with
--yes it refused (two real reruns on 19 Dec 2026)."""

import json
import os
import stat
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import ADMIN_PASSWORD, PASSWORD_AGAIN, Case, FakeIO, FakeSystem, private_file  # noqa: E402

import install  # noqa: E402

EMAIL = "ana@example.org"


class KeptAdministrator(Case):
    def failed_start(self, argv, io_=None):
        code, out, _ = self.run_installer(argv, io_, FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        return json.loads((self.install_dir / install.UNFINISHED).read_text())

    def bootstrap(self, system):
        bodies = [json.loads(body) for _, url, body, _ in system.requests if url.endswith("/auth/bootstrap")]
        self.assertEqual(len(bodies), 1, system.requests)
        return bodies[0]["email"], bodies[0]["password"]

    def test_the_mark_keeps_the_email_and_the_file_s_full_path_never_the_password(self):
        mark = self.failed_start(self.yes())
        self.assertEqual(mark.get("admin_email"), EMAIL)
        self.assertEqual(mark.get("admin_password_file"), str(self.password_file.resolve()))
        self.assertNotIn(ADMIN_PASSWORD, (self.install_dir / install.UNFINISHED).read_text())

    def test_the_mark_is_readable_by_its_owner_only(self):
        self.failed_start(self.yes())
        self.assertEqual(stat.S_IMODE((self.install_dir / install.UNFINISHED).stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(self.install_dir.stat().st_mode), 0o700)

    def test_the_rerun_says_which_answers_it_kept(self):
        self.failed_start(self.yes())
        code, out, _ = self.run_installer([], FakeIO())
        self.assertEqual(code, 0, out.text)
        self.assertIn("Kept from the first run: the administrator {}, with the password in {}.".format(
            EMAIL, self.password_file.resolve()), out.lines)
        # A typed password isn't kept, and the rerun says it will ask for it.
        typed_dir = self.home / "typed"
        typed = ["--install-dir", str(typed_dir), "--fake-model"]
        code, _, _ = self.run_installer(typed, FakeIO(["", EMAIL], [ADMIN_PASSWORD]),
                                        FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3)
        code, out, _ = self.run_installer(typed[:2], FakeIO([], [ADMIN_PASSWORD]))
        self.assertEqual(code, 0, out.text)
        self.assertIn("Kept from the first run: the administrator {}; the password isn't kept, so it is asked "
                      "again.".format(EMAIL), out.lines)

    def test_a_rerun_names_each_answer_it_kept_when_given_the_other(self):
        other = private_file(self.home, "other-password", "another long password\n")
        for given, kept, expected in (
                (["--admin-email", "bea@example.org"], "Kept from the first run: the password in {}.".format(
                    self.password_file.resolve()), ("bea@example.org", ADMIN_PASSWORD)),
                (["--admin-password-file", str(other)], "Kept from the first run: the administrator {}.".format(EMAIL),
                 (EMAIL, "another long password"))):
            with self.subTest(given[0]):
                self.install_dir = self.home / given[0].strip("-")
                self.failed_start(self.yes())
                code, out, system = self.run_installer(given, FakeIO())
                self.assertEqual(code, 0, out.text)
                self.assertEqual(self.bootstrap(system), expected)
                self.assertIn(kept, out.lines)

    def test_a_password_through_a_pipe_is_not_kept_and_is_asked_again(self):
        # As --admin-password-file <(pass show x) gives it: /proc's link to a pipe, which a rerun can't read again.
        read, write = os.pipe()
        os.write(write, (ADMIN_PASSWORD + "\n").encode())
        os.close(write)
        self.addCleanup(os.close, read)
        mark = self.failed_start(["--yes", "--fake-model", "--admin-email", EMAIL,
                                  "--admin-password-file", "/proc/self/fd/{}".format(read)])
        self.assertIsNone(mark.get("admin_password_file"))
        code, out, system = self.run_installer([], FakeIO([], [ADMIN_PASSWORD]))
        self.assertEqual(code, 0, out.text)
        self.assertEqual(out.prompts, ["Password (12 characters or more, not shown):", PASSWORD_AGAIN])
        self.assertIn("Kept from the first run: the administrator {}; the password isn't kept, so it is asked "
                      "again.".format(EMAIL), out.lines)
        self.assertEqual(self.bootstrap(system), (EMAIL, ADMIN_PASSWORD))

    def test_a_relative_password_file_is_kept_by_its_full_path(self):
        previous = os.getcwd()
        self.addCleanup(os.chdir, previous)
        os.chdir(self.home)
        mark = self.failed_start(["--yes", "--fake-model", "--admin-email", EMAIL,
                                  "--admin-password-file", self.password_file.name])
        self.assertEqual(mark.get("admin_password_file"), str(self.password_file.resolve()))

    def test_the_rerun_as_printed_finishes_without_a_question(self):
        self.failed_start(self.yes())
        # The scripted IO has no answers: any question fails the case.
        code, out, system = self.run_installer([], FakeIO())
        self.assertEqual(code, 0, out.text)
        self.assertEqual(out.prompts, [])
        self.assertEqual(self.bootstrap(system), (EMAIL, ADMIN_PASSWORD))
        self.assertEqual(out.lines[-1], "Ready. Open http://localhost:8080 and sign in as {}.".format(EMAIL))
        self.assertNotIn(ADMIN_PASSWORD, out.text)

    def test_a_rerun_with_yes_alone_finishes(self):
        self.failed_start(self.yes())
        code, out, system = self.run_installer(["--yes"], FakeIO())
        self.assertEqual(code, 0, out.text)
        self.assertEqual(self.bootstrap(system), (EMAIL, ADMIN_PASSWORD))

    def test_a_typed_password_is_asked_again_and_only_it(self):
        mark = self.failed_start(["--fake-model"], FakeIO(["", EMAIL], [ADMIN_PASSWORD]))
        self.assertEqual(mark.get("admin_email"), EMAIL)
        self.assertIsNone(mark.get("admin_password_file"))
        code, out, system = self.run_installer([], FakeIO([], [ADMIN_PASSWORD]))
        self.assertEqual(code, 0, out.text)
        self.assertEqual(out.prompts, ["Password (12 characters or more, not shown):", PASSWORD_AGAIN])
        self.assertEqual(self.bootstrap(system), (EMAIL, ADMIN_PASSWORD))

    def test_flags_given_to_the_rerun_win(self):
        self.failed_start(self.yes())
        other = private_file(self.home, "other-password", "another long password\n")
        code, out, system = self.run_installer(["--admin-email", "bea@example.org", "--admin-password-file",
                                                str(other)], FakeIO())
        self.assertEqual(code, 0, out.text)
        self.assertEqual(self.bootstrap(system), ("bea@example.org", "another long password"))

    def test_a_kept_file_that_is_gone_is_said_with_the_option(self):
        self.failed_start(self.yes())
        self.password_file.unlink()
        code, out, system = self.run_installer([], FakeIO())
        self.assertEqual(code, 2, out.text)
        self.assertIn(str(self.password_file.resolve()), out.text)
        self.assertIn("--admin-password-file", out.text)
        self.assertFalse([url for _, url, _, _ in system.requests if url.endswith("/auth/bootstrap")])
        self.assertTrue((self.install_dir / install.UNFINISHED).is_file(), "the mark was lost")

    def test_a_mark_without_the_administrator_still_finishes_asking_as_before(self):
        # A mark an 18.5 installer wrote: the rerun asks for the administrator, as it did.
        self.failed_start(self.yes())
        path = self.install_dir / install.UNFINISHED
        mark = json.loads(path.read_text())
        for key in ("admin_email", "admin_password_file"):
            mark.pop(key, None)
        path.write_text(json.dumps(mark) + "\n")
        code, out, system = self.run_installer([], FakeIO([EMAIL], [ADMIN_PASSWORD]))
        self.assertEqual(code, 0, out.text)
        self.assertEqual(self.bootstrap(system), (EMAIL, ADMIN_PASSWORD))

    def test_a_yes_rerun_never_asks_for_what_it_did_not_keep(self):
        # With --yes nobody may be there to answer: a password that wasn't kept, or an 18.5 mark's administrator,
        # stops the rerun with the options to give, and the mark stays for the next one.
        typed = self.home / "typed"
        old = self.home / "old"
        for folder, first_run, io_ in (
                (typed, ["--fake-model", "--admin-email", EMAIL], FakeIO([""], [ADMIN_PASSWORD])),
                (old, self.yes(), FakeIO())):
            with self.subTest(folder.name):
                self.install_dir = folder
                self.failed_start(first_run, io_)
                if folder is old:
                    path = self.install_dir / install.UNFINISHED
                    mark = json.loads(path.read_text())
                    for key in ("admin_email", "admin_password_file"):
                        mark.pop(key)
                    path.write_text(json.dumps(mark) + "\n")
                code, out, system = self.run_installer(["--yes"], FakeIO())
                self.assertEqual(code, 2, out.text)
                self.assertEqual(out.prompts, [])
                self.assertIn("--admin-password-file", out.text)
                self.assertNotIn("asked again", out.text)
                self.assertFalse([url for _, url, _, _ in system.requests if url.endswith("/auth/bootstrap")])
                self.assertTrue((self.install_dir / install.UNFINISHED).is_file(), "the mark was lost")


if __name__ == "__main__":
    unittest.main()
