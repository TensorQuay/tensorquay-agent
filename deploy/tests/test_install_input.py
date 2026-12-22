"""INST-U-007: when the installer's input ends (no terminal: ssh -T, a script, CI, `< /dev/null`), every question stops
it with its words and an exit code, at once or part-way through the answers. Before 18.6.0 a question asked again
after a refusal, and the end of input was taken for one: a real run printed the same line 108 million times (5.4 GB)
in three minutes. These cases drive the installer's own terminal (TerminalIO) with an input that ends; a guard fails
the case, instead of looping, when a question is asked again after the end."""

import contextlib
import io
from pathlib import Path
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import ADMIN_PASSWORD, PASSWORD_AGAIN, ROOT, Case, FakeIO, FakeSystem, probe  # noqa: E402

import install  # noqa: E402

# More questions after the end than any loop of the installer's could need to show itself.
GUARD = 20
ENDED = "the input ended"


class EndingInput:
    """A person's answers, in order, then the end of input as the terminal gives it (EOFError), for questions and for
    the password alike."""

    def __init__(self, lines=(), secrets=()):
        self.lines = list(lines)
        self.secrets = list(secrets)
        self.prompts = []
        self.after_end = []

    def next(self, queue, prompt):
        self.prompts.append(prompt.strip())
        if queue:
            return queue.pop(0)
        self.after_end.append(prompt.strip())
        if len(self.after_end) > GUARD:
            raise AssertionError("asked {} times after the input ended: {!r}".format(GUARD, prompt.strip()))
        raise EOFError

    def input(self, prompt=""):
        return self.next(self.lines, prompt)

    def getpass(self, prompt="Password: ", stream=None):
        return self.next(self.secrets, prompt)


class InputEnded(Case):
    def run_ending(self, argv, keyboard, system=None):
        printed = io.StringIO()
        with mock.patch("builtins.input", keyboard.input), mock.patch("getpass.getpass", keyboard.getpass), \
                contextlib.redirect_stdout(printed):
            code = install.main(["--install-dir", str(self.install_dir)] + argv, system=system or FakeSystem(),
                                repository=ROOT)
        return code, printed.getvalue()

    def assert_stops(self, argv, keyboard, question, system=None, written=False):
        code, text = self.run_ending(argv, keyboard, system)
        self.assertEqual(keyboard.after_end, [question], "asked again after the input ended")
        self.assertEqual(code, 2, text)
        self.assertIn(ENDED, text)
        self.assertIn("in a terminal", text)
        self.assertEqual(text.count(ENDED), 1, text)
        if not written:
            self.assert_nothing_written()
        return text

    def test_the_first_question_with_no_input_at_all(self):
        self.assert_stops([], EndingInput(), "Where will people open TensorQuay Agent? [http://localhost:8080]")

    def test_each_model_question_when_the_input_ends_there(self):
        server = "Which model server? Its chat-completions address, or Enter for the test model:"
        for given, question in (
                ([""], server),
                (["", "https://models.example/v1"], "Model name:"),
                (["", "https://models.example/v1", "example-model"],
                 "Key file (0600), or Enter if the server needs none:"),
                (["", "http://172.16.0.1:8000/v1", "qwen", ""], "Context window in tokens [32768]:")):
            with self.subTest(question):
                self.assert_stops([], EndingInput(given), question, FakeSystem(probe=probe()))

    def test_the_administrator_s_email_and_password_when_the_input_ends_there(self):
        for given, question in (([""], "First administrator's email:"),
                                (["", "ana@example.org"], "Password (12 characters or more, not shown):")):
            with self.subTest(question):
                self.assert_stops(["--fake-model"], EndingInput(given), question)

    def test_the_password_s_second_question_when_the_input_ends_there(self):
        self.assert_stops(["--fake-model"], EndingInput(["", "ana@example.org"], [ADMIN_PASSWORD]), PASSWORD_AGAIN)

    def test_a_refused_answer_then_the_end(self):
        # The answer before the end is refused and asked again; the end then stops it as any other.
        for keyboard, question in ((EndingInput(["", "ana"]), "First administrator's email:"),
                                   (EndingInput(["", "ana@example.org"], ["short"]),
                                    "Password (12 characters or more, not shown):")):
            with self.subTest(question):
                self.assert_stops(["--fake-model"], keyboard, question)

    def test_go_on_for_another_person_s_uid_1000_when_the_input_ends_there(self):
        self.assert_stops(["--fake-model", "--admin-email", "ana@example.org",
                           "--admin-password-file", str(self.password_file)], EndingInput([""]), "Go on? [y/N]",
                          FakeSystem(uid=1001, accounts={1000: "mei"}))

    def test_a_rerun_after_a_failed_start_with_no_input_at_all(self):
        # The real run of 19 Dec 2026: the first start failed, and the rerun as printed asked for the administrator. Since
        # INST-U-008 a rerun keeps what it was given, so here the first run's password was typed: the rerun asks for it.
        failed = install.main(["--install-dir", str(self.install_dir), "--fake-model", "--admin-email",
                               "ana@example.org"], io=FakeIO([""], [ADMIN_PASSWORD]),
                              system=FakeSystem(up_fails=lambda env: "boom"), repository=ROOT)
        self.assertEqual(failed, 3)
        text = self.assert_stops([], EndingInput(), "Password (12 characters or more, not shown):", written=True)
        self.assertTrue((self.install_dir / install.UNFINISHED).is_file(), "the rerun's mark was lost")
        self.assertIn("run deploy/install.sh again with --install-dir " + str(self.install_dir), text)
        self.assertNotIn(ADMIN_PASSWORD, text)


if __name__ == "__main__":
    unittest.main()
