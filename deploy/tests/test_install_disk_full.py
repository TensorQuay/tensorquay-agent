"""INST-U-013: a start whose database migration failed on a full disk says so in the person's words. The gateway logs
the failed migration's version and SQLSTATE (GW-I-513); the installer says "the database's disk is full" for 53100
(disk_full) only, never for another class 53 state such as 53200 (out of memory)."""
import unittest

from test_install import Case
from test_install_start import LoggedSystem


def migration_failed(sqlstate, condition):
    return (
        '{"timestamp":"2026-12-19T13:10:00.000001Z","level":"ERROR","fields":{"message":"a database migration failed",'
        '"version":20261201000000,"sqlstate":"' + sqlstate + '","condition":"' + condition + '"},'
        '"target":"tqa_gateway::db"}\n'
        '{"timestamp":"2026-12-19T13:10:00.000002Z","level":"ERROR","fields":{"message":"a start-up step failed",'
        '"step":"database migrations","cause":"storage unavailable"},"target":"tqa_gateway::startup"}\n'
        "tqa-gateway: storage unavailable\n")


class FullDisk(Case):
    def test_a_full_disk_is_said_in_the_person_s_words(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed("53100", "disk_full")))
        self.assertEqual(code, 3, out.text)
        self.assertIn("the database's disk is full", out.text)

    def test_out_of_memory_is_not_a_full_disk(self):
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed("53200", "out_of_memory")))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn("disk is full", out.text)


if __name__ == "__main__":
    unittest.main()
