"""The forward operation and its compensation before any live edit."""
import contextlib
import io
import json
import os
from pathlib import Path
import shlex
import tempfile
import unittest
from unittest.mock import patch

from upgrade_host import FILE, GATEWAY, PIN
from upgrade_write_host import NEW_PG, OLD_RT, PRIVATE, REFS, REGISTRY, TARGETS, Writer
from shell import StepFailed
import upgrade


class Fixture(unittest.TestCase):
    def host(self, fault="", cls=Writer):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        return cls(Path(temp.name).resolve(), fault)

    def invoke(self, h, code, *options, unattended=True, manual_return=False):
        out = io.StringIO()
        argv = ["--install-dir", str(h.folder), "--backup-dir", str(h.backups), *options]
        if unattended:
            argv.append("--yes")
        terminal = io.StringIO()
        terminal.isatty = lambda: not unattended
        with patch.dict(os.environ, TQA_IMAGE_REGISTRY=REGISTRY), patch("sys.stdin", terminal), \
                patch("builtins.input", side_effect=AssertionError("unexpected prompt")), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            actual = upgrade.main(argv, h)
        text = out.getvalue()
        for secret in ("hidden", "postgres://", "user:password", "private-dump"):
            self.assertNotIn(secret, text + repr(h.calls) + "".join(
                p.read_text() for p in h.backups.rglob("*.json")))
        self.assertEqual(code, actual, text)
        if code:
            self.assertNotIn("Upgraded", text)
        if manual_return:
            self.assertIn("deploy/README.md, To go back", text)
            self.assertIn("Do not drop the current database.", text)
            self.assertIn("fresh database", text)
            self.assertNotIn("Next:", text)
            self.assertNotIn("deploy/upgrade.sh --install-dir", text)
        elif code == 3:
            self.assertIn("deploy/upgrade.sh --install-dir " + shlex.quote(str(h.folder)), text)
        return text

    def original(self, h):
        self.assertEqual(h.initial, {p.name: p.read_bytes() for p in h.folder.iterdir()})
        self.assertEqual({k: v for k, v in h.tags.items() if not k.startswith("tqa-upgrade-")},
                         {"tqa-runtime:base": OLD_RT, "tqa-runtime:minimal": OLD_RT})
        self.assertFalse(h.stopped)
        self.assertEqual({8181}, set(h.ready_ports))

    def inventory(self, h, text, partial):
        directory, = h.backups.iterdir()
        self.assertEqual(directory.name.endswith(".partial"), partial)
        removal = "rm -r -- " + shlex.quote(str(directory))
        self.assertIn(removal, text)
        if partial:
            self.assertIn("Even unfinished backups can contain copies of keys.", text)
            self.assertIn(removal, text.splitlines())
        else:
            reminder = "Keep it until you have checked your tasks. It holds copies of keys."
            self.assertIn("Verified backup: " + str(directory) + "\n" + reminder, text)
            self.assertEqual([line for line in text.splitlines() if removal in line],
                             ["When you no longer need to go back, run " + removal])
            self.assertLess(text.index(reminder), text.index(removal))
        self.assertIn("keys", text)
        holding = [tag for tag in h.tags if tag.startswith("tqa-upgrade-")]
        self.assertGreaterEqual(len(holding), 4)
        for tag in holding:
            self.assertIn("docker image rm --no-prune " + tag, text)


