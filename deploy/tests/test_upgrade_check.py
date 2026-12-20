"""Image checks across the fixture's private registry."""
import json
import subprocess
import unittest
from unittest.mock import patch

import upgrade_check as check


class RegistryRoundTrip(unittest.TestCase):
    def compare(self, pulled, source):
        def inspect(command, check=True):
            prefix = ["docker", "image", "inspect", "--format"]
            images = {"pulled-id": pulled, "release": source}
            self.assertIn(command[-1], images)
            if command == prefix + ["{{.Id}}", "release"]:
                output = "source-id"
            else:
                self.assertEqual(command, prefix + ["{{json .RootFS.Layers}}", command[-1]])
                output = json.dumps(images[command[-1]])
            return subprocess.CompletedProcess(command, 0, stdout=output + "\n")

        with patch.object(check, "run", inspect), patch.object(check.fixture, "run", inspect):
            check.check_image("gateway", "pulled-id", "release")

    def test_new_registry_id_with_the_same_layers(self):
        self.compare(["base", "gateway"], ["base", "gateway"])

    def test_wrong_order_changed_or_unavailable_layers(self):
        for pulled in (["gateway", "base"], ["base", "web"], [], None):
            with self.subTest(pulled=pulled), self.assertRaises(check.fixture.CheckFailed):
                self.compare(pulled, ["base", "gateway"])
        with self.assertRaises(check.fixture.CheckFailed):
            self.compare([], [])
