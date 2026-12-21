"""Scripted image, service and storage transitions for the upgrade tests. Unknown commands fail."""
import json
from pathlib import Path
import sys

from upgrade_host import Host, PIN
from test_upgrade_backup import BLOB, DUMP

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "deploy/tools"))
import install
import upgrade
from shell import StepFailed

REGISTRY = "registry.example.org"
NEW_PG = PIN.replace("a" * 64, "e" * 64)
OLD_RT = "sha256:" + "b" * 64
PGSQL = ("psql", "-XAt", "-U", "tqa", "-d", "gateway", "-c")
IDENTITY = "SELECT system_identifier FROM pg_control_system()"
ROLES = ("runtime", "gateway", "web")
TARGETS = {role: "sha256:" + str(i) * 64 for i, role in enumerate(ROLES, 1)}
REFS = {role: f"{REGISTRY}/tensorquay-agent-{role}@{uid}" for role, uid in TARGETS.items()}
RELEASE = {role: f"{REGISTRY}/tensorquay-agent-{role}:18.5.1" for role in ROLES}
PRIVATE = "hidden-value postgres://user:password@db/gateway"


class Process:
    def poll(self):
        return 0


class Writer(Host, upgrade.System):
    def __init__(self, root, fault=""):
        Host.__init__(self, root)
        upgrade.System.__init__(self, root)
        self.fault = fault
        self.env = self.folder / "compose.env"
        self.config = self.folder / "gateway.toml"
        self.env.write_text(self.env.read_text() + "TQA_POSTGRES_PASSWORD=hidden-value\n")
        if not fault:
            self.env.write_text(self.env.read_text().replace("web:stable", "web:stable  # keep"))
        (self.folder / "models.toml").write_text("# " + PRIVATE + "\n")
        self.config.write_text(self.config.read_text().replace('"\n', '" # unchanged\n') + "# " + PRIVATE + "\n")
        for name in ("install.key", "secrets.toml"):
            (self.folder / name).write_text(PRIVATE)
        self.initial = {p.name: p.read_bytes() for p in self.folder.iterdir()}
        self.networks[1]["Containers"] = {}
        self.commands["docker", "image", "inspect", PIN][0]["Config"] = {"Env": ["PG_MAJOR=18"]}
        self.commands[self.query] = "18.6\n180006\n9309|f"
        self.commands[self.exec + PGSQL + (IDENTITY,)] = "123456789"
        self.commands["git", "show", "refs/tags/v18.5.0:deploy/compose/docker.yml"] = BLOB.decode()
        for version in ("18.5.0", "18.5.1"):
            self.commands["git", "show", f"refs/tags/v{version}:crates/tqa-types/src/limits.rs"] = (
                "pub const MIN_RUNTIME_REVISION: u16 = 10;")
        self.commands["docker", "image", "inspect", OLD_RT][0].update(
            Id=OLD_RT, Config={"Labels": {"org.tensorquay.environment": "minimal", "org.tensorquay.protocol-revision": "17"}})
        self.containers[-1]["Mounts"] = [{"Destination": "/var/lib/postgresql", "Name": "volume-1"}]
        for item in self.containers:
            item["State"] = {"Running": True, "Health": {"Status": "healthy"}}
        self.backups = root / "backups"
        self.backups.mkdir()
        self.compose = self.exec[:-3]
        mount = dict(source="postgres", type="volume", target="/var/lib/postgresql")
        self.commands[self.compose + ("config", "--format", "json")] = {
            "services": {"postgres": dict(volumes=[mount], environment=dict(POSTGRES_PASSWORD=PRIVATE))},
            "volumes": {"postgres": dict(name="other" if fault == "new-volume" else "volume-1")}}
        self.commands["docker", "volume", "inspect", "volume-1"] = [dict(Name="volume-1", Labels={
            "com.docker.compose.project": "blue", "com.docker.compose.volume": "postgres"})]
        self.tags = {"tqa-runtime:base": OLD_RT, "tqa-runtime:minimal": OLD_RT}
        self.order = []
        self.stopped = False
        self.changed = False
        self.elapsed = 0
        self.pg_image = "postgres-id"
        self.ready_ports = []

    def engine_lock(self):
        return super().engine_lock(self.repository)

    def now(self):
        return self.elapsed

    def sleep(self, seconds):
        self.elapsed += seconds
        assert self.elapsed <= 2000

    def services(self, project, timeout=10):
        assert project == "blue" and timeout > 0
        services = {item["Id"]: item.copy() for item in self.containers}
        for name in ("gateway", "web"):
            if self.changed:
                services[name]["Image"] = TARGETS[name]
                if self.fault == "wrong-" + name:
                    services[name]["Image"] = "other"
            if self.stopped or (self.changed and self.fault == "exited"):
                services[name]["State"] = {"Running": False, "Status": "exited"}
        services["postgres"]["Image"] = self.pg_image
        return services

    def ready(self, port, timeout):
        self.ready_ports.append(port)
        return not self.stopped and not (self.changed and self.fault in ("exited", "503"))

    def runtime(self, folder, timeout):
        assert folder == self.folder
        return (TARGETS["runtime"] if self.changed else OLD_RT), "17"

    def launch(self, args):
        self.calls.append(tuple(args))
        assert tuple(args) == self.compose + ("up", "-d", "--no-build", "--no-deps", "--wait", "--wait-timeout",
                                              "900", "web", "gateway"), args
        self.order.append("up")
        assert REFS["gateway"] in self.env.read_text() and REFS["web"] in self.env.read_text()
        assert TARGETS["runtime"] in self.config.read_text()
        assert self.snapshot()["verified"]
        self.changed = True
        self.stopped = False
        return Process()

    def snapshot(self):
        files = list(self.backups.glob("*/backup.json"))
        assert len(files) == 1
        return json.loads(files[0].read_text())

    def stream(self, command, *, source=None, dest=None):
        cmd = tuple(command)
        self.calls.append(cmd)
        assert self.stopped
        helper = ("docker", "run", "--rm", "--network", "none", "--mount",
                  f"type=bind,src={self.folder},dst=/install,readonly", install.TOYBOX, "cat")
        if cmd == self.exec + ("pg_dump", "-U", "tqa", "-d", "gateway", "--format=custom"):
            self.order.append("dump")
            if self.fault == "dump":
                raise StepFailed(PRIVATE)
            if self.fault == "disk":
                raise OSError(28, PRIVATE)
            dest.write(DUMP[:3] if self.fault == "short" else DUMP)
        elif cmd == self.exec + ("pg_restore", "--file=/dev/null"):
            self.order.append("readback")
            if source.read() != DUMP or self.fault == "readback":
                raise StepFailed(PRIVATE)
        elif cmd in (helper + ("/install/install.key",), helper + ("/install/secrets.toml",)):
            dest.write(PRIVATE.encode())
        else:
            raise AssertionError(cmd)

    def run(self, *args, **kwargs):
        self.calls.append(args)
        if args in self.commands:
            answer = self.commands[args]
            return answer if isinstance(answer, str) else json.dumps(answer)
        if args == ("deploy/pull-images.sh",):
            self.order.append("pull")
            assert not self.stopped and self.snapshot()["pending"]
            for role in ROLES:
                self.tags[RELEASE[role]] = TARGETS[role]
            for alias in ("tqa-runtime:minimal", "tqa-runtime:base"):
                self.tags[alias] = TARGETS["runtime"]
            if self.fault == "pull":
                raise StepFailed(PRIVATE)
            return "\n".join(f"export TQA_{role.upper()}_IMAGE='{TARGETS[role] if role == 'runtime' else REFS[role]}'"
                             for role in ROLES)
        if args[:5] == ("docker", "image", "ls", "--no-trunc", "-q") and args[5] == "--filter":
            assert args[6].startswith("reference=") and len(args) == 7
            return self.tags.get(args[6][10:], "")
        if args[:3] == ("docker", "image", "tag") and len(args) == 5:
            assert args[3] in {OLD_RT, "postgres-id", "web-id", "gateway-id", "new-postgres", *TARGETS.values()}
            assert args[4].startswith("tqa-upgrade-") or args[4] in self.tags
            self.tags[args[4]] = args[3]
            return ""
        if args[:4] == ("docker", "image", "rm", "--no-prune") and args[4] in RELEASE.values():
            assert sum(i == self.tags[args[4]] for i in self.tags.values()) > 1
            del self.tags[args[4]]
            return ""
        if args[:3] == ("docker", "image", "inspect") and len(args) == 4:
            ref = args[3]
            if ref == NEW_PG:
                return json.dumps([{"Id": "new-postgres", "Config": {"Env": ["PG_MAJOR=18"]}}])
            for role in ROLES:
                if ref in (REFS[role], TARGETS[role], RELEASE[role]):
                    return json.dumps([dict(Id=TARGETS[role], RepoDigests=[REFS[role]],
                                            Config={"Labels": {"org.tensorquay.protocol-revision": "17",
                                                               "org.tensorquay.environment": "minimal"}})])
        if args[:2] == ("docker", "run") and args[-2:] == ("check", "/etc/tqa/gateway.toml"):
            assert args[:6] == ("docker", "run", "--rm", "--network", "none", "--mount")
            assert args[-3] == REFS["gateway"] and args[6].endswith(",dst=/etc/tqa/gateway.toml,readonly")
            candidate = Path(args[6].split("src=")[1].split(",dst=")[0])
            assert candidate.parent == self.folder and TARGETS["runtime"] in candidate.read_text()
            assert self.config.read_bytes() == self.initial["gateway.toml"]
            self.order.append("check")
            if self.fault == "check":
                raise StepFailed(PRIVATE)
            return "configuration ok"
        if args == self.compose + ("stop", "web", "gateway"):
            self.order.append("stop")
            self.stopped = True
            return ""
        if args == self.compose + ("start", "web", "gateway"):
            self.order.append("restart")
            self.stopped = False
            return ""
        if args == self.compose + ("logs", "--no-color", "--tail", "40", "gateway"):
            return PRIVATE
        if args == ("docker", "pull", "--quiet", NEW_PG):
            return NEW_PG
        if args == self.compose + ("up", "-d", "--no-build", "--no-deps", "--force-recreate", "--wait",
                                   "--wait-timeout", "900", "postgres"):
            assert self.stopped and self.snapshot()["verified"]
            assert REFS["web"] in self.env.read_text() and TARGETS["runtime"] in self.config.read_text()
            self.order.append("postgres")
            self.pg_image = "new-postgres"
            if self.fault == "volume":
                self.containers[-1]["Mounts"][0]["Name"] = "other"
            if self.fault == "cluster":
                self.commands[self.exec + PGSQL + (IDENTITY,)] = "123456780"
            return ""
        raise AssertionError(args)
