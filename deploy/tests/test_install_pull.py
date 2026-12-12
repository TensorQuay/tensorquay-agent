"""REL-U-018: the installer's own pulls (the runtime image, and the gateway and web images through Compose) are tried
once more when the registry times out, beside test_install.py's cases of the installer (its fakes and base case come
from there). deploy/pull-images.sh's retry, which the installer's release pull runs, is in test_pull_images.py."""
import shutil

from test_install import Case, FakeSystem, shell

# The daemon's answer in 18.4.0's release check (REL-U-018).
TIMEOUT = ('failed to resolve reference "ghcr.io/tensorquay/tensorquay-agent-gateway:18.1.0": failed to do request: '
           'Head "https://ghcr.io/v2/...": net/http: timeout awaiting response headers')


class OwnPulls(Case):
    # TEST: REL-U-018
    def test_a_registry_timeout_on_the_installers_own_pull_is_tried_once_more(self):
        system = FakeSystem(pull_errors=[TIMEOUT])
        code, out, _ = self.run_installer(self.yes(), system=system)
        self.assertEqual(code, 0, out.text)
        pulls = [command for command in system.commands if command[:2] == ["docker", "compose"] and "pull" in command]
        self.assertEqual(len(pulls), 2)
        self.assertEqual(pulls[0], pulls[1])
        self.assertGreaterEqual(system.slept, shell.PULL_RETRY_SECONDS)
        self.assertIn("The image registry didn't answer in time; trying once more in 10 s…", out.text)
        self.assertIn("Ready. Open", out.text)

    # TEST: REL-U-018
    def test_a_second_timeout_or_another_refusal_on_the_installers_pull_is_final(self):
        for errors, tries in (([TIMEOUT, TIMEOUT], 2), (["pull access denied for ghcr.io/tensorquay/"
                                                          "tensorquay-agent-web, repository does not exist"], 1)):
            with self.subTest(errors=errors):
                system = FakeSystem(pull_errors=errors)
                code, out, _ = self.run_installer(self.yes(), system=system)
                self.assertEqual(code, 3, out.text)
                pulls = [command for command in system.commands
                         if command[:2] == ["docker", "compose"] and "pull" in command]
                self.assertEqual(len(pulls), tries)
                self.assertIn("Pulling the gateway and web images failed.", out.text)
                self.assertIn(errors[-1], out.text)
                self.assertFalse([command for command in system.commands
                                  if command[:2] == ["docker", "compose"] and "up" in command])
                # The next case installs again into a folder this one left (a failed start keeps its files).
                shutil.rmtree(self.install_dir, ignore_errors=True)
