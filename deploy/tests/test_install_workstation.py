"""INST-U-004: a new installation gets Workstation by default, beside test_install.py's cases of the installer (its
fakes and base case come from there): --no-workstation keeps Minimal only, --workstation still works, and the two
never go together; a second installation (--name) pulls it only when asked, since its tag is the host's; the pull has
four hours."""
import contextlib
import io
import shutil

from test_install import Case, FakeSystem, install


class WorkstationByDefault(Case):
    # TEST: INST-U-004
    def test_workstation_is_pulled_unless_minimal_only_is_asked(self):
        # A new installation's agent has Workstation's data libraries and browser from its first task;
        # --no-workstation keeps Minimal only, and --workstation (the earlier way) still works.
        for more, flags in (((), ["--workstation"]), (("--workstation",), ["--workstation"]),
                            (("--desktop",), ["--workstation", "--desktop"]), (("--no-workstation",), [])):
            with self.subTest(more):
                shutil.rmtree(self.install_dir, ignore_errors=True)  # each run is a new installation
                code, out, system = self.run_installer(self.yes(*more))
                self.assertEqual(code, 0, out.text)
                pull = next(args for args in system.commands if args and args[0].endswith("pull-images.sh"))
                self.assertEqual(pull[1:], [*flags, "--fake-model"])

    # TEST: INST-U-004
    def test_minimal_only_with_workstation_or_desktop_is_refused(self):
        for more in (("--no-workstation", "--workstation"), ("--no-workstation", "--desktop")):
            with self.subTest(more), self.assertRaises(SystemExit) as stopped, \
                    contextlib.redirect_stderr(io.StringIO()) as err:
                install.parse(self.yes(*more))
            self.assertEqual(stopped.exception.code, 2)
            self.assertIn("--no-workstation can't go with --workstation or --desktop", err.getvalue())

    # TEST: INST-U-004
    def test_a_second_installation_pulls_workstation_only_when_asked(self):
        """tqa-runtime:workstation is the host's: a second installation that moved it would change the Workstation of
        the installations already here at their next start (review, 12 Dec 2026)."""
        second = ("--name", "tensorquay-staging", "--port", "8081", "--network-pool", "10.214.0.0/16")
        for more, flags, said in (((), [], True), (("--workstation",), ["--workstation"], False),
                                  (("--desktop",), ["--workstation", "--desktop"], False),
                                  (("--no-workstation",), [], False)):
            with self.subTest(more):
                shutil.rmtree(self.install_dir, ignore_errors=True)  # each run is a new installation
                code, out, system = self.run_installer(self.yes(*second, *more))
                self.assertEqual(code, 0, out.text)
                pull = next(args for args in system.commands if args and args[0].endswith("pull-images.sh"))
                self.assertEqual(pull[1:], [*flags, "--fake-model"])
                self.assertEqual("A second installation pulls the Workstation environment only with --workstation"
                                 in out.text, said, out.text)

    # TEST: INST-U-004
    def test_a_second_installation_beside_another_workstation_names_it(self):
        other = "sha256:" + "d246e473fd79" + "0" * 52
        code, out, _ = self.run_installer(self.yes("--name", "tensorquay-staging", "--port", "8081", "--network-pool",
                                                   "10.214.0.0/16"), system=FakeSystem(workstation=other))
        self.assertEqual(code, 0, out.text)
        self.assertIn("already has a Workstation image from another build (sha256:d246e473fd79)", out.text)
        self.assertNotIn("A second installation pulls", out.text)

    # TEST: INST-U-004
    def test_the_release_pull_has_four_hours(self):
        """Workstation is about 3.3 GB more: an hour wasn't enough on a slow line (review, 12 Dec 2026)."""
        timeouts = {}

        class Timed(FakeSystem):
            def run(self, args, *, env=None, capture=False, timeout=None):
                if args and str(args[0]).endswith("pull-images.sh"):
                    timeouts["pull"] = timeout
                return super().run(args, env=env, capture=capture, timeout=timeout)

        code, out, _ = self.run_installer(self.yes(), system=Timed())
        self.assertEqual(code, 0, out.text)
        self.assertEqual(timeouts["pull"], 4 * 3600)

