"""The installer check's own registry (INST-I-001): it serves every image the installer pulls. No engine is used."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import install_check as check

# Stands in for docker under the real deploy/pull-images.sh: a pull succeeds only for a name in $SERVED.
DOCKER = """#!/bin/sh
case "$1 $2" in
  "pull --quiet") grep -qxF "$3" "$SERVED" || { echo "manifest unknown: $3" >&2; exit 1; } ;;
  "image inspect") case "$5" in *:*:*) echo "${5%:*}@sha256:0" ;; *) echo "sha256:0" ;; esac ;;
esac
"""


class OwnRegistry(unittest.TestCase):
    def test_it_serves_what_the_installer_pulls(self):
        env = {name: "sha256:" + "0" * 64 for name in (*check.IMAGES.values(), "TQA_FAKE_MODEL_IMAGE")}
        host = check.Check(Path.cwd(), env)
        self.addCleanup(host.scratch.rmdir)
        served = []

        def docker(args, **_):
            if args[1] == "push":
                served.append(args[-1])
            return subprocess.CompletedProcess(args, 0, stdout="127.0.0.1:5000\n" if args[1] == "port" else "")

        with patch.object(check, "run", docker):
            registry = host.mirror()
        with tempfile.TemporaryDirectory() as folder:
            names, tool = Path(folder, "served"), Path(folder, "docker")
            names.write_text("\n".join(served) + "\n")
            tool.write_text(DOCKER)
            tool.chmod(0o700)
            # The options that the installer gives it for this check's --fake-model --no-workstation.
            done = subprocess.run([str(check.ROOT / "deploy/pull-images.sh"), "--fake-model", host.version],
                                  env={"PATH": folder + os.pathsep + os.environ["PATH"], "SERVED": str(names),
                                       "TQA_IMAGE_REGISTRY": registry}, capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0, done.stderr)


if __name__ == "__main__":
    unittest.main()
