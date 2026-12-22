"""INST-U-057 and INST-U-058 (found on 22 Dec 2026 as a new customer): the install guide says how to add Desktop to an
installation that runs already, in one place, and how to remove the images after the last installation, which
`docker image prune` leaves. The guide's blocks run here as a person pastes them, against a scripted docker."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
ADD = "### Adding Desktop or Workstation to an installation"
REMOVE = "### Removing the images"

# Answers `images` and `network ls` from files and records every call; a removal takes the images off the list.
DOCKER = r"""#!/bin/sh
printf '%s\n' "$*" >> "$HERE/calls"
case "$1 $2" in
  "network ls") cat "$HERE/networks" ;;
  "images --format") cat "$HERE/images" ;;
esac
"""
OURS = ["ghcr.io/tensorquay/tensorquay-agent-gateway:18.6.0", "ghcr.io/tensorquay/tensorquay-agent-fake-model:18.6.0",
        "tqa-runtime:base", "tqa-runtime:desktop", "tqa-fake-model:local", "tqa-gateway:local", "tqa-web:local",
        "tqa-vmm:local"]
OTHERS = ["postgres:18.6-alpine", "tianon/toybox:<none>", "tqa-env:data-r", "mytqa-runtime:base", "tqa-runtime:<none>",
          "example.org/tensorquay/tensorquay-agent-gateway:1", "ghcr.io/other/tensorquay-agent-web:1"]


def section(title):
    guide = (ROOT / "deploy" / "README.md").read_text()
    found = re.search("^" + re.escape(title) + r"\n(.*?)(?=^#{2,3} )", guide, re.M | re.S)
    if found is None:
        raise AssertionError("the install guide has no part {!r}".format(title))
    return found[1]


def blocks(text):
    return re.findall(r"^```sh\n(.*?)^```", text, re.M | re.S)


class ImagesGuide(unittest.TestCase):
    def paste(self, block, networks="", images=()):
        with tempfile.TemporaryDirectory() as folder:
            here = Path(folder)
            (here / "docker").write_text(DOCKER)
            (here / "docker").chmod(0o755)
            (here / "networks").write_text(networks)
            (here / "images").write_text("".join(image + "\n" for image in images))
            done = subprocess.run(["bash", "-c", block], capture_output=True, text=True, timeout=30, cwd=ROOT,
                                  env={"PATH": "{}:{}".format(here, os.environ["PATH"]), "HERE": folder, "HOME": folder})
            calls = (here / "calls").read_text().splitlines() if (here / "calls").exists() else []
            return done, calls

    # TEST: INST-U-058
    def test_only_this_products_images_are_removed(self):
        [block] = blocks(section(REMOVE))
        done, calls = self.paste(block, images=OURS + OTHERS)
        self.assertEqual(done.returncode, 0, done.stderr)
        removals = [call.split()[2:] for call in calls if call.startswith("image rm")]
        self.assertEqual(removals, [OURS])

    # TEST: INST-U-058
    def test_nothing_is_removed_while_an_installation_is_here(self):
        [block] = blocks(section(REMOVE))
        done, calls = self.paste(block, networks="tqa-sandboxes-second\n", images=OURS)
        self.assertEqual([call for call in calls if call.startswith("image rm")], [])
        self.assertIn("tqa-sandboxes-second", done.stderr)

    # TEST: INST-U-058
    def test_with_no_image_of_ours_nothing_is_asked_of_docker(self):
        [block] = blocks(section(REMOVE))
        _, calls = self.paste(block, images=OTHERS)
        self.assertEqual([call for call in calls if call.startswith("image rm")], [])

    # TEST: INST-U-057
    def test_desktop_is_added_by_a_pull_and_a_restart_of_the_gateway(self):
        [block] = blocks(section(ADD))
        lines = block.splitlines()
        self.assertEqual(lines[0], 'export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"')
        self.assertEqual(lines[1], "deploy/pull-images.sh --desktop")
        rest = "\n".join([lines[0]] + lines[2:])
        done, calls = self.paste(rest)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(len(calls), 1, calls)
        self.assertRegex(calls[0], r"^compose --env-file /\S+/\.local/share/tensorquay/compose\.env "
                                   r"-f deploy/compose/docker\.yml restart gateway$")

    # TEST: INST-U-057
    def test_the_desktop_guide_and_the_scripts_point_there(self):
        link = "../../deploy/README.md#adding-desktop-or-workstation-to-an-installation"
        self.assertIn(link, (ROOT / "docs" / "user-guide" / "desktop.md").read_text())
        for script in ("pull-images.sh", "build-images.sh"):
            self.assertIn("Adding Desktop or Workstation to an installation",
                          (ROOT / "deploy" / script).read_text(), script)


if __name__ == "__main__":
    unittest.main()
