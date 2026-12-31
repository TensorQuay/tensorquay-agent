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
        before = snapshot()
        # Like "2>&1 | tee": stdout is buffered and stderr is line buffered on the same pipe.
        out = tempfile.TemporaryFile(mode="w+", encoding="utf-8")
        self.addCleanup(out.close)
        err = open(os.dup(out.fileno()), "w", buffering=1, encoding="utf-8")
        self.addCleanup(err.close)
        with patch("subprocess.run", h.run), patch("shutil.disk_usage") as usage, patch("sys.stdin", io.StringIO()), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            usage.return_value.free = h.free
            defaults = [] if "--backup-dir" in args else ["--backup-dir", str(self.root)]
            system = upgrade.System(self.root)
            space = system.space
            system.space = lambda path: (space(path)[0], h.backup_device)
            result = upgrade.main(["--install-dir", str(h.folder), *defaults, *(args or ["--check"])], system)
        out.seek(0)
        text = out.read()
        self.assertEqual((result, snapshot()), (code, before), text)
        self.assertNotIn("hidden", text + repr([cmd for cmd, _ in h.calls]))
        for word in words:
            self.assertIn(word, text)
        if code == 2:
            self.assertIn("Nothing was changed", text)
        return text

    def refuse(self, reason, *args):
        text = self.check(*args, code=2)
        self.assertEqual(text.splitlines()[-1], reason + " Nothing was changed.")

    def test_inst_u_030_reports_the_live_installation_and_never_writes(self):
        self.check(words=[str(self.h.folder), "blue", "http://localhost:8181", "18.5.0", "18.5.1",
                          "Minimal", "Workstation", "Desktop", "Test model: yes", "sandboxes: 2",
                          "Database: 9,309 bytes", "Backup free: 10,240 bytes", "Volume free: 10,240 bytes"])

    def test_inst_u_031_crossed_names_and_host_environment(self):
        self.h.containers.append(dict(Name="/blue", Config=dict(Labels={COMPOSE + "project": "red",
            COMPOSE + "project.environment_file": "other/compose.env", COMPOSE + "service": "gateway"})))
        keep = dict(TQA_DOCKER_SOCKET="socket", TQA_DOCKER_GID="42", TQA_IMAGE_REGISTRY="mirror")
        with patch.dict(os.environ, dict(keep, COMPOSE_PROJECT_NAME="red", TQA_INSTALL_DIR="other",
                                        TQA_WEB_IMAGE="other", COMPOSE_FILE="other"), clear=True):
            self.check(words=["red", "shared", "next start"])
        for _, env in self.h.calls:
            self.assertEqual({k: v for k, v in env.items() if k.startswith(("COMPOSE_", "TQA_"))}, keep)

    def test_inst_u_031_other_project_with_an_unresolvable_label(self):
        import upgrade_look
        loop = self.root / "loop"
        loop.symlink_to(loop)
        self.h.containers.append(dict(Config=dict(Labels={COMPOSE + "project": "red",
            COMPOSE + "service": "gateway", COMPOSE + "project.environment_file": str(loop / "compose.env")})))
        self.check(words=["Running: 18.5.0"])
        for error in (OSError, RuntimeError):
            with self.subTest(error=error), patch.object(Path, "resolve", side_effect=error):
                self.assertFalse(upgrade_look.same_path(str(loop), self.env))

    def test_inst_u_031_installation_and_labels_through_a_symlink(self):
        h = self.h
        alias = self.root / "home"
        alias.symlink_to(h.folder, target_is_directory=True)
        self.check("--check", "--install-dir", str(alias))
        self.env.write_text(self.env.read_text().replace(str(h.folder), str(alias)))
        for item in h.containers:
            item["Config"]["Labels"][COMPOSE + "project.environment_file"] = str(alias / "compose.env")
        for mount in h.gateway["Mounts"]:
            mount["Source"] = str(alias / Path(mount["Source"]).name)
        self.check("--check", "--install-dir", str(alias))
        self.check()
        h.containers.append(dict(Config=dict(Labels={COMPOSE + "project": "red",
            COMPOSE + "project.environment_file": str(alias / "compose.env")})))
        self.refuse("Another project claims this folder. Check COMPOSE_PROJECT_NAME.")

    def test_inst_u_032_image_id_keeps_release_evidence(self):
        h = self.h
        ref = "sha256:" + "a" * 64
        h.gateway["Image"] = h.image["Id"] = ref
        self.env.write_text(self.env.read_text().replace(GATEWAY + ":stable", ref))
        h.commands["docker", "image", "inspect", ref] = [h.image]
        h.image["RepoTags"] = [GATEWAY + ":18.5.0", "mirror:18.5.0", "mirror:latest"]
        with self.subTest("wrong version"):
            self.refuse("The image and --from conflict. Check the running gateway.", "--check", "--from", "18.4.2")
        with self.subTest("unique release"):
            self.check(words=["Running: 18.5.0"])
        with patch.dict(h.image, RepoTags=[GATEWAY + ":18.5.0", "mirror/tools:1.0.0"]):
            self.check("--check", code=2, words=[GATEWAY + ":18.5.0", "mirror/tools:1.0.0",
                        "Cannot identify the running release. Supply --from VERSION. Nothing was changed."])
        h.image["RepoTags"].append("mirror:18.4.0")
        self.refuse("Cannot identify the running release. Supply --from VERSION.")
        self.refuse("The image and --from conflict. Check the running gateway.", "--check", "--from", "18.4.2")
        self.check("--check", "--from", "18.5.0")
        h.image["RepoTags"] = []
        self.refuse("Cannot identify the running release. Supply --from VERSION.")
        self.check("--check", "--from", "18.5.0")

    def test_inst_u_032_merged_streams_end_with_the_refusal(self):
        self.h.commands["git", "tag", "--points-at", "HEAD"] = "v18.4.0"
        text = self.check(code=2)
        self.assertLess(text.index("Running: 18.5.0"), text.index("Nothing was changed."))

    def test_inst_u_061_the_web_container_of_the_installers_first_start(self):
        """The installer starts everything with first-start.yml, then runs `up` without it: web stays as it is."""
        main = self.labels[COMPOSE + "project.config_files"]
        first = str(Path(main).with_name("first-start.yml"))
        web = self.h.containers[1]["Config"]["Labels"]
        for value in (main + "," + first, first + "," + main):
            with self.subTest(value=value), patch.dict(web, {COMPOSE + "project.config_files": value}):
                self.check(words=["Running: 18.5.0"])
        reason = ("This script upgrades an installation with one Compose file. For yours follow deploy/README.md, "
                  "Upgrading to a new release, with all its -f files in every command.")
        for name, labels, value in [
                ("the gateway still has it: the installer didn't finish", self.labels, main + "," + first),
                ("another folder's file", web, main + ",/elsewhere/first-start.yml"),
                ("a file of the person's own", web, main + "," + str(Path(main).with_name("skills.yml"))),
                ("both", web, ",".join((main, first, str(Path(main).with_name("skills.yml"))))),
                ("without the main file", web, first)]:
            with self.subTest(name), patch.dict(labels, {COMPOSE + "project.config_files": value}):
                self.refuse(reason)

    def test_inst_u_062_the_database_started_from_another_folder(self):
        """An upgrade from a new clone re-creates gateway and web; the database keeps the earlier clone's path."""
        main = self.labels[COMPOSE + "project.config_files"]
        web, postgres = (item["Config"]["Labels"] for item in self.h.containers[1:3])
        key = COMPOSE + "project.config_files"
        with patch.dict(postgres, {key: "/earlier/" + FILE}):
            self.check(words=["Running: 18.5.0"])
            self.assertIn(self.h.query, [tuple(args) for args, _ in self.h.calls])   # with the gateway's file
        reason = ("This script upgrades an installation with one Compose file. For yours follow deploy/README.md, "
                  "Upgrading to a new release, with all its -f files in every command.")
        for name, labels, value in [
                ("another file", postgres, "/earlier/deploy/compose/own.yml"),
                ("a second file", postgres, "/earlier/" + FILE + ",/earlier/deploy/compose/own.yml"),
                ("a relative path", postgres, FILE),
                ("web from another folder", web, "/earlier/" + FILE)]:
            with self.subTest(name), patch.dict(labels, {key: value}):
                self.refuse(reason)
        with patch.dict(self.labels, {key: "/own/compose.yml"}), patch.dict(web, {key: "/own/compose.yml"}), \
                patch.dict(postgres, {key: "/earlier/" + FILE}):
            self.refuse(reason)
        self.assertTrue(Path(main).is_file())

    def test_inst_u_032_readable_space_estimates_and_required_amount(self):
        h = self.h
        h.commands[h.query] = "18.6\n180006\n12000000|f"
        h.commands[h.df] = "header\nvol 5000000 1 3906250 10% /"
        h.free = 2200000000
        self.check(words=["Database: 12.00 MB", "Backup free: 2.20 GB", "Volume free: 4.00 GB"])
        h.free = 13199999
        self.refuse("The backup folder needs 13.20 MB free. Free space or choose --backup-dir.")

    def test_inst_u_032_missing_or_crossed_ownership(self):
        h = self.h
        with patch.dict(h.commands, {("docker", "ps", "-q", "--filter", "label=" + COMPOSE + "project"): ""}):
            self.refuse("No running installation. Check Docker and --install-dir.")
        self.env.unlink()
        self.refuse("Check that compose.env is a regular file.")

    def test_inst_u_032_each_identity_mismatch(self):
        for key, value, why in [
                ("project", "red", "Another project claims this folder. Check COMPOSE_PROJECT_NAME."),
                ("project.environment_file", str(self.env) + ",other", "Check that the project uses only this folder's compose.env."),
                ("project.environment_file", str(self.env) + ",/../compose.env", "Check that the project uses only this folder's compose.env."),
                ("project.config_files", "one,two",
                 "This script upgrades an installation with one Compose file. For yours follow deploy/README.md, "
                 "Upgrading to a new release, with all its -f files in every command.")]:
            with self.subTest(key=key), patch.dict(self.labels, {COMPOSE + key: value}):
                self.refuse(why)
        for container in self.h.containers:
            with self.subTest(service=container["Id"]), patch.dict(container, Image="other"):
                self.refuse(f"Reconcile the running {container['Id']} image with its configured image.")
        with patch.dict(self.h.gateway, Mounts=[]):
            self.refuse("Check the gateway mounts and --install-dir.")
        self.h.networks.append(self.h.networks[0])
        self.refuse("Check the project's sandboxes network.")

    def test_inst_u_032_version_and_release_evidence(self):
        h = self.h
        tags = ("git", "tag", "--points-at", "HEAD")
        for command, response, word in [
                (tags, "", "Check out exactly one release tag."),
                (tags, "v18.4.0", "For an older release see deploy/README.md, To go back."),
                (("git", "--no-optional-locks", "status", "--porcelain"), " M file", "Use a clean release checkout."),
                (("git", "show", "refs/tags/v18.5.0:" + FILE), None, "Run git fetch origin tag v18.5.0 to get the earlier Compose file.")]:
            with self.subTest(answer=response), patch.dict(h.commands, {command: response}):
                self.refuse(word)
        self.refuse("The image and --from conflict. Check the running gateway.", "--check", "--from", "18.4.0")
        h.image["RepoTags"] = []
        self.refuse("Cannot identify the running release. Supply --from VERSION.")
        self.check("--check", "--from", "18.5.0")
        h.image["RepoTags"] = [GATEWAY + ":18.5.0", GATEWAY + ":18.4.2"]
        self.refuse("Cannot identify the running release. Supply --from VERSION.")

    def test_inst_u_032_major_release_and_postgres(self):
        h = self.h
        h.commands["git", "tag", "--points-at", "HEAD"] = "v19.0.0"
        self.check("--check", "--yes", code=2, words=["Move the setting.", "Read the notes and add --accept-upgrade-notes. Nothing was changed."])
        self.check("--check", "--accept-upgrade-notes")
        for version in ("19", "unknown"):
            with self.subTest(version=version):
                (self.root / FILE).write_text("    image: " + PIN.replace("18.6", version))
                self.refuse(f"PostgreSQL 18.6 to {version} cannot reuse this data directory. Plan a separate migration.",
                            "--yes", "--accept-upgrade-notes")
        (self.root / FILE).write_text("    image: " + PIN)
        h.commands[h.query] = "unknown\n?\n9309|f"
        self.refuse("PostgreSQL unknown to 18 cannot reuse this data directory. Plan a separate migration.",
                    "--check", "--accept-upgrade-notes")

    def test_inst_u_032_deferred_installations_and_incomplete_work(self):
        base = self.gateway.read_text()
        for extra, word in [
                ("[runtime.builtin_images]", "For runtime.builtin_images see deploy/README.md, Two or more installations on one host."),
                ("[firecracker]", "For microVMs follow deploy/firecracker/README.md.")]:
            self.gateway.write_text(base + extra)
            self.refuse(word)
        self.gateway.write_text(base)
        self.env.write_text(self.env.read_text().replace("web:stable", "web:local"))
        self.refuse("For local builds see deploy/README.md, Pull or build the images.")
        (self.h.folder / ".tqa-upgrade.json").touch()
        self.refuse("Resolve the unfinished upgrade recorded in .tqa-upgrade.json first.")

    def test_inst_u_032_round_up_and_reserve_both_copies_on_one_device(self):
        h = self.h
        h.free -= 1
        self.refuse("The backup folder needs 10,240 bytes free. Free space or choose --backup-dir.")
        h.free += 1
        with patch.dict(h.commands, {h.df: "header\nvol 20 11 9 55% /"}):
            self.refuse("The database volume needs 10,240 bytes free. Free space and retry.")
        with patch.dict(h.commands, {h.query: "18.6\n180006\n9309|t"}):
            self.refuse("Wait for the workspace copy to finish.")
        h.backup_device = 32
        h.commands[h.device] = "32"
        h.commands[h.df] = "header\nvol 30 10 20 33% /"
        h.free = 20479
        self.refuse("The backup folder needs 20,480 bytes free. Free space or choose --backup-dir.")
        h.free += 1
        self.check()

    def test_inst_u_032_prerequisites_and_safe_errors(self):
        versions = "Install Docker Engine 27.4.0 and Compose 2.31.0 or newer."
        for command, value, word in [(("docker", "version", "--format", "{{.Server.Version}}"), "27.3", versions),
                (("docker", "compose", "version", "--short"), "2.30.9", versions),
                (self.h.query, None, "Check the project's postgres service and its volume.")]:
            with self.subTest(command=command), patch.dict(self.h.commands, {command: value}):
                self.refuse(word)
        self.refuse("Choose an existing backup folder outside any Git checkout with --backup-dir.",
                    "--check", "--backup-dir", str(ROOT))
        with self.env.open("a") as env:
            env.write("TQA_WEB_IMAGE=web:stable\n")
        self.refuse("Keep exactly one TQA_WEB_IMAGE in compose.env.")

    def test_inst_u_032_incomplete_metadata_and_moved_runtime(self):
        with self.subTest("port"), patch.dict(self.h.gateway["NetworkSettings"], Ports={}):
            self.refuse("Check the published gateway port.")
        with self.subTest("runtime"), patch.dict(self.h.commands, {("docker", "image", "inspect", "sha256:" + "b" * 64): None}):
            self.refuse("Check the local minimal image against the installation.")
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
            self.refuse("Wait for another upgrade to finish and try again.")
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

    def test_inst_u_047_edited_environments_keep_their_images(self):
        h = self.h
        for name, options in (("workstation", "--workstation"), ("desktop", "--workstation --desktop")):
            with self.subTest(environment=name):
                h.commands[h.query] = f"18.6\n180006\n9309|f\n{name}|custom|t"
                note = f"{name.title()} was edited and keeps its own image."
                self.check("--dry-run", words=[note, f"pull-images.sh {options} --fake-model"])
                text = self.check("--dry-run", "--no-workstation", words=[note, "pull-images.sh --fake-model"])
                self.assertNotIn("--workstation", text)
                self.assertNotIn("--desktop", text)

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
        self.refuse("The environment options conflict. Remove --no-workstation.",
                    "--check", "--no-workstation", "--desktop")

    def test_inst_u_048_no_terminal(self):
        with patch("builtins.input", side_effect=AssertionError("blocked")):
            self.refuse("No terminal for confirmation. Use --yes to upgrade or --check to inspect.",
                        "--from", "18.5.0")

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
