"""Exact edits, snapshot integrity and publication (ADR-0046)."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest.mock import patch

from upgrade_host import Host, PIN

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "deploy/tools"))
import install
from shell import Refused, StepFailed

IMAGES = {"TQA_GATEWAY_IMAGE": "gateway@sha256:" + "1" * 64,
          "TQA_WEB_IMAGE": "web@sha256:" + "2" * 64, "TQA_RUNTIME_IMAGE": "sha256:" + "3" * 64}
DUMP = b"PGDMP\x00\xffprivate-dump"
BLOB = b"services:\n  postgres:\n    image: " + PIN.encode() + b"\n\n"


class Capture(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.host = Host(self.root)
        self.folder = self.host.folder
        self.base = self.root / "backups"
        self.base.mkdir()
        self.config = self.folder / "gateway.toml"
        self.env = self.folder / "compose.env"
        self.env.write_bytes(b"# image names\r\nTQA_GATEWAY_IMAGE=old:1 # keep\r\nTQA_WEB_IMAGE=web:1\r\n"
                             b"TQA_POSTGRES_PASSWORD=hidden-password\r\n")
        self.config.write_bytes(b"# image = 'unrelated'\n[runtime]\n  image  = 'old:1'  # pinned\n[another]\nimage = 'kept'")
        for name in ("install.key", "secrets.toml"):
            (self.folder / name).write_bytes(b"hidden-" + name.encode())
        self.config.chmod(0o640)
        self.payload = {p.name: p.read_bytes() for p in self.folder.iterdir()}
        self.payload.update({"gateway.dump": DUMP, "docker.yml": BLOB})
        self.commands = []
        self.failure = ""
        self.exec = self.host.exec
        self.helper = ("docker", "run", "--rm", "--network", "none", "--mount",
                       f"type=bind,src={self.folder},dst=/install,readonly", install.TOYBOX, "cat")

    def stream(self, command, *, source=None, dest=None):
        cmd = tuple(command)
        self.commands.append(cmd)
        if cmd == self.exec + ("pg_dump", "-U", "tqa", "-d", "gateway", "--format=custom"):
            if self.failure == "disk":
                dest.write(DUMP[:5])
                raise OSError(28, "disk full")
            if self.failure == "writer":
                raise StepFailed("hidden-writer")
            dest.write(DUMP[:5] if self.failure == "truncated" else DUMP)
        elif cmd == self.exec + ("pg_restore", "--file=/dev/null"):
            if source.read() != DUMP or self.failure == "reader":
                raise StepFailed("hidden-readback")
        elif cmd in (self.helper + ("/install/install.key",), self.helper + ("/install/secrets.toml",)):
            dest.write(self.payload[Path(cmd[-1]).name])
        else:
            self.fail("unexpected command " + repr(cmd))

    def journal(self):
        import upgrade_backup as backup
        return backup.Journal(self.folder, self.base, {"from": "18.5.0", "to": "18.5.1",
                               "installation": {"folder": str(self.folder), "project": "blue"}})

    def test_inst_u_034_replace_only_value_spans(self):
        import upgrade_backup as backup
        env, config = backup.edits(self.folder, IMAGES)
        self.assertEqual(env, self.payload["compose.env"].replace(b"old:1", IMAGES["TQA_GATEWAY_IMAGE"].encode())
                         .replace(b"web:1", IMAGES["TQA_WEB_IMAGE"].encode()))
        self.assertEqual(config, self.payload["gateway.toml"].replace(b"old:1", IMAGES["TQA_RUNTIME_IMAGE"].encode()))
        old = self.config.stat()
        staged = backup.stage(self.config, config)
        self.assertEqual(staged.parent, self.folder)
        self.assertEqual(self.config.read_bytes(), self.payload["gateway.toml"])
        self.assertEqual(staged.read_bytes(), config)
        self.assertEqual((staged.stat().st_uid, staged.stat().st_gid, staged.stat().st_mode),
                         (old.st_uid, old.st_gid, old.st_mode))

    def test_inst_u_034_missing_or_duplicate_stops_before_staging(self):
        import upgrade_backup as backup
        for path, key in ((self.env, "TQA_GATEWAY_IMAGE"), (self.env, "TQA_WEB_IMAGE"), (self.config, "  image")):
            lines = self.payload[path.name].splitlines(keepends=True)
            for count in (0, 2):
                with self.subTest(key=key, count=count):
                    path.write_bytes(b"".join(line * count if line.startswith(key.encode()) else line for line in lines))
                    before = {p: p.read_bytes() for p in self.folder.iterdir()}
                    with self.assertRaises(Refused):
                        backup.edits(self.folder, IMAGES)
                    self.assertEqual({p: p.read_bytes() for p in self.folder.iterdir()}, before)
            path.write_bytes(self.payload[path.name])

    def test_inst_u_035_must_read_the_dump_before_publication(self):
        for self.failure in ("writer", "truncated", "reader", "disk", "full"):
            with self.subTest(failure=self.failure):
                journal = self.journal()
                with contextlib.ExitStack() as stack:
                    if self.failure == "full":
                        stack.enter_context(patch.object(journal, "publish", side_effect=OSError(28, "disk full")))
                    with self.assertRaises((StepFailed, OSError)):
                        journal.capture(self.stream, self.exec, BLOB)
                self.assertEqual(list(self.base.iterdir()), [journal.partial])
                if self.failure == "full":
                    self.assertEqual((journal.partial / "install.key").read_bytes(), self.payload["install.key"])
                for name, data in self.payload.items():
                    if name not in ("gateway.dump", "docker.yml"):
                        self.assertEqual((self.folder / name).read_bytes(), data)
                journal.finish("earlier running")
                self.base = self.root / self.failure
                self.base.mkdir()

    def test_inst_u_045_046_private_unique_complete_backups(self):
        old = os.umask(0o022)
        self.addCleanup(os.umask, old)
        for index in (1, 2):
            journal = self.journal()
            locator = self.folder / ".tqa-upgrade.json"
            self.assertEqual(stat.S_IMODE(locator.stat().st_mode), 0o600)
            self.assertEqual(stat.S_IMODE(journal.partial.stat().st_mode), 0o700)
            self.assertNotIn("hidden", locator.read_text())
            journal.capture(self.stream, self.exec, BLOB)
            self.assertEqual(len(list(self.base.iterdir())), index)
            self.assertFalse(journal.partial.exists())
            dest = journal.finished
            self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o700)
            self.assertEqual({p.name for p in dest.iterdir()}, set(self.payload) | {"backup.json"})
            for p in dest.iterdir():
                self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o600)
            manifest = (dest / "backup.json").read_text()
            self.assertNotIn("hidden", manifest + repr(self.commands))
            self.assertNotIn("private-dump", manifest)
            record = json.loads(manifest)
            self.assertIs(record["verified"], True)
            self.assertEqual(set(record["files"]), set(self.payload))
            for name, data in self.payload.items():
                self.assertEqual((dest / name).read_bytes(), data)
                meta = record["files"][name]
                self.assertEqual((meta["size"], meta["sha256"]), (len(data), hashlib.sha256(data).hexdigest()))
            journal.finish("complete")
            self.assertFalse(locator.exists())

    def test_inst_u_046_no_replace_and_no_git_alias(self):
        import upgrade
        alias = self.root / "into-git"
        alias.symlink_to(ROOT)
        with self.assertRaises(Refused):
            upgrade.System.space(alias.resolve())
        journal = self.journal()
        journal.finished.mkdir()
        previous = journal.finished.stat().st_ino
        with self.assertRaises((Refused, OSError)):
            journal.capture(self.stream, self.exec, BLOB)
        self.assertEqual(journal.finished.stat().st_ino, previous)
        self.assertEqual(list(journal.finished.iterdir()), [])
