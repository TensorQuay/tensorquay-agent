"""INST-U-060: what a person meets after an upgrade to 18.7.0 and after the way back, as the upgrade trial showed it."""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NOTE = "### Going back to an earlier point of a task (18.7.0)"


def guide():
    return (ROOT / "deploy" / "README.md").read_text()


def between(start, end):
    text = guide()
    at = text.index(start)
    return " ".join(text[at:text.index(end, at + len(start))].split())


class AfterTheUpgradeAndAfterTheWayBack(unittest.TestCase):
    def test_the_note_says_that_leaving_a_part_out_ends_an_environment_of_18_6_and_its_watcher(self):
        note = between(NOTE, "\n### ")
        for words in ("still runs from 18.6", "gets a new environment with the next message", "A watcher in it stops",
                      "start it again"):
            self.assertIn(words, note)

    def test_the_way_back_says_what_becomes_of_a_run_the_backup_caught_and_of_its_waiting_message(self):
        back = between("**To go back,**", "**Without restoring the database,**")
        for words in ("A run that was under way when the backup was made", "ends with the next message to its task",
                      "Not sent", "**Send again**"):
            self.assertIn(words, back)

    def test_the_way_back_says_to_load_every_open_page_again(self):
        back = between("**To go back,**", "**Without restoring the database,**")
        self.assertIn("load every page again that was open", back)
        self.assertIn("what came after the backup", back)


if __name__ == "__main__":
    unittest.main()
