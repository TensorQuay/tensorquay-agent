"""INST-U-006 (ADR-0043): deploy/install.sh --reset-password <email> prints a one-time reset link from the installation,
for an administrator who has forgotten their own password, beside test_install.py's cases of the installer (its fakes
and base case come from there). The link is a credential: it is printed once, and goes to no file and no other line."""
import subprocess
import unittest
from unittest import mock

from test_install import Case, FakeSystem, install, shell

LINK = "https://agent.example.org/reset/synthetic-reset-token-0123456789abcdefghijklmnopqr"
STOPPED = 'service "gateway" is not running\n'
# The gateway's own log line, which its tracing writes to standard output before the link (TQA_LOG defaults to info).
LOGGED = ('{"timestamp":"2026-12-15T07:00:00Z","level":"INFO","fields":{"message":"password reset link made from the '
          'host","user_id":"0195d8c0-0000-7000-8000-000000000001"},"target":"tqa_gateway::auth::reset"}\n')
DB_WORD = "fixture database word"


class ResetSystem(FakeSystem):
    """The installer's fake host, with the gateway's container answering `reset-link` as told."""

    def __init__(self, *, stdout=LINK + "\n", stderr=None, code=1, **more):
        super().__init__(**more)
        self.reset = (stdout, stderr, code)

    def run(self, args, *, env=None, capture=False, timeout=None):
        if "exec" in args:
            self.commands.append(list(args))
            self.environments.append(env)
            stdout, stderr, code = self.reset
            if stderr is not None:
                raise shell.CommandFailed(args, code, stderr)
            return stdout
        return super().run(args, env=env, capture=capture, timeout=timeout)


