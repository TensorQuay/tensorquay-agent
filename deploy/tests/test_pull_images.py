"""REL-U-013: deploy/pull-images.sh pulls a release's prebuilt images by version, pins each by the digest the registry
gave, tags the runtimes with the canonical environment tags the gateway registers (as deploy/build-images.sh does),
and prints step 1's three exports; a bad or missing version, or an image that came with no registry digest, is
refused. A registry timeout is tried once more (REL-U-018). No Docker: a recording `docker` on PATH answers as a daemon
would."""

import hashlib
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "deploy" / "pull-images.sh"

# The recording docker: appends each call to $DOCKER_LOG; `image inspect` answers a pulled image's digest (or none
# when $DOCKER_NO_DIGEST names it) and a local ID for tqa-runtime:base.
FAKE_DOCKER = textwrap.dedent("""\
    #!/usr/bin/env python3
    import hashlib, os, sys
    args = sys.argv[1:]
    with open(os.environ["DOCKER_LOG"], "a") as log:
        log.write(" ".join(args) + "\\n")
    if args[:1] == ["version"]:
        print(os.environ.get("DOCKER_ARCH", "amd64"))
    failing = os.environ.get("DOCKER_PULL_NAME")
    if args[:1] == ["pull"] and failing and args[-1].endswith(failing):
        # The named image's first DOCKER_PULL_FAILS pulls fail with DOCKER_PULL_ERROR, as the daemon says it.
        with open(os.environ["DOCKER_LOG"]) as log:
            tried = sum(1 for line in log if line.split() == args)
        if tried <= int(os.environ["DOCKER_PULL_FAILS"]):
            print("Error response from daemon: " + os.environ["DOCKER_PULL_ERROR"], file=sys.stderr)
            sys.exit(1)
    if args[:2] == ["image", "inspect"]:
        ref, form = args[-1], args[3]
        if "RepoDigests" in form:
            repository = ref.rsplit(":", 1)[0]
            if repository.rsplit("/", 1)[-1] != os.environ.get("DOCKER_NO_DIGEST"):
                # Another name's digest first, as an image pulled from a mirror too would list it.
                print("mirror.example/other@sha256:" + "0" * 64)
                print(repository + "@sha256:" + hashlib.sha256(ref.encode()).hexdigest())
        else:
            print("sha256:" + "1" * 64)
    """)

# The retry's wait, recorded in the same log and not waited.
FAKE_SLEEP = textwrap.dedent("""\
    #!/bin/sh
    echo "sleep $*" >> "$DOCKER_LOG"
    """)

FAKE_GIT = textwrap.dedent("""\
    #!/bin/sh
    [ -n "$GIT_TAG" ] && echo "$GIT_TAG" && exit 0
    exit 128
    """)


# The daemon's answer in 18.4.0's release check (only the image differs).
TIMEOUT = ('failed to resolve reference "{0}": failed to do request: Head "https://ghcr.io/v2/...": '
           'net/http: timeout awaiting response headers')


def digest(ref):
    return hashlib.sha256(ref.encode()).hexdigest()


