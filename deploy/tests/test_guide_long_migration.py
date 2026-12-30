"""INST-U-059: the 18.7.0 upgrade note for an upgrade made by hand on a very large database (migration 0123)."""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NOTE = "### Going back to an earlier point of a task (18.7.0)"


def guide():
    return (ROOT / "deploy" / "README.md").read_text()


def note():
    text = guide()
    start = text.index(NOTE)
    return " ".join(text[start:text.index("\n### ", start + len(NOTE))].split())


class AHandMadeUpgradeOfAVeryLargeDatabase(unittest.TestCase):
    """`up --wait` gives up after the image's start period while the migration still works: the note says so."""

    def test_it_says_what_the_up_answers_and_after_how_long(self):
        text = note()
        for words in ("by hand", "`docker compose up -d --no-build --wait`", "after about 11 minutes",
                      "`is unhealthy`", "Nothing has failed"):
            self.assertIn(words, text)

    def test_it_says_how_to_see_that_the_migration_still_works(self):
        text = note()
        for words in ("logs --tail 20 gateway", '"a database migration is still working"', "`version` 123",
                      "every 10 seconds"):
            self.assertIn(words, text)

    def test_it_says_not_to_stop_and_not_to_go_back_and_when_it_is_over(self):
        text = note()
        for words in ("Don't stop the gateway and don't go back", "begins again", "`readyz` check answers",
                      "turns healthy by itself"):
            self.assertIn(words, text)

    def test_the_times_are_the_image_s_own(self):
        """A 10-minute start period, then 12 tries 5 seconds apart: the note's 11 minutes."""
        check = next(line for line in (ROOT / "images/gateway/Dockerfile").read_text().splitlines()
                     if line.startswith("HEALTHCHECK"))
        for option in ("--interval=5s", "--start-period=10m", "--retries=12"):
            self.assertIn(option, check)

    def test_step_4_points_there_before_it_says_to_read_a_failure(self):
        text = " ".join(guide().split())
        step = text[text.index("4. **Start it again**"):text.index("**To go back,**")]
        self.assertIn("still working on a very large database", step)
        self.assertLess(step.index("still working on a very large database"), step.index("If the `up` fails"))


if __name__ == "__main__":
    unittest.main()
