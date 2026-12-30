"""TK-U-070: G-16 names every test that is left out and has no place where it runs. A small tree is right; each fault
planted in it is found, and nothing else. The repository's own tree is read by the gate itself (tools/check.sh)."""

import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import skipped_tests  # noqa: E402

TREE = {
    "CHANGELOG.md": "## Unreleased\n\n## 2.1.0 (20 December 2026)\n\n## 2.0.0 (10 December 2026)\n\n## 1.0 (1 May 2026)\n",
    "docs/TEST-PLAN.md": "## 1b. The tests that no job on GitHub runs\n| Name | Kind | What it runs | Last run |\n"
                         "|---|---|---|---|\n| `probes` | release run | A desktop | 10 Dec 2026 |\n"
                         "| `live` | by hand | A model | never |\n\n## 2. Next\n| `other` | by hand | x | never |\n",
    ".github/workflows/docker.yml": "      # Not here: cargo nextest --run-ignored only\n      run: |\n"
                                    "        skip='binary(kvm)'\n        cargo nextest run -p box \\\n"
                                    "          --run-ignored all -E \"not ($skip)\"\n        demo.py --suite basic\n",
    "crates/box/tests/life.rs": '#[ignore = "needs Docker"]\n#[tokio::test]\nasync fn a_box_lives() {}\n',
    "crates/box/src/lib.rs": '// `#[ignore]` in words is no skip.\n    #[cfg_attr(not(x), ignore = "needs a model")]\n'
                             "    fn answers() {}\n",
    "web/playwright.stack.config.ts": 'const SUITES: Record<string, string> = {\n  // "old": "gone.spec.ts",\n'
                                      '  basic: ["full-stack.spec.ts"],\n};\nconst suite = 1;\n',
    "web/e2e/full-stack.spec.ts": 'test.skip(!process.env.URL, "Requires the basic stack");\n'
                                  'test.skip(\n  a(")") !== "1",\n  "Needs a desktop",\n);\ntest(`WEB-1 at ${width}`, x);\n',
    "deploy/tests/demo.py": 'NAMES = {"basic": 1}\nparser.add_argument("--suite", choices=sorted(NAMES))\n'
                            'parser.add_argument("--out")\nif __name__ == "__main__":\n    pass\n',
    "deploy/tests/live.py": 'CASES = ("day",)\npushed = "--push" in sys.argv\nparser.add_argument("case", choices=CASES)\n'
                            'if __name__ == "__main__":\n    pass\n',
    "tools/test_x.py": 'TEXT = "@unittest.skip(\'no\')"\n@unittest.skipUnless(DOCKER, "needs " "Docker")\nclass A: pass\n',
    "tools/skipped-tests.toml": """own-suite = ["Requires the *"]
tuning = ["--out"]
[lanes]
docker = "docker.yml: cargo nextest run -p box --run-ignored all"
demo = "docker.yml: demo.py --suite basic"
probes = "release run: probes"
live = "by hand: live"
[[skip]]
kind = "rust"
reasons = ["needs Docker"]
lanes = ["docker"]
[[skip]]
kind = "rust"
files = ["crates/box/src/*"]
reasons = ["needs a model"]
lanes = ["live"]
[[skip]]
kind = "web"
reasons = ["Needs a desktop"]
lanes = ["probes"]
[[skip]]
kind = "python"
reasons = ["needs Docker"]
lanes = ["docker"]
[suites]
basic = "demo"
[drivers]
demo = ["demo.py --suite basic", "demo.py"]
probes = ["live.py day"]
"not a test: it only sends" = ["live.py --push"]
""",
}
LIST, PLAN = "tools/skipped-tests.toml", "docs/TEST-PLAN.md"


