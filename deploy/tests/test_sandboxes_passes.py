"""The sweep that sandboxes_stack.py reads after a container was removed by hand (GW-I-328, E2E-OPS-001).

Red on GitHub on 29 Dec 2026: two slow looks at the page took longer than the sweep's ten seconds, so a pass had ended before
the removal, and the test read that one.
"""
import unittest
from unittest import mock

import sandboxes_stack


class Engine:
    """A gateway whose sweep lists at one moment and ends a little later; each question takes a second."""

    def __init__(self, ends):
        self.now, self.ends, self.removed = 0, ends, None

    def detail(self, _admin):
        self.now += 1
        ended = [end for end in self.ends if end <= self.now]
        if not ended:
            return {"swept_at": None}
        listed = ended[-1] - 2
        there = self.removed is None or listed < self.removed
        return {"swept_at": "{:04d}".format(ended[-1]), "left_behind": {"containers": int(there)}}


class AfterTheRemoval(unittest.TestCase):
    def verdict(self, removed_at):
        engine = Engine(range(10, 200, 10))
        engine.now = removed_at
        engine.removed = removed_at
        with mock.patch.object(sandboxes_stack, "detail", engine.detail), mock.patch.object(sandboxes_stack.time, "sleep"):
            return sandboxes_stack.pass_begun_now(None)["left_behind"]["containers"]

    def test_a_pass_that_ended_before_the_removal_is_never_read(self):
        for removed_at in range(20, 41):
            with self.subTest(removed_at=removed_at):
                self.assertEqual(self.verdict(removed_at), 0)

    def test_the_way_it_was_read_such_a_pass(self):
        engine = Engine(range(10, 200, 10))
        engine.now, engine.removed = 25, 25
        with mock.patch.object(sandboxes_stack, "detail", engine.detail), mock.patch.object(sandboxes_stack.time, "sleep"):
            self.assertEqual(sandboxes_stack.next_pass(None, "0010")["left_behind"]["containers"], 1)


if __name__ == "__main__":
    unittest.main()
