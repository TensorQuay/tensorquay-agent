"""INST-U-053: the guide's part "When the database stops" (the database-stops design, D9)."""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PART = "### When the database stops"


def part():
    guide = (ROOT / "deploy" / "README.md").read_text()
    start = guide.index(PART)
    end = guide.find("\n#", start + len(PART))
    return " ".join(guide[start:end].split())


class WhenTheDatabaseStops(unittest.TestCase):
    """The words a page sends an administrator to (store.unreachable) lead to a part that says what to do."""

    def test_it_comes_after_stopping_and_before_the_upgrade_notes(self):
        guide = (ROOT / "deploy" / "README.md").read_text()
        self.assertLess(guide.index("To stop the installation:"), guide.index(PART))
        self.assertLess(guide.index(PART), guide.index("## Upgrade notes"))

    def test_it_says_how_to_see_it_free_space_and_wait(self):
        text = part()
        for words in ('-f deploy/compose/docker.yml logs --tail 20 postgres', '"No space left on device"',
                      "free space", "a minute or two",
                      'docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml up -d '
                      "--no-build --wait", "nothing is lost", "restart of the computer"):
            self.assertIn(words, text)

    def test_it_says_what_the_pages_and_readyz_show_and_when(self):
        text = part()
        for words in ('"reason"', "`unreachable`", "`disk_full`", "`newer_database`", "about 5 seconds",
                      "within 1 second"):
            self.assertIn(words, text)

    def test_monitoring_names_the_database_volume_s_disk(self):
        self.assertIn("the disk that holds the database's volume", part())


if __name__ == "__main__":
    unittest.main()
