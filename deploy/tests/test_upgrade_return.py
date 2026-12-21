"""The only automatic return is from a start that never became ready."""
import hashlib
import json
from pathlib import Path
import re

from test_upgrade_change import Fixture
from test_upgrade_backup import DUMP
from upgrade_write_host import IDENTITY, OLD_RT, PGSQL, PRIVATE, Process, Writer, install
from shell import StepFailed

OID_SQL = "SELECT datname, oid FROM pg_database WHERE datname = 'gateway' OR datname LIKE 'gateway_%'"
ADMIN = ("psql", "-XAt", "-v", "ON_ERROR_STOP=1", "-U", "tqa", "-d", "postgres", "-c")
TASKS = ("docker", "ps", "-q", "--filter", "label=tqa.instance=pool", "--filter", "label=tqa.conversation")
NETWORK = ("docker", "network", "ls", "-q", "--filter", "label=com.docker.compose.project=blue",
           "--filter", "label=com.docker.compose.network=sandboxes")
STATE = "/install/storage/runtime-state"


class PowerLoss(BaseException):
    pass


class BrokenStart(Writer):
    def __init__(self, root, fault):
        super().__init__(root, fault)
        self.back = False
        self.asks = []
        self.dbs = {"gateway": "101"}
        self.dirs = {"runtime-state"}
        self.completed = set()
        self.commands[NETWORK] = "one"
        self.commands["docker", "network", "inspect", "one"] = [self.networks[0]]
        for role in ("gateway", "web", "postgres"):
            self.commands["docker", "image", "inspect", role + "-id"] = [{"Id": role + "-id"}]
        self.commands["docker", "container", "inspect", "a", "b"] = [
            {"Id": name, "Config": {"Labels": {"tqa.instance": "pool", "tqa.conversation": "task-" + name}}}
            for name in ("a", "b")]
        self.helper = ("docker", "run", "--rm", "--network", "none", "--user", "0:0", "--mount",
                       f"type=bind,source={self.folder},target=/install", install.TOYBOX)

    @property
    def saved(self):
        return self.compose[:-1] + (str(next(self.backups.iterdir()) / "docker.yml"),)

    @property
    def pg(self):
        return self.saved + ("exec", "-T", "postgres")

    def ask(self, prompt):
        self.asks.append(prompt)
        return not ("Go back" in prompt and self.fault == "decline")

    def launch(self, args):
        if not self.back:
            return super().launch(args)
        assert tuple(args) == self.saved + ("up", "-d", "--no-build", "--no-deps", "--wait",
                                             "--wait-timeout", "900", "web", "gateway")
        self.calls.append(tuple(args))
        assert self.dbs["gateway"] in self.completed
        for name, data in self.initial.items():
            assert (self.folder / name).read_bytes() == data
        assert self.tags["tqa-runtime:minimal"] == OLD_RT
        assert not self.commands[TASKS] and "runtime-state" not in self.dirs
        self.order.append("earlier")
        self.changed = self.stopped = False
        return Process()

    def ready(self, port, timeout):
        if self.changed and not self.back:
            return False
        if self.back and self.fault == "earlier-503":
            return False
        return super().ready(port, timeout)

    def services(self, project, timeout=10):
        items = super().services(project, timeout)
        if self.changed and self.fault != "503":
            items["gateway"]["State"] = dict(Running=False, Status="exited")
        return items

    def stream(self, command, *, source=None, dest=None):
        cmd = tuple(command)
        if cmd[:len(self.pg)] != self.pg:
            return super().stream(command, source=source, dest=dest)
        self.calls.append(cmd)
        assert source.read() == DUMP
        if cmd == self.pg + ("pg_restore", "--file=/dev/null"):
            self.order.append("verify")
            return
        prefix = self.pg + ("pg_restore", "-U", "tqa", "--exit-on-error", "-d")
        assert cmd[:-1] == prefix and cmd[-1].startswith("gateway_restore_") and self.stopped
        self.order.append("restore")
        if self.fault == "restore":
            raise StepFailed(PRIVATE)
        self.completed.add(self.dbs[cmd[-1]])

    def run(self, *args, **kwargs):
        assert "dropdb" not in args and "DROP DATABASE" not in str(args).upper()
        if not self.changed and not self.back:
            return super().run(*args, **kwargs)
        self.calls.append(args)
        if args == self.saved + ("stop", "web", "gateway"):
            if self.fault == "stop-new":
                raise StepFailed(PRIVATE)
            self.stopped = self.back = True
            self.order.append("stop-new")
            return ""
        if args[:len(self.pg)] == self.pg:
            command = args[len(self.pg):]
            if command == ADMIN + (OID_SQL,):
                return "\n".join(k + "|" + v for k, v in self.dbs.items())
            if command[:5] == ("createdb", "-U", "tqa", "-O", "tqa"):
                name = command[-1]
                assert self.stopped and re.fullmatch("gateway_restore_[0-9a-z_]+", name)
                assert name not in self.dbs
                self.order.append("create")
                self.dbs[name] = str(100 + len(self.dbs) + 1)
                return ""
            if command[:-1] == ADMIN:
                swap = re.fullmatch(r"BEGIN; ALTER DATABASE gateway RENAME TO (gateway_before_[0-9a-z_]+); "
                                    r"ALTER DATABASE (gateway_restore_[0-9a-z_]+) RENAME TO gateway; COMMIT;", command[-1])
                assert swap and self.dbs[swap[2]] in self.completed and swap[1] not in self.dbs
                self.dbs[swap[1]] = self.dbs["gateway"]
                self.dbs["gateway"] = self.dbs.pop(swap[2])
                self.order.append("swap")
                if self.fault == "interrupt":
                    raise KeyboardInterrupt
                if self.fault == "power-loss":
                    raise PowerLoss
                return ""
            if command == PGSQL + (IDENTITY,):
                if self.back and self.fault == "return-postgres":
                    raise StepFailed(PRIVATE)
                return "123456789"
            return super().run(*self.exec, *command, **kwargs)
        if args == ("docker", "stop", "a", "b"):
            self.order.append("end-tasks")
            self.commands[TASKS] = ""
            return ""
        for name in ("install.key", "secrets.toml"):
            readonly = self.helper[:-2] + (self.helper[-2] + ",readonly", self.helper[-1])
            if args == readonly + ("sha256sum", "/install/" + name):
                assert self.stopped
                return hashlib.sha256((self.folder / name).read_bytes()).hexdigest() + "  /install/" + name
        if args == self.helper + ("ls", "-1a", "/install/storage"):
            return "\n".join(self.dirs)
        if args[:-1] == self.helper + ("mv", STATE):
            assert args[-1].startswith(STATE + "-before-")
            assert not self.commands[TASKS] and Path(args[-1]).name not in self.dirs
            self.dirs.remove("runtime-state")
            self.dirs.add(Path(args[-1]).name)
            self.order.append("move")
            return ""
        return super().run(*args, **kwargs)


