"""REL-U-017: deploy/install.sh --microvms, beside test_install.py's cases of the installer (its fakes and base case
come from there)."""
import shutil
import unittest
from unittest import mock

from test_install import Case, install


class MicroVMsFlag(Case):
    """REL-U-017: --microvms checks the host before anything is written, and adds microVMs once the installation is
    ready with Docker; a failure there leaves it running with Docker (exit 5) and says how to add them later."""

    def test_a_host_not_ready_for_microvms_stops_before_anything_is_written(self):
        import microvms
        refusal = install.Refused("This computer isn't ready for microVMs yet")
        with mock.patch.object(microvms.MicroVMs, "host", side_effect=refusal):
            code, out, _ = self.run_installer(self.yes("--microvms"))
        self.assertEqual(code, 2)
        self.assertIn("isn't ready for microVMs", out.lines[-1])
        self.assert_nothing_written()

    def test_microvms_are_added_once_ready_and_a_failure_leaves_docker_running(self):
        import microvms
        with mock.patch.object(microvms.MicroVMs, "host"), \
                mock.patch.object(microvms.MicroVMs, "run", return_value=0) as added:
            code, out, _ = self.run_installer(self.yes("--microvms"))
        self.assertEqual(code, 0, out.text)
        added.assert_called_once()
        self.assertTrue(any(line.startswith("Ready. Open") for line in out.lines))
        failed = install.StepFailed("Building the guest kernel failed.")
        shutil.rmtree(self.install_dir)
        with mock.patch.object(microvms.MicroVMs, "host"), \
                mock.patch.object(microvms.MicroVMs, "run", side_effect=failed):
            code, out, _ = self.run_installer(self.yes("--microvms"))
        self.assertEqual(code, 5, out.text)
        self.assertEqual(out.lines[-2], "Building the guest kernel failed.")
        self.assertIn("It runs with Docker", out.lines[-1])
        self.assertIn("deploy/microvms.sh with --install-dir", out.lines[-1])

    def test_a_dry_run_says_microvms_would_follow(self):
        import microvms
        with mock.patch.object(microvms.MicroVMs, "host"):
            code, out, _ = self.run_installer(self.yes("--microvms", "--dry-run"))
        self.assertEqual(code, 0, out.text)
        self.assertIn("Would then add microVMs beside Docker", out.lines[-1])
        self.assert_nothing_written()


if __name__ == "__main__":
    unittest.main()
