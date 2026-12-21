"""INST-U-005: a start that fails says what the gateway logged, beside test_install.py's cases of the installer (its
fakes and base case come from there)."""
import re
import shutil
import time
import unittest

from test_install import Case, FakeSystem, install
import shell

# The gateway's log of the 11 Dec 2026 first-hour check, as the probe of 12 Dec 2026 reproduced it: a sandbox pool that
# overlaps an empty Docker network (documentation addresses in place of the probe's). The first error
# names the cause; the last line only the start-up step.
POOL_CLASH_LOG = """\
{"timestamp":"2026-12-12T02:30:34.070131Z","level":"INFO","fields":{"message":"settings loaded","generation":1},\
"target":"tqa_gateway::settings"}
{"timestamp":"2026-12-12T02:30:34.085876Z","level":"ERROR","fields":{"message":"the sandbox network pool overlaps an \
existing network or route","conflict":"198.51.100.8/29","pool":"198.51.100.0/24"},\
"target":"tqa_sandbox::docker::sandbox_network"}
{"timestamp":"2026-12-12T02:30:34.085901Z","level":"ERROR","fields":{"message":"sandbox backend preflight failed",\
"stage":"configure","reason":"the sandbox network pool overlaps an existing network or route (see the log)"},\
"target":"tqa_gateway::manager"}
{"timestamp":"2026-12-12T02:30:34.085906Z","level":"ERROR","fields":{"message":"a start-up step failed",\
"step":"sandbox backend","cause":"sandbox configure failed: backend preflight failed"},"target":"tqa_gateway::startup"}
tqa-gateway: sandbox configure failed: backend preflight failed
"""
# name: (subnets, Compose project, TensorQuay instance)
NETWORKS = {"bridge": (["203.0.113.0/24"], "", ""), "tqa-clash-probe": (["198.51.100.8/29"], "", ""),
            "host": ([], "", ""),
            "tqa-sandboxes-old": (["192.0.2.8/29"], "tensorquay-old", "tqa-sandboxes-old"),
            "tqa-sbx-1": (["192.0.2.16/29"], "", "tqa-sandboxes-older")}
EXITED = " Container tqa-gateway-staging Started \ncontainer tqa-gateway-staging exited (1)\n"
# The engine's clock, a minute behind this computer's (Docker Desktop's VM after a sleep).
ENGINE_TIME = "2026-12-12T10:30:40.987654321+08:00"
ENGINE_UNIX = 1797042640


class LoggedSystem(FakeSystem):
    """test_install's scripted host whose stack fails to start, with the gateway's log (text, or made from the
    installation's files) and Docker's networks."""

    def __init__(self, log, *, networks=NETWORKS, log_fails=None, engine_time=ENGINE_TIME, **options):
        super().__init__(up_fails=lambda env: EXITED, **options)
        self.log, self.networks, self.log_fails, self.engine_time = log, networks, log_fails, engine_time

    def run(self, args, *, env=None, capture=False, timeout=None):
        if args == ["docker", "info", "--format", "{{.SystemTime}}"]:
            self.commands.append(list(args))
            if self.engine_time is None:
                raise shell.CommandFailed(args, 1, "Cannot connect to the Docker daemon")
            return self.engine_time + "\n"
        if args[:2] == ["docker", "compose"] and "logs" in args:
            self.commands.append(list(args))
            if self.log_fails:
                raise self.log_fails
            return self.log() if callable(self.log) else self.log
        if args[:3] == ["docker", "network", "ls"]:
            self.commands.append(list(args))
            return "".join(name + "\n" for name in self.networks)
        if args[:3] == ["docker", "network", "inspect"]:
            self.commands.append(list(args))
            assert args[4] == install.NETWORK_FORMAT, args
            return "".join("{}\t{}\t{}\t{}\n".format(name, self.networks[name][1], self.networks[name][2],
                                                       "".join(subnet + " " for subnet in self.networks[name][0]))
                           for name in args[5:])
        return super().run(args, env=env, capture=capture, timeout=timeout)