class Change(Fixture):
    def test_inst_u_034_and_048_unattended_success(self):
        for changed in (False, True):
            with self.subTest(changed=changed):
                h = self.host()
                if changed:
                    (h.repository / FILE).write_text("    image: " + NEW_PG)
                h.config.chmod(0o640)
                h.env.chmod(0o600)
                def attributes():
                    return [(p.stat().st_uid, p.stat().st_gid, p.stat().st_mode) for p in (h.env, h.config)]
                before = attributes()
                text = self.invoke(h, 0)
                self.assertEqual(["pull", "check", "stop", "dump", "readback"] + (["postgres"] if changed else [])
                                 + ["up"], h.order)
                self.assertEqual({8181}, set(h.ready_ports))
                self.assertEqual(before, attributes())
                expected = h.initial["compose.env"].decode().replace(GATEWAY + ":stable", REFS["gateway"])
                self.assertEqual(expected.replace("web:stable", REFS["web"]).encode(), h.env.read_bytes())
                self.assertEqual(h.initial["gateway.toml"].replace(OLD_RT.encode(), TARGETS["runtime"].encode()),
                                 h.config.read_bytes())
                saved = h.snapshot()
                self.assertTrue(saved["verified"])
                self.assertEqual((saved["from"], saved["to"]), ("18.5.0", "18.5.1"))
                self.assertEqual(saved["installation"]["cluster"], "123456789")
                self.assertEqual(saved["installation"]["volume"], "volume-1")
                self.assertEqual(saved["installation"]["instance"], "pool")
                self.assertEqual(saved["postgres"], dict(image_id="postgres-id", digest=PIN, server_version="18.6",
                                 server_version_num=180006, target_digest=NEW_PG if changed else PIN,
                                 target_image_id=h.pg_image))
                self.assertIsNone(saved["pending"])
                self.assertEqual(saved["steps"][-1], "upgraded")
                self.assertFalse((h.folder / ".tqa-upgrade.json").exists())
                for word in ("Upgraded", "Settings › Status", "Settings › Environments", "existing task",
                             "workspaces' files", "To go back", str(h.backups)):
                    self.assertIn(word, text)
                self.inventory(h, text, False)

    def test_inst_u_034_never_initialise_a_different_volume(self):
        h = self.host("new-volume")
        (h.repository / FILE).write_text("    image: " + NEW_PG)
        text = self.invoke(h, 2)
        self.assertIn("volume", text)
        self.assertIn("Nothing was changed", text)
        self.assertFalse(h.order or list(h.backups.iterdir()))

    def test_inst_u_034_mismatching_database_stays_stopped(self):
        for fault in ("cluster", "volume"):
            with self.subTest(fault=fault):
                h = self.host(fault)
                (h.repository / FILE).write_text("    image: " + NEW_PG)
                text = self.invoke(h, 3)
                self.assertIn("postgres", h.order)
                self.assertNotIn("up", h.order)
                self.assertTrue(h.stopped)
                self.assertIn("stopped", text)

    def test_inst_u_034_ambiguous_edits_and_invalid_limit_are_read_only(self):
        for field in ("TQA_GATEWAY_IMAGE", "TQA_WEB_IMAGE", "image", "timeout"):
            for duplicate in (True, False):
                with self.subTest(field=field, duplicate=duplicate):
                    h = self.host()
                    opts = []
                    if field == "timeout":
                        opts = ["--start-timeout", "899" if duplicate else "x"]
                    else:
                        p = h.config if field == "image" else h.env
                        line, = [line for line in p.read_text().splitlines(True) if line.startswith(field + "=")]
                        p.write_text(p.read_text().replace(line, line * (2 if duplicate else 0)))
                    before = {p: p.read_bytes() for p in h.folder.iterdir()}
                    self.assertIn("Nothing was changed", self.invoke(h, 2, *opts))
                    self.assertEqual(before, {p: p.read_bytes() for p in h.folder.iterdir()})
                    self.assertFalse(h.order or list(h.backups.iterdir()))

    def test_inst_u_035_and_045_dump_or_readback_failure(self):
        for fault in ("dump", "disk", "short", "readback"):
            with self.subTest(fault=fault):
                h = self.host(fault)
                text = self.invoke(h, 3)
                self.assertIn("Your installation runs as before", text)
                self.assertEqual(["pull", "check", "stop", "dump"] +
                                 (["readback"] if fault in ("short", "readback") else []) + ["restart"], h.order)
                self.assertFalse(h.snapshot()["verified"])
                self.inventory(h, text, True)
                self.original(h)

    def test_inst_u_035_failed_recovery_keeps_the_only_journal_and_image_holds(self):
        h = self.host("dump")
        run = h.run
        def fail_restart(*args, **options):
            if args == h.compose + ("start", "web", "gateway"):
                raise StepFailed(PRIVATE)
            return run(*args, **options)
        h.run = fail_restart
        text = self.invoke(h, 3)
        self.assertIn("Recovery is incomplete. Keep all copies.", text)
        self.assertTrue(h.stopped)
        directory, = h.backups.iterdir()
        self.assertTrue(directory.name.endswith(".partial"))
        locator = json.loads((h.folder / ".tqa-upgrade.json").read_text())
        self.assertEqual(locator["journal"], str(directory / "backup.json"))
        self.assertNotIn("rm -r --", text)
        self.assertNotIn("docker image rm", text)
        self.assertIn("Keep the recovery journal in " + str(directory), text)
        self.assertIn("keys", text)
        holds = h.snapshot()["tags"]["holds"]
        self.assertTrue(holds)
        for tag in holds:
            self.assertIn(tag, text)
            self.assertIn(tag, h.tags)

    def test_inst_u_035_disk_stays_full_during_compensation(self):
        import upgrade_backup
        h = self.host("disk")
        store = upgrade_backup.store
        def full(path, obj, **options):
            if "dump" in h.order and h.backups in path.parents:
                raise OSError(28, "hidden failure on backup disk")
            return store(path, obj, **options)
        with patch("upgrade_backup.store", full):
            text = self.invoke(h, 3)
        self.assertIn("Your installation runs as before", text)
        self.assertIn("restart", h.order)
        self.assertFalse(h.snapshot()["verified"])
        self.inventory(h, text, True)
        self.original(h)

    def test_inst_u_036_and_045_pull_moved_minimal(self):
        h = self.host("pull")
        self.assertIn("Your installation runs as before", self.invoke(h, 3))
        self.assertEqual(["pull"], h.order)
        self.original(h)

    def test_inst_u_037_and_045_rejected_candidate(self):
        h = self.host("check")
        text = self.invoke(h, 3)
        self.assertIn("gateway.toml", text)
        self.assertIn("rejected", text)
        self.assertEqual(["pull", "check"], h.order)
        self.original(h)

    def test_inst_u_045_summarise_gateway_logs_without_repeating_or_disclosing_lines(self):
        refused = "Connection refused " + PRIVATE
        both = "CONNECTION REFUSED and permission denied " + PRIVATE
        cases = [
            ([PRIVATE] * 40, ["40 lines withheld."]),
            ([refused, both, refused] + [PRIVATE] * 37,
             ["connection refused", "permission denied", "37 lines withheld."]),
            ([PRIVATE, both], ["connection refused", "permission denied", "1 line withheld."]),
            ([refused] * 40, ["connection refused"]),
        ]
        for logs, expected in cases:
            with self.subTest(expected=expected):
                h = self.host("check")
                h.commands[h.compose + ("logs", "--no-color", "--tail", "40", "gateway")] = "\n".join(logs)
                text = self.invoke(h, 3)
                self.assertEqual([line for line in text.splitlines() if line.startswith("Gateway:")],
                                 ["Gateway: " + message for message in expected])
                self.original(h)

    def test_inst_u_037_keep_diagnosis_without_the_file_value(self):
        h = self.host()
        run = h.run
        def refuse(*args, **options):
            if args[-2:] == ("check", "/etc/tqa/gateway.toml"):
                raise StepFailed("configuration exceeds 64 KiB: " + PRIVATE)
            return run(*args, **options)
        h.run = refuse
        self.assertIn("configuration exceeds 64 KiB", self.invoke(h, 3))
        self.assertNotIn("stop", h.order)
        self.original(h)

    def test_inst_u_038_lost_contact_after_start_cannot_authorise_return(self):
        h = self.host()
        def disconnected(port, timeout):
            raise KeyboardInterrupt
        h.ready = disconnected
        text = self.invoke(h, 3)
        self.assertIn("Access revoked since then comes back", text)
        self.assertEqual(h.order[-1], "up")
        self.assertTrue((h.folder / ".tqa-upgrade.json").is_file())

    def test_inst_u_038_and_045_ready_wrong_id_never_silently_undo_work(self):
        for role in ("gateway", "web"):
            with self.subTest(role=role):
                h = self.host("wrong-" + role)
                text = self.invoke(h, 3)
                self.assertIn("Access revoked since then comes back", text)
                self.assertIn("ready", h.snapshot()["steps"])
                self.assertIn(h.compose + ("logs", "--no-color", "--tail", "40", "gateway"), h.calls)
                self.assertTrue(h.changed)
