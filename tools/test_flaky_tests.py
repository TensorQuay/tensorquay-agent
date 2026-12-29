"""TK-U-068: a test that passed only on its second try is named, and what may not pass so fails the job. The fixtures are
nextest 0.9.145's own reports."""

import io
import pathlib
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import flaky_tests  # noqa: E402

FIXTURES = HERE / "fixtures" / "flaky"


def run(*arguments, summary=None, output=None):
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = flaky_tests.main([str(argument) for argument in arguments], summary, output)
    return code, out.getvalue(), err.getvalue()


def report(names, message="left: 1", kind="test failure with exit code 101"):
    cases = "".join(f'<testcase name="{name}" classname="c::f"><flakyFailure message="{message}" type="{kind}"/></testcase>' for name in names)
    return f'<testsuites><testsuite name="c::f">{cases}<testcase name="green" classname="c::f"/></testsuite></testsuites>'


class FlakyTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)

    def written(self, text):
        path = self.folder / "junit.xml"
        path.write_text(text, encoding="utf-8")
        return path

    def test_tk_u_068_each_second_try_is_named_with_its_first_failure(self):
        summary = self.folder / "summary.md"
        summary.write_text("before\n", encoding="utf-8")
        code, out, _ = run(FIXTURES / "flaky.xml", summary=summary)
        self.assertEqual(code, 0)
        for name in ("tests::once_red", "tests::once_red_too"):
            self.assertIn(f"flakes {name}", out)
        self.assertEqual(out.count("::warning "), 2)
        self.assertIn("page_closed", out)
        self.assertNotIn("tests::green", out)
        written = summary.read_text(encoding="utf-8")
        self.assertTrue(written.startswith("before\n"))
        self.assertIn("flakes tests::once_red_too", written)

    def test_tk_u_068_one_that_failed_twice_is_the_run_s_own_red_not_named_here(self):
        code, out, _ = run(FIXTURES / "mixed.xml")
        self.assertEqual(code, 0)
        self.assertNotIn("always_red", out)
        self.assertEqual(out.count("::warning "), 2)

    def test_tk_u_068_three_fail_the_job_two_do_not(self):
        two, three = self.written(report(["a", "b"])), None
        self.assertEqual(run(two)[0], 0)
        three = self.written(report(["a", "b", "c"]))
        code, _, err = run(three)
        self.assertEqual(code, 1)
        self.assertIn("3 tests needed a second try, at most 2 may", err)
        self.assertIn("::error ", err)
        self.assertEqual(run(three, "--most", "3")[0], 0)
        self.assertEqual(run(self.written(report(["a"])), "--most", "0")[0], 1)

    def test_tk_u_068_a_hang_or_a_crash_fails_at_the_first_one(self):
        code, out, err = run(FIXTURES / "hang.xml")
        self.assertEqual(code, 1)
        self.assertIn("tests::hangs_once: test timeout", err)
        self.assertIn("tests::crashes_once: test abort", err)
        self.assertNotIn("once_red", err)
        self.assertEqual(out.count("::warning "), 3)
        # A kind nobody has met yet is no plain failure either.
        self.assertEqual(run(self.written(report(["a"], kind="test leak")))[0], 1)

    def test_tk_u_068_a_changed_contract_gets_no_second_try(self):
        path = self.written(report(["a_case"]))
        changed = self.folder / "changed.txt"
        for files, expected in (("crates/c/tests/f.rs\nREADME.md\n", 1), ("crates/c/tests/other.rs\ncrates/c/src/f.rs\ncrates/d/tests/f.rs\n", 0), ("", 0)):
            changed.write_text(files, encoding="utf-8")
            code, _, err = run(path, "--changed", changed)
            self.assertEqual(code, expected, files)
            self.assertEqual("changed here" in err, bool(expected))
        self.assertEqual(run(path, "--changed", self.folder / "none.txt")[0], 2)

    def test_tk_u_068_a_known_race_has_seven_days(self):
        path = self.written(report(["a_case"]))
        known = self.folder / "known.txt"
        known.write_text("# comment\n\na_case 2026-12-20 why it is late\n", encoding="utf-8")
        for today, expected in (("2026-12-20", 0), ("2026-12-27", 0), ("2026-12-28", 1)):
            code, out, err = run(path, "--known", known, "--today", today)
            self.assertEqual(code, expected, today)
            self.assertIn("why it is late", out)
            self.assertEqual("known since 2026-12-20" in err, bool(expected))
        code, out, _ = run(self.written(report(["b_case"])), "--known", known, "--today", "2026-12-28")
        self.assertEqual(code, 0)
        self.assertIn("not on the list of known races", out)
        # A runner's clock is UTC: a line written east of it after midnight has the runner's tomorrow.
        known.write_text("a_case 2026-12-29 written at half past midnight\n", encoding="utf-8")
        self.assertEqual(run(path, "--known", known, "--today", "2026-12-28")[0], 0)
        for broken in ("a_case yesterday why\n", "a_case 2026-12-20\n", "a_case 2026-12-20 x\na_case 2026-12-21 y\n", "a_case 2026-12-30 later than tomorrow\n"):
            known.write_text(broken, encoding="utf-8")
            self.assertEqual(run(path, "--known", known, "--today", "2026-12-28")[0], 2, broken)

    def test_tk_u_068_the_repository_s_own_list_reads(self):
        self.assertIsInstance(flaky_tests.known_races(HERE / "known-races.txt", flaky_tests.date.today()), dict)

    def test_tk_u_068_the_next_steps_hear_that_one_was_named(self):
        output = self.folder / "output"
        run(self.written(report(["a"])), output=output)
        self.assertEqual(output.read_text(encoding="utf-8"), "named=true\n")
        output.unlink()
        run(self.written(report([])), output=output)
        self.assertFalse(output.exists())

    def test_tk_u_068_none_says_so_and_writes_no_summary(self):
        summary = self.folder / "summary.md"
        code, out, _ = run(self.written(report([])), summary=summary)
        self.assertEqual((code, out), (0, "no test needed a second try\n"))
        self.assertFalse(summary.exists())

    def test_tk_u_068_no_report_is_a_red_of_its_own(self):
        for path in (self.folder / "missing.xml", self.written("<testsuites>"), self.written("<testsuites/>")):
            code, _, err = run(path)
            self.assertEqual(code, 2, path)
            self.assertTrue(err)

    def test_tk_u_068_a_message_can_t_break_out_of_its_line(self):
        message = "a%0A::error::x&#10;::set-output name=y::z | `b` postgres://someone:secret@host/db"
        code, out, _ = run(self.written(report(["a"], message)), summary=self.folder / "s.md")
        self.assertEqual(code, 0)
        self.assertEqual([line for line in out.splitlines() if line.startswith("::")], [line for line in out.splitlines() if line.startswith("::warning ")])
        written = (self.folder / "s.md").read_text(encoding="utf-8")
        for text in (out, written):
            self.assertNotIn("secret", text)
        self.assertIn("%250A", out)
        self.assertEqual(len([line for line in written.splitlines() if line.startswith("|")]), 3)


if __name__ == "__main__":
    unittest.main()
