"""INST-U-052: the installer's first start is never retried by Docker, so a start that fails is read at once; once the
installation is ready, the guide's own `up` gives the database and the gateway their restart policy (the database-stops
design, D2). Until the installer has finished once, a rerun starts the same way; a person's own `up` never uses the
first-start file."""
import unittest

from test_install import Case, FakeSystem, install, shell

FIRST_START = ["-f", "deploy/compose/first-start.yml"]


def ups(system):
    """The installer's `docker compose … up` commands, each as whether it named the first-start file."""
    return [" ".join(FIRST_START) in " ".join(command) for command in system.commands
            if command[:2] == ["docker", "compose"] and "up" in command]


class PlainUpFails(FakeSystem):
    """A host whose `up` without the first-start file fails: the start after Ready."""

    def run(self, args, **kwargs):
        if args[:2] == ["docker", "compose"] and "up" in args and " ".join(FIRST_START) not in " ".join(args):
            self.commands.append(list(args))
            raise shell.CommandFailed(args, 1, "boom")
        return super().run(args, **kwargs)


class FirstStart(Case):
    # TEST: INST-U-052
    def test_the_first_start_is_not_retried_and_the_guide_s_up_follows_once_ready(self):
        code, out, system = self.run_installer(self.yes())
        self.assertEqual(code, 0, out.text)
        self.assertEqual(ups(system), [True, False], system.commands)
        # The second comes once the administrator exists, before the installer is finished.
        commands = [" ".join(command) for command in system.commands]
        plain = next(index for index, command in enumerate(system.commands)
                     if command[:2] == ["docker", "compose"] and "up" in command and not ups_named(command))
        self.assertTrue(commands[plain].endswith("-f deploy/compose/docker.yml up -d --no-build --wait"),
                        commands[plain])
        self.assertTrue(any(url.endswith("/auth/bootstrap") for _, url, _, _ in system.requests))
        self.assertFalse((self.install_dir / install.UNFINISHED).exists())

    # TEST: INST-U-052
    def test_a_first_start_that_fails_is_said_at_once_and_not_started_again(self):
        code, out, system = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        self.assertEqual(ups(system), [True])
        self.assertIn("Starting the stack failed", out.text)

    # TEST: INST-U-052
    def test_a_rerun_before_the_finish_starts_with_the_file_and_one_after_starts_nothing(self):
        code, out, system = self.run_installer(self.yes(), system=PlainUpFails())
        self.assertNotEqual(code, 0, out.text)
        self.assertEqual(ups(system), [True, False])
        # Not finished: a rerun starts the same way, then the guide's up.
        self.assertTrue((self.install_dir / install.UNFINISHED).is_file())
        code, out, system = self.run_installer(self.yes(), system=FakeSystem(setup_required=False,
                                                                            test_model="f" * 64))
        self.assertEqual(code, 0, out.text)
        self.assertEqual(ups(system), [True, False])
        # Finished: a run after starts nothing (the person's own `up` is the guide's line, without the file).
        code, out, system = self.run_installer(self.yes())
        self.assertEqual((code, ups(system)), (2, []))

    # TEST: INST-U-052
    def test_the_preview_names_both_starts(self):
        code, out, system = self.run_installer(self.yes("--dry-run"))
        self.assertEqual(code, 0, out.text)
        self.assertIn(" ".join(FIRST_START) + " up -d --no-build --wait", out.text)
        self.assertIn("then, once it is ready, docker compose --env-file {} -f deploy/compose/docker.yml up -d "
                      "--no-build --wait.".format(self.install_dir / "compose.env"), out.text)


def ups_named(command):
    return " ".join(FIRST_START) in " ".join(command)


if __name__ == "__main__":
    unittest.main()