class ResetPassword(Case):
    """INST-U-006: --reset-password finds the installation as --microvms does and runs the gateway's own reset-link in
    its container; it prints only the link, and says plainly why when it can't make one."""

    def installed(self):
        self.install_dir.mkdir(parents=True)
        (self.install_dir / "compose.env").write_text(
            "TQA_HTTP_PORT=8080\nTQA_GATEWAY_IMAGE=tqa-gateway:18.6.0\nTQA_POSTGRES_PASSWORD={}\n".format(DB_WORD))
        (self.install_dir / "gateway.toml").write_text("[runtime]\nimage = \"tqa-runtime:18.6.0\"\n")
        return sorted(path.name for path in self.install_dir.iterdir())

    def reset(self, system, email="ana@example.org"):
        return self.run_installer(["--reset-password", email], system=system)

    def test_prints_only_the_link_made_in_the_gateways_container(self):
        before = self.installed()
        system = ResetSystem()
        code, out, _ = self.reset(system, "Ana@Example.org")
        self.assertEqual(code, 0, out.text)
        self.assertEqual(out.lines, [LINK])
        self.assertEqual(system.commands, [[
            "docker", "compose", "--env-file", str(self.install_dir / "compose.env"), "-f",
            "deploy/compose/docker.yml", "exec", "-T", "gateway", "/tqa-gateway", "reset-link", "Ana@Example.org",
            "/etc/tqa/gateway.toml"]])
        # This shell's own TQA_ settings never point Compose at another installation (as for every installer command).
        self.assertIsNotNone(system.environments[0])
        self.assertFalse([name for name in system.environments[0] if name.startswith(("TQA_", "COMPOSE_"))
                          and name != "TQA_IMAGE_REGISTRY"])
        # Nothing is written: the link goes to no file.
        self.assertEqual(sorted(path.name for path in self.install_dir.iterdir()), before)
        for path in self.install_dir.rglob("*"):  # the fixture's own files, unchanged
            self.assertNotIn("synthetic-reset-token", path.read_text(), path)

    def test_the_gateways_own_log_lines_beside_the_link_are_not_printed(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stdout=LOGGED + LINK + "\n" + LOGGED))
        self.assertEqual(code, 0, out.text)
        self.assertEqual(out.lines, [LINK])

    def test_two_links_are_a_failure_and_neither_is_printed(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stdout=LINK + "\n" + LINK + "x\n"))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn("synthetic-reset-token", out.text)

    def test_an_address_the_gateway_accepts_without_a_dotted_domain_is_sent_on(self):
        self.installed()
        system = ResetSystem()
        code, out, _ = self.reset(system, "ops@intranet")
        self.assertEqual(code, 0, out.text)
        self.assertEqual(system.commands[0][-2], "ops@intranet")

    def test_a_failures_report_never_shows_the_installations_secrets(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(
            stderr="tqa-gateway: database unavailable (postgres://tqa:{}@postgres/gateway)\n".format(DB_WORD)))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn(DB_WORD, out.text)
        self.assertIn("[REDACTED]", out.text)

    def test_a_missing_installation_is_said_with_how_to_name_one(self):
        system = ResetSystem()
        code, out, _ = self.reset(system)
        self.assertEqual(code, 2, out.text)
        self.assertIn("No installation in {}".format(self.install_dir), out.lines[-1])
        self.assertIn("--install-dir", out.lines[-1])
        self.assertEqual(system.commands, [])
        self.assert_nothing_written()

    def test_a_malformed_email_is_refused_before_anything_runs(self):
        self.installed()
        system = ResetSystem()
        for email in ("ana", "ana@", "@intranet", "ana @example.org", "ana@a@b"):
            with self.subTest(email):
                code, out, _ = self.reset(system, email)
                self.assertEqual(code, 2, out.text)
                self.assertIn("Give an email address", out.lines[-1])
        self.assertEqual(system.commands, [])

    def test_an_email_no_active_account_uses_is_said_plainly(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stderr="tqa-gateway: no account uses that email\n"))
        self.assertEqual(code, 2, out.text)
        self.assertEqual(out.lines, ["No active account uses ana@example.org. Check the address in Settings › People, "
                                     "or ask another administrator."])

    def test_a_disabled_account_is_said_with_who_can_enable_it(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(
            stderr="tqa-gateway: operation conflicts with current state: account_disabled\n"))
        self.assertEqual(code, 2, out.text)
        self.assertEqual(out.lines, ["The account ana@example.org is disabled. Another administrator enables it in "
                                     "Settings › People; then run this again."])

    def test_a_refused_address_names_the_administrators_and_the_line_to_run(self):
        """18.6.3: whoever is locked out can't look an address up in Settings, nor ask an administrator who is them."""
        self.installed()
        named = "administrator: ana@example.org\nadministrator: root@intranet\n"
        for refusal, first in (
                ("tqa-gateway: no account uses that email\n", "No active account uses an@example.org."),
                ("tqa-gateway: operation conflicts with current state: account_disabled\n",
                 "The account an@example.org is disabled.")):
            with self.subTest(first):
                code, out, _ = self.reset(ResetSystem(stderr=LOGGED + named + refusal), "an@example.org")
                self.assertEqual(code, 2, out.text)
                self.assertEqual("\n".join(out.lines).splitlines(), [
                    first + " These administrators can sign in:", "  ana@example.org", "  root@intranet",
                    "For a link, run this with the address you want:",
                    "  deploy/install.sh --reset-password ana@example.org --install-dir {}".format(self.install_dir)])

    def test_a_stopped_gateway_is_said_with_how_to_start_it(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stderr=STOPPED))
        self.assertEqual(code, 2, out.text)
        self.assertEqual(len(out.lines), 1, out.text)
        self.assertIn("The gateway isn't running", out.lines[0])
        self.assertIn("docker compose --env-file {} -f deploy/compose/docker.yml up -d --no-build --wait".format(
            self.install_dir / "compose.env"), out.lines[0])

    def test_any_other_failure_says_the_command_and_its_words(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stderr="tqa-gateway: database unavailable\n"))
        self.assertEqual(code, 3, out.text)
        self.assertEqual(out.lines[0], "Making the reset link failed.")
        self.assertIn("database unavailable", out.text)

    def test_an_answer_that_is_not_one_link_is_a_failure_and_is_not_printed(self):
        self.installed()
        code, out, _ = self.reset(ResetSystem(stdout="something else\nand more\n"))
        self.assertEqual(code, 3, out.text)
        self.assertIn("printed no reset link", out.text)
        self.assertNotIn("something else", out.text)

    def host_reset(self, failure):
        """--reset-password through the real HostSystem, its subprocess failing as `failure`."""
        self.installed()
        system = install.HostSystem(install.REPOSITORY)
        with mock.patch.object(install.subprocess, "run", side_effect=failure):
            return self.run_installer(["--reset-password", "ana@example.org"], system=system)

    def test_a_command_that_times_out_is_a_failure_said_in_words_not_a_traceback(self):
        code, out, _ = self.host_reset(subprocess.TimeoutExpired(["docker"], 120))
        self.assertEqual(code, 3, out.text)
        self.assertEqual(out.lines[0], "Making the reset link failed.")
        self.assertIn("timed out after 120 s", out.text)

    def test_docker_missing_is_a_failure_said_in_words_not_a_traceback(self):
        code, out, _ = self.host_reset(FileNotFoundError(2, "No such file or directory", "docker"))
        self.assertEqual(code, 3, out.text)
        self.assertEqual(out.lines[0], "Making the reset link failed.")
        self.assertIn("No such file or directory", out.text)

    def test_it_goes_with_install_dir_only(self):
        for more in (["--yes"], ["--microvms"], ["--dry-run"], ["--admin-email", "ana@example.org"]):
            with self.subTest(more), self.assertRaises(SystemExit):
                install.parse(["--reset-password", "ana@example.org", *more])
        args = install.parse(["--reset-password", "ana@example.org", "--install-dir", "/srv/tqa"])
        self.assertEqual((args.reset_password, args.install_dir), ("ana@example.org", "/srv/tqa"))


if __name__ == "__main__":
    unittest.main()