class Tree(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for name, text in TREE.items():
            self.write(name, text)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def change(self, name, old, new):
        text = (self.root / name).read_text(encoding="utf-8")
        self.assertEqual(text.count(old), 1, old)
        self.write(name, text.replace(old, new))


class GateTests(Tree):
    def found(self, *parts):
        """The gate names one problem, with all of `parts` in it."""
        problems = skipped_tests.check_tree(self.root)
        self.assertEqual(len(problems), 1, problems)
        for part in parts:
            self.assertIn(part, problems[0])

    def test_a_tree_whose_skips_all_have_a_lane_passes(self):
        self.assertEqual(skipped_tests.check_tree(self.root), [])

    def test_each_kind_of_skip_without_a_lane_is_found(self):
        for name, text, where in [
                ("crates/box/tests/new.rs", "#[ignore]\nfn plain() {}\n", "new.rs:1: no reason given"),
                ("crates/box/tests/new.rs", '\n#[ignore = "takes long"]\nfn long() {}\n', "new.rs:2: takes long"),
                ("web/src/a.test.ts", 'it.skip("does it", () => {});\n', "a.test.ts:1"),
                ("web/src/a.test.ts", 'describe.todo("later");\n', "a.test.ts:1"),
                ("web/e2e/b.spec.ts", 'test.fixme(\n  phone,\n  "Broken on a phone",\n);\n', "b.spec.ts:1: Broken on"),
                ("web/e2e/b.spec.ts", 'test.skip(!x, "Requires the basic stack");\n', "b.spec.ts:1: Requires the basic"),
                ("deploy/tests/test_y.py", 'class A:\n    def test(self):\n        self.skipTest("not today")\n',
                 "test_y.py:3: not today")]:
            with self.subTest(name=name, text=text):
                self.write(name, text)
                self.found(where, "names no lane for it")
                (self.root / name).unlink()

    def test_a_job_that_no_longer_runs_the_tests_is_found(self):
        self.change(".github/workflows/docker.yml", "--run-ignored all -E", "--run-ignored default -E")
        self.found("lane docker", "docker.yml doesn't run")

    def test_a_comment_in_a_job_runs_nothing(self):
        self.change(LIST, "--run-ignored all\"", "--run-ignored all\"\nsaid = \"docker.yml: --run-ignored only\"")
        self.change(LIST, '["live.py day"]', '["live.py day"]\nsaid = ["live.py --out"]')
        self.assertIn("doesn't run", skipped_tests.check_tree(self.root)[0])

    def test_a_test_program_that_its_job_leaves_out_is_found(self):
        self.write("crates/box/tests/kvm.rs", '#[ignore = "needs Docker"]\nfn boots() {}\n')
        self.found("kvm.rs:1", "leaves kvm out")

    def test_a_step_of_the_release_run_may_not_be_older_than_the_release_before(self):
        def old(version):
            return skipped_tests.check_tree(self.root, version)
        # The last release, made again: the one before it counts.
        self.assertEqual(old("2.1.0"), [])
        self.change(PLAN, "10 Dec 2026", "9 Dec 2026")
        self.assertEqual(len(old("2.1.0")), 1)
        self.assertIn("`probes` last ran on 9 Dec 2026, before the release of 10 Dec 2026", old("2.1.0")[0])
        # The next one, whether it has its heading already or not.
        self.change(PLAN, "9 Dec 2026", "19 Dec 2026")
        for heading in ("## Unreleased\n", "## 2.2.0 (24 December 2026)\n"):
            with self.subTest(heading=heading):
                self.write("CHANGELOG.md", TREE["CHANGELOG.md"].replace("## Unreleased\n", heading))
                self.assertIn("before the release of 20 Dec 2026", old("2.2.0")[0])
        self.change(PLAN, "19 Dec 2026", "20 Dec 2026")
        self.assertEqual(old("2.2.0"), [])

    def test_a_pull_request_never_fails_for_a_run_of_ours(self):
        self.change(PLAN, "10 Dec 2026", "1 Jan 2020")
        self.assertEqual(skipped_tests.check_tree(self.root), [])

    def test_a_step_that_never_ran_holds_up_a_release_only(self):
        self.change(PLAN, "10 Dec 2026", "never")
        self.assertEqual(skipped_tests.check_tree(self.root), [])
        self.assertIn("`probes` has never run", skipped_tests.check_tree(self.root, "2.2.0")[0])

    def test_what_waits_for_a_feature_needs_its_reason(self):
        self.change(LIST, "not a test: it only sends", "not yet: the product can't send")
        self.assertEqual(skipped_tests.check_tree(self.root), [])
        self.change(LIST, "not yet: the product can't send", "not yet: ")
        self.found("live.py --push", "has no lane not yet: ")

    def test_a_last_run_that_is_no_day_is_found(self):
        self.change(PLAN, "10 Dec 2026", "last week")
        self.found("isn't a day", "last week")

    def test_a_lane_without_its_row_and_a_row_without_its_lane_are_found(self):
        self.change(PLAN, "| `live` | by hand", "| `alive` | by hand")
        problems = skipped_tests.check_tree(self.root)
        self.assertEqual(len(problems), 2, problems)
        self.assertIn("no row `live` for a by hand", problems[0])
        self.assertIn("`alive` is no lane", problems[1])

    def test_a_suite_a_case_an_option_and_a_driver_without_a_lane_are_found(self):
        for name, old, new, words in [
                ("web/playwright.stack.config.ts", '"],\n};', '"],\n  desk: "desk-stack.spec.ts",\n};', "suite desk"),
                ("deploy/tests/live.py", '("day",)', '("day", "night")', "live.py night"),
                ("deploy/tests/live.py", "pushed =", 'told = "--tell" in sys.argv\npushed =', "live.py --tell"),
                ("deploy/tests/demo.py", '{"basic": 1}', '{"basic": 1, "more": 2}', "demo.py --suite more")]:
            with self.subTest(words=words):
                self.change(name, old, new)
                self.found(words, "names no lane for it")
                self.write(name, TREE[name])
        self.write("tests/e2e/alone.py", 'if __name__ == "__main__":\n    pass\n')
        self.found("tests/e2e/alone.py:1", "driver alone.py")

    def test_a_stack_spec_in_no_suite_is_found(self):
        self.write("web/e2e/lost-stack.spec.ts", "test('x', y);\n")
        self.found("lost-stack.spec.ts", "in no suite")

    def test_an_entry_that_nothing_needs_any_more_is_found(self):
        self.change(LIST, "[suites]\n", '[suites]\ngone = "demo"\n')
        self.found("[suites]: gone isn't there any more")
        self.write(LIST, TREE[LIST])
        self.change("web/e2e/full-stack.spec.ts", "Needs a desktop", "Requires the basic stack")
        self.found("no test is skipped for ['Needs a desktop'] any more")
        self.write("web/e2e/full-stack.spec.ts", TREE["web/e2e/full-stack.spec.ts"])
        self.change(LIST, '["--out"]', '["--out", "--old"]')
        self.found("tuning: no driver has --old any more")


class LogTests(Tree):
    def look(self, text, days=14):
        self.write("logs/run.log", text)
        read, never = skipped_tests.look_at_logs(self.root, self.root / "logs", days)
        return read, {path: cases for path, cases in never.items() if cases}

    def test_only_what_passed_nowhere_is_named(self):
        rust = "        PASS [   0.1s] (1/2) box::life a_box_lives\ntest tests::answers ... ok\n"
        case = "[chromium] › e2e/full-stack.spec.ts:6:1 › WEB-1 at "
        _, never = self.look(f"{rust}  -   1 {case}390\n  \x1b[32m✓\x1b[39m   2 {case}390 (1.2s)\n")
        self.assertEqual(never, {})
        _, never = self.look(f"  -   1 {case}390\n  ✘   2 {case}390 (1.2s)\n  ✓   3 {case}1280 (1.2m)\n")
        self.assertEqual(never, {
            "crates/box/tests/life.rs": ["a_box_lives (lane: docker)"], "crates/box/src/lib.rs": ["answers (lane: live)"],
            "web/e2e/full-stack.spec.ts": ["WEB-1 at 390 (skipped in run.log)"]})

    def test_a_case_that_has_another_title_now_is_not_named(self):
        _, never = self.look("  -   1 e2e/full-stack.spec.ts:6:1 › WEB-1 its old title\n")
        self.assertNotIn("web/e2e/full-stack.spec.ts", never)

    def test_older_logs_are_not_read(self):
        self.write("logs/run.log", "")
        os.utime(self.root / "logs/run.log", (0, 0))
        self.assertEqual(skipped_tests.look_at_logs(self.root, self.root / "logs", 14)[0], 0)


if __name__ == "__main__":
    unittest.main()
