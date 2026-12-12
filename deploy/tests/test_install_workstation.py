"""INST-U-004: a new installation gets Workstation by default, beside test_install.py's cases of the installer (its
fakes and base case come from there): --no-workstation keeps Minimal only, --workstation still works, and the two
never go together."""
import contextlib
import io
import shutil

from test_install import Case, install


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
