"""Read-only upgrade checks, including refusal paths and competing operators."""
import contextlib
import fcntl
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from upgrade_host import COMPOSE, FILE, GATEWAY, Host, PIN

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "deploy/tools"))


class Discovery(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.h = Host(self.root)
        self.env = self.h.folder / "compose.env"
        self.gateway = self.h.folder / "gateway.toml"
        self.labels = self.h.gateway["Config"]["Labels"]

    def check(self, *args, code=0, words=()):
        import upgrade
        h = self.h
        def snapshot():
            return {p: (p.stat().st_mtime_ns, p.read_bytes()) for p in self.root.rglob("*") if p.is_file()}
        before, out = snapshot(), io.StringIO()
        with patch("subprocess.run", h.run), patch("shutil.disk_usage") as usage, patch("sys.stdin", io.StringIO()), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            usage.return_value.free = h.free
            defaults = [] if "--backup-dir" in args else ["--backup-dir", str(self.root)]
            system = upgrade.System(self.root)
            space = system.space
            system.space = lambda path: (space(path)[0], h.backup_device)
            result = upgrade.main(["--install-dir", str(h.folder), *defaults, *(args or ["--check"])], system)
        text = out.getvalue()
        self.assertEqual((result, snapshot()), (code, before), text)
        self.assertNotIn("hidden", text + repr([cmd for cmd, _ in h.calls]))
        for word in words:
            self.assertIn(word, text)
        if code == 2:
            self.assertIn("Nothing was changed", text)
        return text

    def refuse(self, reason, *args):
        self.check(*args, code=2, words=[reason])

    def test_inst_u_030_reports_the_live_installation_and_never_writes(self):
        self.check(words=[str(self.h.folder), "blue", "http://localhost:8181", "18.5.0", "18.5.1",
                          "Minimal", "Workstation", "Desktop", "Test model: yes", "sandboxes: 2",
                          "Database: 9309", "Backup free: 10240", "Volume free: 10240"])

    def test_inst_u_031_crossed_names_and_host_environment(self):
        self.h.containers.append(dict(Name="/blue", Config=dict(Labels={COMPOSE + "project": "red",
            COMPOSE + "project.environment_file": "other/compose.env", COMPOSE + "service": "gateway"})))
        keep = dict(TQA_DOCKER_SOCKET="socket", TQA_DOCKER_GID="42", TQA_IMAGE_REGISTRY="mirror")
        with patch.dict(os.environ, dict(keep, COMPOSE_PROJECT_NAME="red", TQA_INSTALL_DIR="other",
                                        TQA_WEB_IMAGE="other", COMPOSE_FILE="other"), clear=True):
            self.check(words=["red", "shared", "next start"])
        for _, env in self.h.calls:
            self.assertEqual({k: v for k, v in env.items() if k.startswith(("COMPOSE_", "TQA_"))}, keep)

    def test_inst_u_032_missing_or_crossed_ownership(self):
        h = self.h
        with patch.dict(h.commands, {("docker", "ps", "-q", "--filter", "label=" + COMPOSE + "project"): ""}):
            self.refuse("installation")
        self.env.unlink()
        self.refuse("compose.env")

    def test_inst_u_032_each_identity_mismatch(self):
        for key, value, why in [
                ("project", "red", "project"), ("project.environment_file", str(self.env) + ",other", "compose.env"),
                ("project.config_files", "one,two", "Compose file")]:
            with self.subTest(key=key), patch.dict(self.labels, {COMPOSE + key: value}):
                self.refuse(why)
        for container in self.h.containers:
            with self.subTest(service=container["Id"]), patch.dict(container, Image="other"):
                self.refuse(container["Id"])
        with patch.dict(self.h.gateway, Mounts=[]):
            self.refuse("mount")
        self.h.networks.append(self.h.networks[0])
        self.refuse("network")

    def test_inst_u_032_version_and_release_evidence(self):
        h = self.h
        tags = ("git", "tag", "--points-at", "HEAD")
        for command, response, word in [(tags, "", "release tag"), (tags, "v18.4.0", "--back"),
                (("git", "--no-optional-locks", "status", "--porcelain"), " M file", "clean"),
                (("git", "show", "refs/tags/v18.5.0:" + FILE), None, "fetch")]:
            with self.subTest(answer=response), patch.dict(h.commands, {command: response}):
                self.refuse(word)
        self.refuse("conflict", "--check", "--from", "18.4.0")
        h.image["RepoTags"] = []
        self.refuse("--from")
        self.check("--check", "--from", "18.5.0")
        h.image["RepoTags"] = [GATEWAY + ":18.5.0", GATEWAY + ":18.4.2"]
        self.refuse("--from")

    def test_inst_u_032_major_release_and_postgres(self):
        h = self.h
        h.commands["git", "tag", "--points-at", "HEAD"] = "v19.0.0"
        self.check("--check", "--yes", code=2, words=["Move the setting.", "--accept-upgrade-notes"])
        self.check("--check", "--accept-upgrade-notes")
        for version in ("19", "unknown"):
            with self.subTest(version=version):
                (self.root / FILE).write_text("    image: " + PIN.replace("18.6", version))
                self.refuse("migration", "--yes", "--accept-upgrade-notes")
        (self.root / FILE).write_text("    image: " + PIN)
        h.commands[h.query] = "unknown\n?\n9309|f"
        self.refuse("migration", "--check", "--accept-upgrade-notes")

    def test_inst_u_032_deferred_installations_and_incomplete_work(self):
        base = self.gateway.read_text()
        for extra, word in [("[runtime.builtin_images]", "builtin_images"), ("[firecracker]", "microVM")]:
            self.gateway.write_text(base + extra)
            self.refuse(word)
        self.gateway.write_text(base)
        self.env.write_text(self.env.read_text().replace("web:stable", "web:local"))
        self.refuse("local")
        (self.h.folder / ".tqa-upgrade.json").touch()
        self.refuse("unfinished")

    def test_inst_u_032_round_up_and_reserve_both_copies_on_one_device(self):
        h = self.h
        h.free -= 1
        self.refuse("backup")
        h.free += 1
        with patch.dict(h.commands, {h.df: "header\nvol 20 11 9 55% /"}):
            self.refuse("volume")
        with patch.dict(h.commands, {h.query: "18.6\n180006\n9309|t"}):
            self.refuse("copy")
        h.backup_device = 32
        h.commands[h.device] = "32"
        h.commands[h.df] = "header\nvol 30 10 20 33% /"
        h.free = 20479
        self.refuse("backup")
        h.free += 1
        self.check()

    def test_inst_u_032_prerequisites_and_safe_errors(self):
        for command, value, word in [(("docker", "version", "--format", "{{.Server.Version}}"), "27.3", "27.4"),
                (("docker", "compose", "version", "--short"), "2.30.9", "2.31"), (self.h.query, None, "postgres")]:
            with self.subTest(command=command), patch.dict(self.h.commands, {command: value}):
                self.refuse(word)
        self.refuse("backup", "--check", "--backup-dir", str(ROOT))
        with self.env.open("a") as env:
            env.write("TQA_WEB_IMAGE=web:stable\n")
        self.refuse("TQA_WEB_IMAGE")

    def test_inst_u_032_incomplete_metadata_and_moved_runtime(self):
        with self.subTest("port"), patch.dict(self.h.gateway["NetworkSettings"], Ports={}):
            self.refuse("port")
        with self.subTest("runtime"), patch.dict(self.h.commands, {("docker", "image", "inspect", "sha256:" + "b" * 64): None}):
            self.refuse("minimal")
        self.h.networks[1]["Containers"] = {}
        self.h.containers.append(dict(Config=dict(Labels={COMPOSE + "project": "other"})))
        self.check(words=["Test model: no"])

    def test_inst_u_033_same_release(self):
        self.h.commands["git", "tag", "--points-at", "HEAD"] = "v18.5.0"
        self.check("--yes", words=["Already on 18.5.0"])

    def test_inst_u_040_directory_contention_and_retry(self):
        fd = os.open(self.h.folder, os.O_RDONLY)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX)
            self.refuse("another")
        finally:
            os.close(fd)
        self.check()

    def test_inst_u_040_engine_contention_permissions_and_replacement(self):
        import upgrade
        from shell import Refused
        path = self.root / "tqa-upgrade-daemon-1.lock"
        def lock():
            return upgrade.System(self.root).engine_lock(self.root)
        with patch("subprocess.run", self.h.run):
            with patch("os.open", wraps=os.open) as opened, lock():
                self.assertTrue(opened.call_args[0][1] & os.O_EXCL)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                with patch.dict(os.environ, DOCKER_HOST="unix://alias"), self.assertRaises(Refused):
                    with lock():
                        self.fail("two writers")
            os.utime(path, (1, 1))
            with lock():
                self.assertGreater(path.stat().st_mtime, 1)
            with patch("os.open", side_effect=PermissionError()), self.assertRaises(Refused):
                with lock():
                    self.fail("private fallback")
            path.chmod(0o660)
            with patch("os.fstat", return_value=os.stat_result((path.stat().st_mode, path.stat().st_ino,
                    path.stat().st_dev, 1, 0, os.getgid(), 0, 0, 0, 0))):
                with lock():
                    pass
            path.chmod(0o666)
            with self.assertRaises(Refused), lock():
                self.fail("unsafe mode")
            path.chmod(0o600)
            # The descriptor still has one link when the old file was moved instead of unlinked.
            with patch.object(Path, "lstat", return_value=self.env.stat()), self.assertRaises(Refused), lock():
                self.fail("path names a different inode")
            take = fcntl.flock
            def replace(fd, op):
                take(fd, op)
                path.unlink()
                path.touch(mode=0o600)
            with patch("fcntl.flock", replace), self.assertRaises(Refused), lock():
                self.fail("stale inode")
            path.unlink()
            path.symlink_to(self.env)
            with self.assertRaises(Refused), lock():
                self.fail("followed symlink")

    def test_inst_u_047_options(self):
        def pull(*args):
            text = self.check("--dry-run", *args)
            return next(line.split("pull-images.sh")[1].split() for line in text.splitlines() if "pull-images.sh" in line)
        self.assertEqual(pull(), ["--workstation", "--desktop", "--fake-model"])
        self.assertEqual(pull("--no-workstation"), ["--fake-model"])
        self.h.commands[self.h.query] = "18.6\n180006\n9309|f"
        self.h.networks[1]["Containers"] = {}
        self.assertEqual(pull(), [])
        for option in ("--workstation", "--fake-model"):
            self.assertEqual(pull(option), [option])
        self.assertEqual(pull("--desktop"), ["--workstation", "--desktop"])
        self.refuse("conflict", "--check", "--no-workstation", "--desktop")

    def test_inst_u_048_no_terminal(self):
        with patch("builtins.input", side_effect=AssertionError("blocked")):
            self.refuse("--yes", "--from", "18.5.0")

    def test_inst_u_049_preview_includes_recovery(self):
        self.check("--dry-run", "--backup-dir", str(self.root), words=[str(self.root), "pull-images.sh",
                   "tqa-gateway check", "stop", "pg_dump", "pg_restore", "compose.env", "gateway.toml",
                   "--no-build", "/readyz", "image IDs", "go back", "runtime-state"])

    def test_inst_u_032_invalid_arguments_are_not_echoed(self):
        done = subprocess.run([str(ROOT / "deploy/upgrade.sh"), "--hidden"], capture_output=True, text=True)
        self.assertEqual(done.returncode, 2)
        self.assertNotIn("hidden", done.stderr)
        self.assertIn("Nothing was changed", done.stderr)

    def test_help_needs_no_docker(self):
        done = subprocess.run([str(ROOT / "deploy/upgrade.sh"), "--help"], capture_output=True, text=True,
                              env=dict(os.environ, DOCKER_HOST="unix://absent"))
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("--check", done.stdout)
