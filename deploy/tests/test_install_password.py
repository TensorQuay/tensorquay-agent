"""INST-U-054 (found on 22 Dec 2026): the installer asks for the first administrator's password twice. It is typed unseen,
so one question let a typo through, and the account it made couldn't be signed in to."""
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_install import ADMIN_PASSWORD, PASSWORD_AGAIN, Case, FakeIO  # noqa: E402

EMAIL = "ana@example.org"
PASSWORD = "Password (12 characters or more, not shown):"
DIFFER = "The two passwords differ: nothing is kept. Type the password again."


class PasswordTwice(Case):
    def install(self, secrets, again):
        code, out, system = self.run_installer(["--fake-model"], FakeIO(["", EMAIL], secrets, again))
        self.assertEqual(code, 0, out.text)
        asked = [prompt for prompt in out.prompts if prompt in (PASSWORD, PASSWORD_AGAIN)]
        sent = [json.loads(body)["password"] for _, url, body, _ in system.requests if url.endswith("/auth/bootstrap")]
        for typed in secrets + again:
            self.assertNotIn(typed, out.text)
        return asked, sent, out.lines.count(DIFFER)

    def test_the_same_twice_goes_on(self):
        self.assertEqual(self.install([ADMIN_PASSWORD], [ADMIN_PASSWORD]),
                         ([PASSWORD, PASSWORD_AGAIN], [ADMIN_PASSWORD], 0))

    def test_two_that_differ_are_asked_again_from_the_first(self):
        typo = "corect horse battery"
        for secrets, again in (([typo, ADMIN_PASSWORD], [ADMIN_PASSWORD, ADMIN_PASSWORD]),
                               ([ADMIN_PASSWORD, ADMIN_PASSWORD], [typo, ADMIN_PASSWORD])):
            with self.subTest(first=secrets[0]):
                self.install_dir = self.home / secrets[0].split()[0]
                self.assertEqual(self.install(secrets, again),
                                 ([PASSWORD, PASSWORD_AGAIN] * 2, [ADMIN_PASSWORD], 1))

    def test_one_too_short_is_refused_before_the_second_question(self):
        self.assertEqual(self.install(["short", ADMIN_PASSWORD], [ADMIN_PASSWORD]),
                         ([PASSWORD, PASSWORD, PASSWORD_AGAIN], [ADMIN_PASSWORD], 0))

    def test_a_password_from_a_file_is_not_asked(self):
        code, out, _ = self.run_installer(["--yes", "--fake-model", "--admin-email", EMAIL, "--admin-password-file",
                                           str(self.password_file)], FakeIO())
        self.assertEqual((code, out.prompts), (0, []), out.text)


if __name__ == "__main__":
    unittest.main()
