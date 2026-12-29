"""The attachments suite's driver (demo_attachments.py), without Docker: its scenario, its routes and its limits."""

import json
from pathlib import Path
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import demo_attachments as attachments

ROOT = Path(__file__).resolve().parents[2]
LOCAL = ("[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='http://fake-model:8080/v1'\nmodel='fixture'\n"
         "auth={kind='bearer'}\nkey_ref='secrets/local'\n")


class AttachmentsTests(unittest.TestCase):
    def test_every_story_s_phrase_is_in_the_scenario_and_in_the_spec(self):
        scenario = json.loads((attachments.FIXTURES / "attachments.json").read_text())
        self.assertEqual(scenario["select"], "prompt")
        spec = (ROOT / "web/e2e/attachments-stack.spec.ts").read_text()
        for phrase in {reply["when"] for reply in scenario["responses"]}:
            self.assertIn(phrase, spec)

    def test_the_suite_runs_its_own_stories(self):
        """A suite the browser's configuration doesn't name runs the basic story instead, and ends green."""
        self.assertIn('attachments: "attachments-stack.spec.ts"', (ROOT / "web/playwright.stack.config.ts").read_text())

    def configured(self, gateway):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "models.toml").write_text(LOCAL)
            (directory / "gateway.toml").write_text(gateway)
            with patch.object(attachments.compose, "ownership"):
                attachments.configure(directory, {})
            return tuple(tomllib.loads((directory / name).read_text()) for name in ("models.toml", "gateway.toml"))

    def test_one_route_sees_and_one_hears(self):
        models, gateway = self.configured("listen='x'\n")
        self.assertEqual([(route["name"], route.get("vision"), route.get("hearing")) for route in models["routes"]],
                         [("local", None, None), ("sees", True, None), ("hears", None, True)])
        self.assertEqual(gateway["files"], {"uploads_bytes": 30 * 1024 * 1024, "download_bytes": 400 * 1024 * 1024})

    def test_a_microvm_s_workspace_has_room_for_the_large_file(self):
        _, gateway = self.configured("[workspaces]\nquota_bytes = 5\n")
        self.assertEqual(gateway["workspaces"]["quota_bytes"], 1024 * 1024 * 1024)

    def test_a_files_table_of_the_stack_s_own_is_refused(self):
        with self.assertRaisesRegex(ValueError, "files"):
            self.configured("[files]\nupload_bytes=1\n")


if __name__ == "__main__":
    unittest.main()
