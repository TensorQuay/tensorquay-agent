"""The task-page suite's own check of the journalled times (WEB-E2E-201), without a stack."""
import json
import unittest

import demo_task_page

KINDS = ("message.user", "run.started", "run.cancelled", "message.user", "run.started", "run.completed")


def clocks(*apart):
    return {"TQA_TASK_CLOCKS": json.dumps([{"kind": kind, "apart": far} for kind, far in zip(KINDS, apart)])}


class Clocks(unittest.TestCase):
    def test_times_near_the_gateways_clock_pass(self):
        demo_task_page.verify_clocks(clocks(0.003, 0.01, 1.9, 0.0, 0.2, 2.0))

    def test_one_time_too_far_from_it_is_named(self):
        with self.assertRaisesRegex(AssertionError, "more than 2.0 s.*run.completed.*7.5"):
            demo_task_page.verify_clocks(clocks(0, 0, 0, 0, 0, 7.5))

    def test_a_missing_time_proves_nothing_and_fails(self):
        with self.assertRaisesRegex(AssertionError, "Unexpected journalled times"):
            demo_task_page.verify_clocks(clocks(0, 0, 0))


if __name__ == "__main__":
    unittest.main()
