"""The stories of E2E-LONG, before any installation: the scripts fit the scripted model, and a message is counted right."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

from long_back import GATEWAY_MIB, too_much, weighed
from long_e2e import STORIES, once
import long_limits
from long_media import GONE, shots_wrong
from long_stories import CODE, SUMMARY, SUMMED, paste


def said(*texts):
    return [{"seq": seq, "event": {"type": "message.user", "text": text}} for seq, text in enumerate(texts, 1)]


class Stories(unittest.TestCase):
    def test_each_script_fits_the_scripted_model(self):
        for name, story in STORIES.items():
            beside = [story.helpers] if story.helpers else []
            beside += (story.others(name) if story.others else {}).values()
            for scenario in (story.scenario(), story.scenario(text=True), *beside):
                self.assertLessEqual(len(scenario["responses"]), 256, name)
                self.assertLess(len(json.dumps(scenario).encode()), 1024 * 1024, name)

    def test_a_containers_memory_is_what_it_holds_and_never_the_kernels_file_pages(self):
        """E2E-LONG-021: the most a container used counts file pages and ends at its limit, so it can say neither yes nor no
        (29 Dec 2026: 512 MiB at most and 7 held)."""
        mib = 1 << 20
        with tempfile.TemporaryDirectory() as folder:
            for name, text in (("memory.stat", f"anon {7 * mib}\nfile {500 * mib}\nshmem {mib}\ninactive_file {480 * mib}\n"),
                               ("memory.peak", f"{512 * mib}\n"),
                               ("memory.events", "low 0\nhigh 0\nmax 93\noom 2\noom_kill 1\noom_group_kill 0\n")):
                Path(folder, name).write_text(text)
            self.assertEqual(weighed(folder), (8, 512, 1))
        self.assertEqual(list(too_much("the gateway", 8, 0, "now", GATEWAY_MIB)), [])
        self.assertEqual(list(too_much("the environment", 9000, 0, "now")), [], "a microVM's is its machine's whole")
        self.assertIn("more than", " ".join(too_much("the gateway", GATEWAY_MIB + 1, 0, "now", GATEWAY_MIB)))
        self.assertIn("ended 1 process ", " ".join(too_much("the environment", 8, 1, "now")))

    def test_a_summed_script_gives_the_summary_beside_its_replies(self):
        """A summary's request takes none of them, so the calls as text stay in step with the messages."""
        text, summed = (STORIES["l1"].scenario(**{form: True}) for form in ("text", "summed"))
        self.assertEqual(summed["responses"], text["responses"])
        self.assertEqual(json.loads(summed["by_model"][SUMMED]["text"]), SUMMARY)
        self.assertNotIn(SUMMED, text["by_model"])

    def test_the_two_pastes_lie_on_either_side_of_the_table_s_limit(self):
        """Both are messages (64 KiB); as a stored event only one of them passes 64 KiB."""
        code, lines = paste(64_000, CODE), paste(60 * 1024)
        self.assertLess(max(len(code.encode()), len(lines.encode())), 64 * 1024)
        self.assertGreater(len(json.dumps(code)), 64 * 1024)
        self.assertLess(len(json.dumps(lines)), 63 * 1024)


class Limits(unittest.TestCase):
    """`log-days` against a task that only counts: one that forgets what is stored, and one that keeps it all."""

    def days(self, shortens):
        class Task(long_limits.Seen):
            def __init__(self):
                self.name, self.failed, self.followed, self.size, self.log = "days", [], {"first"}, 0, 4396
                self.deaf = False

            def inside(self, script):
                self.size = int(script.split()[1]) if script.endswith("> size") else self.size

            def run(self, text, seconds=900):
                self.log += 56 * self.size if "56" in text else 0
                if self.log > long_limits.LOG_BYTES:
                    self.followed.add("second")
                    self.log, self.deaf = 4396, True
                return True

            def log_size(self):
                if shortens:
                    self.log = 4396
                return self.log

            def woken(self, line, seconds=60):
                return not self.deaf

            def state(self, when):
                pass
        task = Task()
        with mock.patch.object(long_limits.time, "sleep"), mock.patch("builtins.print"):
            long_limits.log_days(task)
        return task.failed

    def test_a_log_that_gets_shorter_holds_and_one_that_only_grows_does_not(self):
        self.assertEqual(self.days(shortens=True), [])
        failed = " | ".join(self.days(shortens=False))
        for what in ("the log is short again after run 1", "a line wakes the task after run 2", "all of it in one environment"):
            self.assertIn(what, failed)

    def test_the_script_has_a_reply_for_each_step_of_the_story(self):
        """The hello with its watcher, a wake, 56 calls, a wake, a wake's own, 56 calls, a wake, the last answer."""
        replies = long_limits.story(long_limits.STORIES["log-days"][1]).replies
        self.assertEqual(sum(event["type"] == "tool_call" for reply in replies for event in reply["events"]), 1 + 2 * 56)
        self.assertEqual(sum(all(event["type"] == "text" for event in reply["events"]) for reply in replies), 6)


class Pictures(unittest.TestCase):
    def wrong(self, *results, pictures):
        """Screenshots in order, each shown or gone, and so many pictures in the request."""
        parts = [SimpleNamespace(kind="result", key=str(number), text="Screenshot 1280×800" + ("" if shown else GONE))
                 for number, shown in enumerate(results)]
        parts += [SimpleNamespace(kind="picture", key=str(number), text="") for number in range(pictures)]
        return shots_wrong(SimpleNamespace(parts=parts))[0]

    def test_the_three_newest_screenshots_are_shown_and_the_others_said_to_be_gone(self):
        self.assertEqual(self.wrong(False, False, True, True, True, pictures=3), [])
        self.assertEqual(self.wrong(True, pictures=1), [])

    def test_too_many_too_old_none_and_one_unsaid(self):
        self.assertIn("4 screenshots are shown", self.wrong(True, True, True, True, pictures=4)[0])
        self.assertIn("an older screenshot", self.wrong(True, False, True, pictures=2)[0])
        self.assertIn("right after a screenshot", self.wrong(False, False, pictures=0)[0])
        self.assertIn("2 pictures stand", self.wrong(True, True, True, pictures=2)[0])


class Once(unittest.TestCase):
    def test_messages_that_waited_may_share_a_turn(self):
        self.assertEqual(list(once(["one", "two", "three"], said("one", "two\n\nthree"))), [])

    def test_a_message_that_stands_twice_or_not_at_all(self):
        self.assertEqual(list(once(["one", "two"], said("one", "one"))),
                         ["a message (one) stands 2 times, sent 1 times", "a message (two) stands 0 times, sent 1 times"])
        self.assertEqual(list(once(["one", "one"], said("one", "one"))), [])


if __name__ == "__main__":
    unittest.main()
