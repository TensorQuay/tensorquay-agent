"""A scripted, read-only host for ADR-0046. Only these argument vectors have answers."""
import json
import subprocess

COMPOSE = "com.docker.compose."
PIN = "postgres:18.6-alpine@sha256:" + "a" * 64
FILE = "deploy/compose/docker.yml"
GATEWAY = "registry.example.org/gateway"


class Host:
    def __init__(self, root):
        self.folder = root / "install été"
        self.folder.mkdir()
        env = self.folder / "compose.env"
        env.write_text(f"TQA_INSTALL_DIR={self.folder}\nCOMPOSE_PROJECT_NAME=blue\nTQA_HTTP_PORT=8181\n"
                       f"TQA_GATEWAY_IMAGE={GATEWAY}:stable\nTQA_WEB_IMAGE=web:stable\nTQA_BOOTSTRAP_TOKEN=hidden\n")
        (self.folder / "gateway.toml").write_text('public_origin="http://localhost:8181"\n[runtime]\n'
                                                  'image="sha256:' + 'b' * 64 + '"\n')
        (self.folder / "models.toml").write_text('[[routes]]\nmodel="fixture"\nbase_url="http://model:8080/v1"\n')
        file = root / FILE
        file.parent.mkdir(parents=True)
        file.write_text("    image: " + PIN)
        (root / "CHANGELOG.md").write_text("## 19.0.0 (today)\n### Upgrade notes\nMove the setting.\n## 18.5.1\n")
        self.containers = []
        for service in ("gateway", "web", "postgres"):
            labels = {COMPOSE + "project": "blue", COMPOSE + "service": service,
                      COMPOSE + "project.environment_file": str(env), COMPOSE + "project.config_files": str(file)}
            self.containers.append(dict(Id=service, Image=service + "-id", Config=dict(Labels=labels)))
        self.gateway = self.containers[0]
        self.gateway.update(Name="/red", Mounts=[dict(Source=str(self.folder / f), Destination="/etc/tqa/" + f)
                                                for f in ("gateway.toml", "models.toml")],
                            NetworkSettings=dict(Ports={"8080/tcp": [dict(HostPort="8181")]},
                                                 Networks={"crossed": dict(NetworkID="one"), "red": dict(NetworkID="two")}))
        self.networks = [dict(Id=i, Labels={COMPOSE + "project": "blue", COMPOSE + "network": kind,
                                            "tqa.instance": "pool"}, Containers={"fake": dict(Name="model")})
                         for i, kind in zip(("one", "two"), ("sandboxes", "control"))]
        self.image = dict(Id="gateway-id", RepoTags=[GATEWAY + ":18.5.0", "other:19.0.0"])
        self.sql = ("SHOW server_version; SHOW server_version_num; SELECT pg_database_size('gateway'), "
                    "EXISTS (SELECT FROM workspaces WHERE state='forking'); SELECT name,image,customised_builtin FROM templates "
                    "WHERE name IN ('workstation','desktop') AND (last_set_by='builtin' OR customised_builtin)")
        self.exec = ("docker", "compose", "-p", "blue", "--env-file", str(env), "-f", str(file), "exec", "-T", "postgres")
        self.query = self.exec + ("psql", "-XAt", "-U", "tqa", "-d", "gateway", "-c", self.sql)
        self.df = self.exec + ("df", "-Pk", "/var/lib/postgresql")
        self.device = self.exec + ("stat", "-c", "%d", "/var/lib/postgresql")
        self.calls = []
        self.commands = {
            ("docker", "version", "--format", "{{.Server.Version}}"): "27.4.0",
            ("docker", "compose", "version", "--short"): "v2.31.0",
            ("docker", "info", "--format", "{{.ID}}"): "daemon-1",
            ("git", "tag", "--points-at", "HEAD"): "v18.5.1",
            ("git", "--no-optional-locks", "status", "--porcelain"): "",
            ("git", "show", "refs/tags/v18.5.0:" + FILE): "    image: " + PIN,
            ("docker", "ps", "-q", "--filter", "label=" + COMPOSE + "project"): "g w p",
            ("docker", "container", "inspect", "g", "w", "p"): self.containers,
            ("docker", "network", "inspect", "one", "two"): self.networks,
            ("docker", "ps", "-q", "--filter", "label=tqa.instance=pool", "--filter", "label=tqa.conversation"): "a\nb",
            ("docker", "inspect", "--format", "{{.Config.Image}}", "fake"): "tqa-fake-model:local",
            ("docker", "image", "inspect", GATEWAY + ":stable"): [self.image],
            ("docker", "image", "inspect", "web:stable"): [dict(Id="web-id")],
            ("docker", "image", "inspect", PIN): [dict(Id="postgres-id")],
            self.query: "18.6\n180006\n9309|f\nworkstation|work|f\ndesktop|desk|f",
            self.df: "Filesystem blocks used available capacity mounted\nvol 20 10 10 50% /",
            self.device: "123456",
        }
        for image, name in (("work", "workstation"), ("desk", "desktop"), ("sha256:" + "b" * 64, "minimal")):
            self.commands["docker", "image", "inspect", image] = [dict(Config=dict(Labels={
                "org.tensorquay.environment": name}))]
        self.backup_device = 54321
        self.free = 10240

    def run(self, args, *, env, **kwargs):
        self.calls.append((args, env))
        if tuple(args) not in self.commands:
            raise AssertionError(f"Unexpected command: {args}")
        answer = self.commands[tuple(args)]
        if answer is None:
            return subprocess.CompletedProcess(args, 1, "", "database password hidden")
        return subprocess.CompletedProcess(args, 0, answer if isinstance(answer, str) else json.dumps(answer), "")
