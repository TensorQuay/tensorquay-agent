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
    """INST-U-013 and its way back: a full disk, out of memory (its control), a newer release's database, and a record
    that doesn't match (its control)."""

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
        # Both ways, the safe one first.
        self.assertIn('A newer release made this database: start the newer release again, or restore the backup made '
                      'before the upgrade, as "To go back" under "Upgrading to a new release" in deploy/README.md says.',
                      out.text)
        self.assertNotIn("disk is full", out.text)

    def test_a_record_that_doesn_t_match_is_not_a_newer_release_s(self):
        # A missing migration below the release's newest (GW-I-485): nothing sends the person to a restore.
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(migration_failed(
            reason="the database's record doesn't match this release")))
        self.assertEqual(code, 3, out.text)
        self.assertIn("the database's record doesn't match this release", out.text)
        self.assertNotIn("A newer release made this database", out.text)

    def test_the_guide_s_way_back_says_what_starting_without_the_restore_logs(self):
        guide = (ROOT / "deploy" / "README.md").read_text()
        back = guide[guide.index("**To go back,**"):guide.index("### Two or more installations on one host")]
        self.assertIn('"a newer release made it"', " ".join(back.split()))

    def test_the_upgrade_and_the_way_back_say_how_to_read_why_up_failed(self):
        guide = (ROOT / "deploy" / "README.md").read_text()
        upgrade = guide[guide.index("4. **Start it again**"):guide.index("**To go back,**")]
        back = guide[guide.index("5. From the earlier release's checkout"):guide.index("### Two or more installations")]
        for label, text in (("upgrade step 4", upgrade), ("way back step 5", back)):
            flat = " ".join(text.split())
            self.assertIn("logs --tail 20 gateway", flat, label)
        self.assertIn('"a newer release made it" there means the database wasn\'t restored', " ".join(back.split()))



# PostgreSQL that starts on a disk already full (a real try on 19 Dec 2026, a 46 MB database volume): it exits, so the
# gateway never starts and logs nothing; only PostgreSQL's own log says why.
POSTGRES_EXITED = ("dependency failed to start: container tqa-postgres-1 exited (1)\n")
POSTGRES_FULL = ('2026-12-19 13:50:56.807 UTC [50] FATAL:  could not write blocks 0..0 in file "base/16384/3608": No '
                 'space left on device\n2026-12-19 13:50:56.807 UTC [50] HINT:  Check free disk space.\n')


class PostgresStopped(LoggedSystem):
    """A failed start whose PostgreSQL container is `state`, with `postgres_log` as its log."""

    def __init__(self, state, postgres_log, **options):
        super().__init__("", **options)
        self.up_fails = lambda env: POSTGRES_EXITED
        self.state, self.postgres_log = state, postgres_log

    def run(self, args, *, env=None, capture=False, timeout=None):
        if args[:2] == ["docker", "compose"] and "ps" in args:
            self.commands.append(list(args))
            return "postgres\t{}\ngateway\tcreated\n".format(self.state)
        if args[:2] == ["docker", "compose"] and "logs" in args and args[-1] == "postgres":
            self.commands.append(list(args))
            return self.postgres_log
        return super().run(args, env=env, capture=capture, timeout=timeout)


class FullBeforePostgresStarts(Case):
    """INST-U-013: a disk already full when PostgreSQL starts is said in the same words, from PostgreSQL's own log."""

    def test_postgres_stopped_on_a_full_disk(self):
        code, out, _ = self.run_installer(self.yes(), system=PostgresStopped("exited", POSTGRES_FULL))
        self.assertEqual(code, 3, out.text)
        self.assertIn("the database's disk is full: free space on it, then run the installer again", out.text)
        self.assertNotIn("base/16384", out.text)

    def test_postgres_running_or_stopped_for_another_cause_says_nothing_of_a_disk(self):
        for state, log in (("running", POSTGRES_FULL), ("exited", "FATAL:  role \"tqa\" does not exist\n")):
            with self.subTest(state):
                system = PostgresStopped(state, log)
                code, out, _ = self.run_installer(self.yes(), system=system)
                self.assertEqual(code, 3, out.text)
                self.assertNotIn("disk is full", out.text)
                self.tearDown()
                self.setUp()


if __name__ == "__main__":
    unittest.main()