class FailedStart(Case):
    """INST-U-005: the installer says the gateway's first error after a failed start, with its fields; a sandbox pool
    that overlaps a Docker network also names that network and what to do, since a run again keeps the pool."""

    def staging(self):
        return self.yes("--name", "staging", "--port", "8081", "--network-pool", "198.51.100.0/24")

    def test_a_pool_clash_names_the_cause_the_docker_network_and_what_to_do(self):
        code, out, system = self.run_installer(self.staging(), system=LoggedSystem(POOL_CLASH_LOG))
        self.assertEqual(code, 3, out.text)
        lines = out.lines
        said = lines.index("The gateway says: the sandbox network pool overlaps an existing network or route "
                           "(conflict 198.51.100.8/29, pool 198.51.100.0/24)")
        self.assertIn("container tqa-gateway-staging exited (1)", lines[:said])
        self.assertEqual(lines[said + 1], "198.51.100.8/29 is Docker's network tqa-clash-probe: if nothing needs it, "
                                          "docker network rm tqa-clash-probe removes it.")
        self.assertEqual(lines[said + 2], install.POOL_HELP.format(self.install_dir))
        self.assertIn("{}/gateway.toml under [sandbox.network_pool]".format(self.install_dir), lines[said + 2])
        self.assertTrue(lines[said + 3].startswith("The files stay in "), lines[said + 3])
        self.assertNotIn("backend preflight failed", out.text)
        # Read from the start by the engine's clock (which stamps the log), not this computer's.
        logs = next(command for command in system.commands if "logs" in command)
        self.assertIn(int(logs[logs.index("--since") + 1]), (ENGINE_UNIX - 2, ENGINE_UNIX - 3))
        self.assertEqual(logs[-1], "gateway")

    def test_without_the_engines_clock_the_log_is_read_by_this_computers(self):
        before = int(time.time())
        code, out, system = self.run_installer(self.staging(), system=LoggedSystem(POOL_CLASH_LOG, engine_time=None))
        self.assertEqual(code, 3, out.text)
        self.assertTrue(any(line.startswith("The gateway says: the sandbox network pool") for line in out.lines))
        logs = next(command for command in system.commands if "logs" in command)
        self.assertTrue(before - 3 <= int(logs[logs.index("--since") + 1]) <= int(time.time()) - 2)

    def test_docker_s_own_network_is_never_offered_for_removal_and_a_maker_is_named(self):
        for conflict, words in (
                ("203.0.113.0/24", "203.0.113.0/24 is Docker's own network bridge, which stays: the pool must be "
                                   "another."),
                ("192.0.2.8/29", "192.0.2.8/29 is Docker's network tqa-sandboxes-old, made by the Compose project "
                                 "tensorquay-old: if nothing needs it, docker network rm tqa-sandboxes-old "
                                 "removes it."),
                ("192.0.2.16/29", "192.0.2.16/29 is Docker's network tqa-sbx-1, made by TensorQuay for "
                                  "tqa-sandboxes-older: if nothing needs it, docker network rm tqa-sbx-1 removes it.")):
            shutil.rmtree(self.install_dir, ignore_errors=True)
            log = ('{"level":"ERROR","fields":{"message":"the sandbox network pool overlaps an existing network or '
                   'route","conflict":"' + conflict + '","pool":"10.214.0.0/16"}}\n')
            code, out, _ = self.run_installer(self.staging(), system=LoggedSystem(log))
            self.assertEqual(code, 3, out.text)
            self.assertIn(words, out.lines)

    def test_the_cause_is_the_pool_clash_or_the_first_of_the_last_run_of_errors(self):
        earlier = '{"level":"ERROR","fields":{"message":"a connector could not be reached","connector":"mail"}}\n'
        info = '{"level":"INFO","fields":{"message":"settings loaded"}}\n'
        run = ('{"level":"ERROR","fields":{"message":"the database refused the connection"}}\n'
               '{"level":"ERROR","fields":{"message":"a start-up step failed","step":"database"}}\n')
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(earlier + info + run))
        self.assertEqual(code, 3, out.text)
        self.assertIn("The gateway says: the database refused the connection", out.lines)
        self.assertNotIn("connector", out.text)
        clash = POOL_CLASH_LOG.splitlines(keepends=True)[1]
        shutil.rmtree(self.install_dir, ignore_errors=True)
        code, out, _ = self.run_installer(self.staging(), system=LoggedSystem(clash + info + run))
        self.assertTrue(any(line.startswith("The gateway says: the sandbox network pool") for line in out.lines),
                        out.text)

    def test_a_log_that_isnt_utf8_ends_in_the_usual_report(self):
        failure = UnicodeDecodeError("utf-8", b"\xff", 0, 1, "invalid start byte")
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem("", log_fails=failure))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn("Traceback", out.text)
        self.assertNotIn("The gateway says", out.text)
        self.assertTrue(out.lines[-1].startswith("The files stay in "), out.lines[-1])

    def test_another_failure_says_the_first_error_without_the_pool_advice(self):
        log = ('{"level":"INFO","fields":{"message":"settings loaded"}}\n'
               '{"level":"ERROR","fields":{"message":"the database refused the connection","attempts":3}}\n'
               '{"level":"ERROR","fields":{"message":"a start-up step failed","step":"database"}}\n'
               'tqa-gateway: database: connection refused\n')
        code, out, system = self.run_installer(self.yes(), system=LoggedSystem(log))
        self.assertEqual(code, 3, out.text)
        self.assertIn("The gateway says: the database refused the connection (attempts 3)", out.lines)
        self.assertNotIn("network pool", out.text)
        # No network is looked up for pool advice; the name check's list before the start (INST-U-010) isn't one.
        self.assertFalse([command for command in system.commands if command[:2] == ["docker", "network"]
                          and command[-1] != install.PROJECT_NETWORKS_FORMAT])

    def test_a_log_without_an_error_gives_the_last_words_and_an_unreadable_log_nothing_more(self):
        log = ('{"level":"INFO","fields":{"message":"settings loaded"}}\n'
               'tqa-gateway: reading gateway.toml: no such file\n')
        code, out, _ = self.run_installer(self.yes(), system=LoggedSystem(log))
        self.assertEqual(code, 3, out.text)
        self.assertIn("The gateway says: reading gateway.toml: no such file", out.lines)
        no_container = shell.CommandFailed(["docker", "compose"], 1, "service \"gateway\" has no container")
        for system in (LoggedSystem("", log_fails=no_container),
                       LoggedSystem('{"level":"INFO","fields":{}}\nnot json\n')):
            shutil.rmtree(self.install_dir, ignore_errors=True)
            code, out, _ = self.run_installer(self.yes(), system=system)
            self.assertEqual(code, 3, out.text)
            self.assertNotIn("The gateway says", out.text)
            self.assertIn("Starting the stack failed.", out.lines)
            self.assertTrue(out.lines[-1].startswith("The files stay in "), out.lines[-1])

    def test_a_conflict_no_docker_network_has_names_none_and_secrets_never_show(self):
        def log():
            compose = (self.install_dir / "compose.env").read_text()
            password = re.search(r"^TQA_POSTGRES_PASSWORD=(\w+)$", compose, re.M)[1]
            self.password = password
            return ('{"level":"ERROR","fields":{"message":"the sandbox network pool overlaps an existing network or '
                    'route","conflict":"198.51.100.64/26","pool":"198.51.100.0/24","dsn":"postgres://tqa:' + password
                    + '@postgres/tqa"}}\n')
        code, out, _ = self.run_installer(self.staging(), system=LoggedSystem(log))
        self.assertEqual(code, 3, out.text)
        self.assertNotIn(self.password, out.text)
        self.assertIn("dsn postgres://tqa:[REDACTED]@postgres/tqa", out.text)
        self.assertNotIn("Docker's network", out.text)
        self.assertIn(install.POOL_HELP.format(self.install_dir), out.lines)


if __name__ == "__main__":
    unittest.main()