class Return(Fixture):
    def test_inst_u_038_automatic_only_when_never_ready(self):
        for fault in ("exited", "503"):
            with self.subTest(fault=fault):
                h = self.host(fault, BrokenStart)
                text = self.invoke(h, 4)
                self.assertFalse(h.asks)
                self.assertIn("18.5.0", text)
                self.assertEqual(h.order[6:], ["verify", "stop-new", "create", "restore", "swap", "end-tasks",
                                               "move", "earlier"])
                self.assertEqual(h.dbs["gateway"], "102")
                self.assertIn("dropdb -U tqa gateway_before_", text)
                self.assertIn("runtime-state-before-", text)
                self.assertEqual(h.snapshot()["steps"][-1], "returned")
                self.original(h)

    def test_inst_u_038_decline_return(self):
        h = self.host("decline", BrokenStart)
        self.invoke(h, 3, unattended=False)
        self.assertTrue(any("Go back" in question for question in h.asks))
        self.assertEqual(h.dbs, {"gateway": "101"})
        self.assertNotIn("restore", h.order)

    def test_inst_u_038_and_045_incomplete_restore_cannot_earn_exit_four(self):
        for fault in ("restore", "earlier-503"):
            with self.subTest(fault=fault):
                h = self.host(fault, BrokenStart)
                text = self.invoke(h, 3, manual_return=fault == "restore")
                self.assertEqual(len(h.dbs), 2)
                self.assertNotIn("rm -r --", text)
                self.assertNotIn("docker image rm", text)
                self.assertNotIn("dropdb", text)
                for name in h.dbs.keys() - {"gateway"}:
                    self.assertIn(name, text)
                if fault == "restore":
                    self.assertNotIn("swap", h.order)
                    self.assertEqual(h.dbs["gateway"], "101")

    def manual_names(self, text, attempt):
        for key in ("fresh", "prior"):
            self.assertIn(key + "=" + attempt[key], text.splitlines())
        self.assertIn("deploy/README.md, To go back after an incomplete automatic return", text)
        self.assertNotIn("dropdb", text)

    def test_inst_u_038_guide_recreates_only_the_reserved_restore_database(self):
        guide = (Path(__file__).resolve().parents[1] / "README.md").read_text()
        heading = "#### To go back after an incomplete automatic return"
        self.assertIn(heading, guide)
        section = guide.split(heading, 1)[1].split("\n### ", 1)[0]
        self.assertEqual([line.strip() for line in section.splitlines() if "dropdb" in line],
                         ['db dropdb -U tqa --if-exists "$fresh" &&'])
        commands = ['[ "$fresh" = "gateway_restore_$suffix" ]', '[ "$prior" = "gateway_before_$suffix" ]',
                    'pg_restore --file=/dev/null < "$backup/gateway.dump"',
                    'dropdb -U tqa --if-exists "$fresh"', 'createdb -U tqa -O tqa "$fresh"',
                    'pg_restore -U tqa -d "$fresh" --exit-on-error < "$backup/gateway.dump"',
                    'BEGIN', 'ALTER DATABASE gateway RENAME TO $prior',
                    'ALTER DATABASE $fresh RENAME TO gateway', 'COMMIT']
        for part in commands:
            self.assertIn(part, section)
            section = section.split(part, 1)[1]

    def test_inst_u_038_incomplete_return_names_the_manual_steps_on_failure_and_retry(self):
        for fault in ("stop-new", "return-postgres", "restore"):
            with self.subTest(fault=fault):
                h = self.host(fault, BrokenStart)
                text = self.invoke(h, 3, manual_return=True)
                self.assertIn("Keep all copies", text)
                self.assertIn(str(next(h.backups.iterdir())), text)
                locator = h.folder / ".tqa-upgrade.json"
                before = locator.read_bytes()
                record = json.loads(before)
                self.assertEqual("return", record["operation"])
                self.assertIs(record["attempt"]["complete"], False)
                self.manual_names(text, record["attempt"])
                self.assertEqual(h.dbs["gateway"], "101")
                self.assertEqual(record["attempt"]["fresh"] in h.dbs, fault == "restore")
                self.assertNotIn("swap", h.order)
                saved = h.dbs.copy(), h.order.copy(), h.snapshot()
                h.fault = ""
                for options in ([], ["--check"], ["--dry-run"]):
                    again = self.invoke(h, 2, *options, manual_return=True)
                    self.assertIn("Nothing was changed.", again)
                    self.assertIn(".tqa-upgrade.json", again)
                    self.manual_names(again, record["attempt"])
                    self.assertEqual(before, locator.read_bytes())
                    self.assertEqual(saved, (h.dbs, h.order, h.snapshot()))

    def test_inst_u_038_return_interrupted_after_rename(self):
        for fault in ("power-loss", "interrupt"):
            with self.subTest(fault=fault):
                h = self.host(fault, BrokenStart)
                if fault == "power-loss":
                    with self.assertRaises(PowerLoss):
                        self.invoke(h, 3)
                else:
                    self.invoke(h, 3)
                self.assertEqual(h.order[-1], "swap")
                self.assertEqual(h.dbs["gateway"], "102")
                h.fault = ""
                locator = h.folder / ".tqa-upgrade.json"
                before = locator.read_bytes()
                self.assertIs(json.loads(before)["attempt"]["complete"], True)
                saved = h.dbs.copy(), h.order.copy(), h.snapshot()
                for option in ("--check", "--dry-run"):
                    with self.subTest(option=option):
                        text = self.invoke(h, 2, option)
                        self.assertIn("Run the upgrade again to finish the verified return.", text)
                        self.assertIn("Nothing was changed.", text)
                        self.assertEqual(before, locator.read_bytes())
                        self.assertEqual(saved, (h.dbs, h.order, h.snapshot()))
                self.invoke(h, 4)
                self.assertFalse(locator.exists())
                for step in ("create", "restore", "swap", "move", "earlier"):
                    self.assertEqual(h.order.count(step), 1)
                self.original(h)
