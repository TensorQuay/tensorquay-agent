"""The installation cases without Docker: the lines they read out of the guides are there, and their script is one the
scripted model takes."""

import unittest
from unittest.mock import Mock, patch

import installation_stack as installation


class InstallationTests(unittest.TestCase):
    def test_the_guides_hold_what_the_cases_read_out_of_them(self):
        lines = installation.between("docs/admin-guide/settings-people.md",
                                     "For scripts, and for an installation made by hand", "sh")
        self.assertIn("/tqa-gateway reset-password ana@example.com", lines)
        proxy = installation.between("docs/admin-guide/README.md",
                                     "With `tls internal`, Caddy makes a certificate authority", "")
        self.assertIn("reverse_proxy localhost:8080", proxy)
        for name, language, words in (("SKILL.md", "markdown", "name: " + installation.SKILL),
                                      ("summarise.py", "python", "grand total")):
            self.assertIn(words, installation.between(
                "docs/developers/skills.md", "`{}/{}`:\n".format(installation.SKILL, name), language))

    def test_the_script_keeps_the_scripted_model_s_bounds(self):
        # crates/tqa-testkit/src/standalone/scenario.rs: a delay up to 1000 ms, 1 to 128 events.
        for response in installation.SCENARIO["responses"]:
            self.assertLessEqual(response.get("delay_ms", 0), 1000)
            self.assertTrue(1 <= len(response["events"]) <= 128)


class SmallDiskTests(unittest.TestCase):
    def commands(self, engine):
        ran = []

        def command(arguments):
            ran.append(arguments)
            return engine if arguments[1] == "info" else "sha256:" + "a" * 64
        stack = Mock(env={"TQA_RUNTIME_IMAGE": "image"}, command=command)
        with patch.object(installation.soak_disk, "engine_child_pid", return_value=7), \
                patch.dict(installation.os.environ, {"XDG_RUNTIME_DIR": "/run/user/1"}):
            disk = installation.small_disk(stack, "/tmp/storage")
        disk.mount()
        disk.unmount()
        disk.unmount()
        return ran[2:]

    def test_the_small_disk_is_mounted_where_the_engine_sees_it(self):
        mounted, gone = self.commands("[name=rootless]")
        self.assertEqual(mounted[0], "nsenter")
        self.assertEqual(gone[-2:], ["umount", "/tmp/storage"])
        mounted, gone = self.commands("[name=apparmor]")
        self.assertEqual(mounted[:5], ["sudo", "-n", "mount", "-t", "tmpfs"])
        self.assertEqual(gone, ["sudo", "-n", "umount", "/tmp/storage"])


if __name__ == "__main__":
    unittest.main()
