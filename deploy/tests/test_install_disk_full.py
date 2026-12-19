"""INST-U-013: a start whose database migration failed on a full disk says so in the person's words. The gateway logs
the failed migration's version and SQLSTATE (GW-I-513); the installer says "the database's disk is full" for 53100
(disk_full) only, never for another class 53 state such as 53200 (out of memory)."""
import json
import unittest

from test_install import ROOT, Case
from test_install_start import LoggedSystem


def migration_failed(sqlstate=None, condition=None, reason="the database refused it"):
    fields = {"message": "a database migration failed", "version": 20261201000000, "reason": reason}
    fields.update({"sqlstate": sqlstate} if sqlstate else {})
    fields.update({"condition": condition} if condition else {})
    return (
        json.dumps({"timestamp": "2026-12-12T02:30:45.000001Z", "level": "ERROR", "fields": fields,
                    "target": "tqa_gateway::db"}) + "\n"
        '{"timestamp":"2026-12-19T13:10:00.000002Z","level":"ERROR","fields":{"message":"a start-up step failed",'
        '"step":"database migrations","cause":"storage unavailable"},"target":"tqa_gateway::startup"}\n'
        "tqa-gateway: storage unavailable\n")


class FullDisk(Case):
    """INST-U-013 and its way back: a full disk, out of memory (its control), a newer release's database."""

    def test_a_full_disk_is_said_in_the_person_s_words(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed("53100", "disk_full")))
        self.assertEqual(code, 3, out.text)
        self.assertIn("the database's disk is full: free space on it, then run the installer again", out.text)

    def test_out_of_memory_is_not_a_full_disk(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed("53200", "out_of_memory")))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn("disk is full", out.text)

    def test_a_newer_release_s_database_points_to_the_restore(self):
        # Back to an older release without restoring its database first.
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed(
            reason="a newer release made it")))
        self.assertEqual(code, 3, out.text)
        self.assertIn('A newer release made this database: restore the backup taken before that upgrade, as "To go '
                      'back" under "Upgrading to a new release" in deploy/README.md says.', out.text)
        self.assertNotIn("disk is full", out.text)

    def test_the_guide_s_way_back_says_what_starting_without_the_restore_logs(self):
        guide = (ROOT / "deploy" / "README.md").read_text()
        back = guide[guide.index("**To go back,**"):guide.index("### Two or more installations on one host")]
        self.assertIn('"a newer release made it"', " ".join(back.split()))


if __name__ == "__main__":
    unittest.main()
