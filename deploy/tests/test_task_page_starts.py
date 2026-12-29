"""WEB-E2E-278's starver (demo_task_page_starts.py), with Docker mocked: it fills the named task's history, ends its idle
sandbox, starves the next three, and takes a sandbox's end for memory on the engine's word, or when the system killed it."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import demo_task_page_starts as starts
from test_task_page_recovery import ENV, TASK, ask, wait_for


class Docker:
    """One task's sandbox, and the next one each time the last has ended."""

    def __init__(self, said="oom\n", running=1):
        self.calls, self.ended, self.said, self.at_first = [], 0, said, running

    def __call__(self, args, env, capture=False, **_):
        self.calls.append(args)
        if args[1] in ("kill", "update"):
            self.ended += 1
        if args[1] == "events":
            return Mock(stdout=self.said)
        if args[1] == "ps":
            return Mock(stdout="".join("start{}\n".format(self.ended + n) for n in range(self.at_first)))
        return Mock(stdout="")


class StarverTests(unittest.TestCase):
    def outcome(self, docker, task, marker, starved=True):
        markers = Path(tempfile.mkdtemp()) / "markers"
        with patch.object(starts.compose, "command", side_effect=docker):
            starver = starts.Starver(markers, ENV, ["docker", "compose"]).start()
            ask(markers / starts.FILL_WANTED, task)
            if starved:
                self.assertEqual(wait_for(markers / starts.FILLED), TASK)
                ask(markers / starts.WANTED, task)
                if marker == starts.STARVED or docker.said != "oom\n":
                    wait_for(markers / starts.WATCHING)
                    self.assertNotIn("kill", [call[1] for call in docker.calls], "ended before the message was sent")
                    ask(markers / starts.SENT, task)
            text = wait_for(markers / marker)
            starver.finish()
        return text, starver

    def test_the_tasks_next_three_starts_are_starved(self):
        docker = Docker()
        text, starver = self.outcome(docker, TASK, starts.STARVED)
        self.assertEqual(text, "start1 start2 start3")
        self.assertEqual(starver.outcome, "3 starts ran out of memory")
        changed = [(call[1], call[-1]) for call in docker.calls if call[1] in ("pause", "kill", "update")]
        self.assertEqual(changed, [("pause", "start0"), ("kill", "start0"), ("update", "start1"), ("update", "start2"), ("update", "start3")])
        self.assertIn(TASK, docker.calls[0][-1], "the history is filled first")
        self.assertTrue(all("label=tqa.conversation=" + TASK in call for call in docker.calls if call[1] == "ps"))

    def test_an_end_that_was_not_memory_is_a_failure(self):
        text, _ = self.outcome(Docker(said="die 1\n"), TASK, starts.FAILED)
        self.assertIn("didn't end for its memory: die 1", text)

    def test_the_engine_s_events_say_whether_it_was_memory(self):
        for said, memory in (("oom \ndie 137\n", True), ("die 137\noom \n", True), ("die 137\n", True),
                             ("kill \ndie 137\n", False), ("die 1\n", False), ("die 0\n", False),
                             # Whoever tidies up afterwards ended nothing.
                             ("die 137\nkill \n", True), ("", False)):
            self.assertIs(starts.for_memory(said), memory, said)

    def test_a_task_without_one_running_sandbox_is_a_failure(self):
        docker = Docker(running=2)
        text, _ = self.outcome(docker, TASK, starts.FAILED)
        self.assertIn("expected one running sandbox", text)
        self.assertNotIn("kill", [call[1] for call in docker.calls])

    def test_anything_but_a_task_id_is_refused_before_docker(self):
        docker = Docker()
        text, _ = self.outcome(docker, TASK + "'; DROP TABLE events", starts.FAILED, starved=False)
        self.assertIn("not a task id", text)
        self.assertEqual(docker.calls, [])

    def test_the_driver_check_wants_three(self):
        for starved, outcome, good in ((["a", "b", "c"], "3 starts ran out of memory", True),
                                       (["a", "b"], "the starving failed: x", False), ([], None, False)):
            finished = Mock(starved=starved, outcome=outcome)
            with patch.object(starts, "_starver", Mock(finish=Mock(return_value=finished))):
                if good:
                    starts.verify_result()
                else:
                    with self.assertRaises(AssertionError):
                        starts.verify_result()
        with patch.object(starts, "_starver", None):
            starts.verify_result()

    def test_start_needs_the_stack_network(self):
        env = {}
        with patch.object(starts, "_starver", None):
            starts.start(env, [])
            self.assertIsNone(starts._starver)
        self.assertEqual(env, {})


if __name__ == "__main__":
    unittest.main()