class PullImagesTests(unittest.TestCase):
    def run_script(self, *args, **env):
        with tempfile.TemporaryDirectory() as scratch:
            bin_dir = Path(scratch) / "bin"
            bin_dir.mkdir()
            for name, body in (("docker", FAKE_DOCKER), ("git", FAKE_GIT), ("sleep", FAKE_SLEEP)):
                (bin_dir / name).write_text(body)
                (bin_dir / name).chmod(0o755)
            log = Path(scratch) / "docker.log"
            log.touch()
            environment = {"PATH": f"{bin_dir}:/usr/bin:/bin", "DOCKER_LOG": str(log), "HOME": scratch, **env}
            result = subprocess.run([str(SCRIPT), *args], capture_output=True, text=True, env=environment,
                                    timeout=60, check=False)
            return result, log.read_text().splitlines()

    def test_pulls_pins_tags_and_prints_the_exports(self):
        result, calls = self.run_script("18.0.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        pulls = [call for call in calls if call.startswith("pull ")]
        self.assertEqual(pulls, [f"pull --quiet ghcr.io/tensorquay/tensorquay-agent-{name}:18.0.0"
                                 for name in ("runtime", "gateway", "web")])
        runtime = "ghcr.io/tensorquay/tensorquay-agent-runtime@sha256:" + digest(
            "ghcr.io/tensorquay/tensorquay-agent-runtime:18.0.0")
        self.assertIn(f"tag {runtime} tqa-runtime:base", calls)
        self.assertIn(f"tag {runtime} tqa-runtime:minimal", calls)
        self.assertFalse(any("workstation" in call or "desktop" in call for call in calls), calls)
        exports = [line for line in result.stdout.splitlines() if line.startswith("export ")]
        gateway = "ghcr.io/tensorquay/tensorquay-agent-gateway"
        web = "ghcr.io/tensorquay/tensorquay-agent-web"
        self.assertEqual(exports, [
            "export TQA_RUNTIME_IMAGE='sha256:" + "1" * 64 + "'",
            f"export TQA_GATEWAY_IMAGE='{gateway}@sha256:{digest(gateway + ':18.0.0')}'",
            f"export TQA_WEB_IMAGE='{web}@sha256:{digest(web + ':18.0.0')}'",
        ])

    # TEST: REL-U-018
    def test_a_registry_timeout_is_tried_once_more_after_ten_seconds(self):
        """18.4.0's release check: the registry didn't answer a manifest request in time, and answered at once later."""
        gateway = "ghcr.io/tensorquay/tensorquay-agent-gateway:18.0.0"
        result, calls = self.run_script("18.0.0", DOCKER_PULL_NAME="tensorquay-agent-gateway:18.0.0",
                                        DOCKER_PULL_FAILS="1", DOCKER_PULL_ERROR=TIMEOUT.format(gateway))
        self.assertEqual(result.returncode, 0, result.stderr)
        pulls = [call for call in calls if call.startswith("pull ") or call.startswith("sleep ")]
        self.assertEqual(pulls, ["pull --quiet ghcr.io/tensorquay/tensorquay-agent-runtime:18.0.0",
                                 f"pull --quiet {gateway}", "sleep 10", f"pull --quiet {gateway}",
                                 "pull --quiet ghcr.io/tensorquay/tensorquay-agent-web:18.0.0"])
        self.assertIn("timeout awaiting response headers", result.stderr)
        self.assertIn(f"pulling {gateway}: the image registry didn't answer in time; trying once more in 10 s",
                      result.stderr)
        self.assertEqual(len([line for line in result.stdout.splitlines() if line.startswith("export ")]), 3)

    # TEST: REL-U-018
    def test_a_second_timeout_or_any_other_failure_is_final(self):
        gateway = "ghcr.io/tensorquay/tensorquay-agent-gateway:18.0.0"
        for fails, error, tries in ((2, TIMEOUT.format(gateway), 2),
                                    (1, f"manifest for {gateway} not found: manifest unknown", 1),
                                    (1, "Head \"https://ghcr.io/v2/...\": denied", 1)):
            with self.subTest(error=error, fails=fails):
                result, calls = self.run_script("18.0.0", DOCKER_PULL_NAME="tensorquay-agent-gateway:18.0.0",
                                                DOCKER_PULL_FAILS=str(fails), DOCKER_PULL_ERROR=error)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(calls.count(f"pull --quiet {gateway}"), tries)
                self.assertEqual(calls.count("sleep 10"), tries - 1)
                self.assertIn(error, result.stderr)
                self.assertFalse(any("tensorquay-agent-web" in call for call in calls), calls)
                self.assertNotIn("export ", result.stdout)

    # TEST: REL-U-018
    def test_the_transient_words_are_the_installers(self):
        """One list in two languages: the script's, and deploy/tools/shell.py's for the installer's own pulls."""
        import re
        import sys
        sys.path.insert(0, str(ROOT / "deploy" / "tools"))
        import shell
        script = SCRIPT.read_text()
        words = "".join(re.findall(r"^transient\+?='([^']*)'$", script, re.M))
        self.assertEqual(words, shell.TRANSIENT_PULL.pattern)
        # The engine's own words for each, and failures that a second try doesn't mend.
        for said in ('Head "https://ghcr.io/v2/x/manifests/1": net/http: timeout awaiting response headers',
                     'Get "https://ghcr.io/v2/": net/http: TLS handshake timeout',
                     'Get "https://ghcr.io/v2/": net/http: request canceled (Client.Timeout exceeded while awaiting '
                     'headers)',
                     'Get "https://ghcr.io/v2/": dial tcp: lookup ghcr.io on 192.0.2.53:53: read udp: i/o timeout',
                     'read tcp 192.0.2.2:51234->192.0.2.34:443: read: connection reset by peer',
                     'failed to copy: httpReadSeeker: failed open: failed to do request: Get "https://pkg-containers.'
                     'githubusercontent.com/...": context deadline exceeded',
                     'Get "https://ghcr.io/v2/": net/http: request canceled while waiting for connection',
                     'error pulling image configuration: download failed after attempts=6: unexpected EOF',
                     'unexpected status from HEAD request to https://ghcr.io/v2/x/manifests/1: 502 Bad Gateway',
                     'received unexpected HTTP status: 503 Service Unavailable',
                     'unexpected status from GET request to https://ghcr.io/v2/x/blobs/y: 504 Gateway Timeout'):
            with self.subTest(said=said):
                self.assertTrue(shell.TRANSIENT_PULL.search(said))
                self.assertTrue(subprocess.run(["grep", "-qE", words], input=said, text=True).returncode == 0)
        for said in ("manifest unknown", "denied", "pull access denied for x, repository does not exist",
                     "timed out after 3600 s", "no space left on device",
                     "unexpected status from HEAD request to https://ghcr.io/v2/x/manifests/1: 401 Unauthorized",
                     "unexpected status from GET request to https://ghcr.io/v2/x/manifests/1: 404 Not Found"):
            with self.subTest(said=said):
                self.assertFalse(shell.TRANSIENT_PULL.search(said))
                self.assertTrue(subprocess.run(["grep", "-qE", words], input=said, text=True).returncode == 1)

    def test_desktop_brings_the_workstation_and_both_canonical_tags(self):
        result, calls = self.run_script("--desktop", "v18.0.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pull --quiet ghcr.io/tensorquay/tensorquay-agent-workstation:18.0.0", calls)
        self.assertIn("pull --quiet ghcr.io/tensorquay/tensorquay-agent-desktop:18.0.0", calls)
        tags = [call.split()[-1] for call in calls if call.startswith("tag ")]
        self.assertEqual(tags, ["tqa-runtime:base", "tqa-runtime:minimal", "tqa-runtime:workstation",
                                "tqa-runtime:desktop"])
        self.assertIn("Desktop is registered the same way", result.stdout)

    # TEST: REL-U-014
    def test_fake_model_brings_the_test_model_tagged_as_the_installer_runs_it(self):
        """The scripted test model is a published image too, so a try without a model server builds nothing."""
        result, calls = self.run_script("--fake-model", "v18.0.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pull --quiet ghcr.io/tensorquay/tensorquay-agent-fake-model:18.0.0", calls)
        model = f"ghcr.io/tensorquay/tensorquay-agent-fake-model@sha256:{digest('ghcr.io/tensorquay/tensorquay-agent-fake-model:18.0.0')}"
        self.assertIn(f"tag {model} tqa-fake-model:local", calls)
        plain, plain_calls = self.run_script("v18.0.0")
        self.assertEqual(plain.returncode, 0, plain.stderr)
        self.assertFalse(any("fake-model" in call for call in plain_calls), plain_calls)

    # TEST: REL-U-016
    def test_microvms_bring_the_vm_host_image_tagged_for_microvms_beside_docker(self):
        """The VM host image is a release image (18.3.1); the guest kernel is not, deploy/microvms.sh builds it."""
        result, calls = self.run_script("--microvms", "v18.3.1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pull --quiet ghcr.io/tensorquay/tensorquay-agent-vmm:18.3.1", calls)
        vmm = "ghcr.io/tensorquay/tensorquay-agent-vmm"
        self.assertIn(f"tag {vmm}@sha256:{digest(vmm + ':18.3.1')} tqa-vmm:local", calls)
        self.assertIn("deploy/microvms.sh pins its ID", result.stdout)
        self.assertFalse(any("kernel" in call for call in calls), calls)
        plain, plain_calls = self.run_script("v18.3.1")
        self.assertEqual(plain.returncode, 0, plain.stderr)
        self.assertFalse(any("vmm" in call for call in plain_calls), plain_calls)

    # TEST: REL-U-016
    def test_microvms_on_another_architecture_are_refused_before_any_pull(self):
        result, calls = self.run_script("--microvms", "18.3.1", DOCKER_ARCH="arm64")
        self.assertEqual(result.returncode, 2)
        self.assertIn("amd64 (x86-64) computers only, and this Docker is arm64", result.stderr)
        self.assertFalse(any(call.startswith("pull ") for call in calls), calls)

    def test_the_version_defaults_to_the_checkouts_release_tag(self):
        result, calls = self.run_script(GIT_TAG="v18.1.2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pull --quiet ghcr.io/tensorquay/tensorquay-agent-gateway:18.1.2", calls)

    def test_another_registry_holds_the_same_names(self):
        result, calls = self.run_script("18.0.0-rc.1", TQA_IMAGE_REGISTRY="localhost:5000/tq")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("pull --quiet localhost:5000/tq/tensorquay-agent-web:18.0.0-rc.1", calls)
        self.assertIn("export TQA_WEB_IMAGE='localhost:5000/tq/tensorquay-agent-web@sha256:", result.stdout)

    def test_refuses_without_a_release_or_with_a_bad_one(self):
        for args in ((), ("latest",), ("18.0",), ("18.0.0", "18.0.1"), ("--fake-model",)):
            with self.subTest(args=args):
                result, calls = self.run_script(*args)
                self.assertEqual(result.returncode, 2, result.stdout)
                self.assertEqual(calls, [], "nothing is pulled")

    def test_refuses_an_image_the_registry_gave_no_digest(self):
        result, calls = self.run_script("18.0.0", DOCKER_NO_DIGEST="tensorquay-agent-gateway")
        self.assertEqual(result.returncode, 1)
        self.assertIn("has no digest from the registry", result.stderr)
        self.assertFalse(any(call.startswith("pull --quiet ghcr.io/tensorquay/tensorquay-agent-web") for call in calls))
        self.assertNotIn("export ", result.stdout)


if __name__ == "__main__":
    unittest.main()
