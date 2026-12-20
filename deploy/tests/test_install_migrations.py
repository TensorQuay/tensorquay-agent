"""INST-U-009: a start that ended at the gateway's bound on the database migrations is said in its own words: the
database's set-up didn't finish in time, what it did is kept, and running the installer again goes on from where it
stopped. There is nothing for the person to fix, so "Once the cause is fixed" is never said for it; any other failed
start still says it. The log is the gateway's own, as a real first start on a busy disk ended on 19 Dec 2026."""
import unittest

from test_install import ROOT, Case, install
from test_install_start import LoggedSystem

# The gateway's log of that start (its last lines; the timestamps are the run's).
MIGRATIONS_CUT_LOG = """\
{"timestamp":"2026-12-19T09:56:46.402113Z","level":"INFO","fields":{"message":"settings loaded","generation":1},\
"target":"tqa_gateway::settings"}
{"timestamp":"2026-12-19T09:56:56.454764Z","level":"ERROR","fields":{"message":"a start-up step timed out",\
"step":"database migrations"},"target":"tqa_gateway::startup"}
tqa-gateway: start-up step 'database migrations' timed out
"""
# Another step that stopped the start: here the person has a cause to fix.
DATABASE_DOWN_LOG = """\
{"timestamp":"2026-12-19T10:18:14.101Z","level":"ERROR","fields":{"message":"a start-up step failed",\
"step":"database connection","cause":"event or account store is unavailable"},"target":"tqa_gateway::startup"}
tqa-gateway: start-up step 'database connection' failed
"""


class MigrationsCut(Case):
    def test_the_migrations_bound_is_said_as_set_up_not_finished_and_kept(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(MIGRATIONS_CUT_LOG))
        self.assertEqual(code, 3, out.text)
        self.assertIn("The gateway says: a start-up step timed out (step database migrations)", out.text)
        self.assertIn("The database's set-up didn't finish in time", out.text)
        self.assertIn("what it did is kept", out.text)
        # The database is in Docker's volume, not the folder: the words never send anyone to the folder for it.
        self.assertIn("what it did is kept. Run deploy/install.sh again with --install-dir " + str(self.install_dir)
                      + ": it goes on from where it stopped", out.text)
        self.assertNotIn("kept in", out.text)
        self.assertIn("goes on from where", out.text)
        self.assertNotIn("Once the cause is fixed", out.text)
        self.assertEqual(out.text.lower().count("run deploy/install.sh again"), 1, out.text)

    def test_another_failed_start_still_says_to_fix_its_cause(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(DATABASE_DOWN_LOG))
        self.assertEqual(code, 3, out.text)
        self.assertIn("The gateway says: a start-up step failed (step database connection", out.text)
        self.assertIn("Once the cause is fixed, run deploy/install.sh again with --install-dir", out.text)
        self.assertNotIn("set-up didn't finish in time", out.text)

    def test_the_gateway_still_says_both_parts_of_the_words_the_installer_looks_for(self):
        # A change of the gateway's words (the migrations' bound included) would make the installer say the generic
        # line unseen.
        self.assertEqual(install.MIGRATIONS_CUT, "a start-up step timed out (step database migrations)")
        sources = "".join(path.read_text() for path in (ROOT / "crates" / "tqa-gateway" / "src").rglob("*.rs"))
        self.assertIn('tracing::error!(step, "a start-up step timed out")', sources)
        self.assertRegex(sources, r'named\(\s*"database migrations",')


if __name__ == "__main__":
    unittest.main()
