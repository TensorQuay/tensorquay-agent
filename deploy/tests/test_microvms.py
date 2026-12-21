"""REL-U-017: deploy/microvms.sh (and deploy/install.sh --microvms) add microVMs beside Docker to an installation made
by the installer: the release's VM host image by digest, a guest kernel built here and copied in as the gateway's uid 1000
with no network, a [firecracker] section it alone rewrites, the gateway's own check, a restart and its log's verdict.
No Docker: a scripted host answers each command and records it."""

from pathlib import Path
import stat
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "deploy" / "tools"))

import install_files  # noqa: E402
import microvms  # noqa: E402
import shell  # noqa: E402

VMM = "ghcr.io/tensorquay/tensorquay-agent-vmm"
VMM_DIGEST = VMM + "@sha256:" + "d" * 64
VMM_ID = "sha256:" + "e" * 64
RUNTIME_ID = "sha256:" + "a" * 64
GATEWAY = "ghcr.io/tensorquay/tensorquay-agent-gateway@sha256:" + "b" * 64
READY_LOG = 'gateway-1  | {"level":"INFO","fields":{"message":"microVMs run beside Docker\'s sandboxes"}}\n'
UNREADY_LOG = ('gateway-1  | {"level":"WARN","fields":{"reason":"kernel","code":"preflight",'
               '"message":"microVMs beside Docker are not ready"}}\n')


# The daemon's answer in 18.4.0's release check.
TIMEOUT = ('failed to resolve reference "{0}:18.3.1": failed to do request: Head "https://ghcr.io/v2/tensorquay/'
           'tensorquay-agent-vmm/manifests/18.3.1": net/http: timeout awaiting response headers'.format(VMM))


class FakeIO:
    def __init__(self):
        self.said = []

    def say(self, line):
        self.said.append(line)


class FakeSystem:
    """Answers deploy/microvms.sh's commands as an amd64 host with KVM granted would; records each."""

    def __init__(self, *, arch="amd64", host_check="kvm: ok\nexit=0", tag="v18.3.1", check_fails=False,
                 log=READY_LOG, build_makes=("vmlinux", "manifest.json"), pull_errors=()):
        self.arch, self.host_check, self.tag, self.check_fails = arch, host_check, tag, check_fails
        self.log, self.build_makes = log, build_makes
        # Each pull fails with the next of these, as the daemon says it, until none is left.
        self.pull_errors = list(pull_errors)
        self.commands, self.copied_from_mode, self.slept = [], None, []

    def run(self, args, *, env=None, capture=False, timeout=None):
        args = list(args)
        self.commands.append(args)
        if args[:3] == ["git", "describe", "--tags"]:
            if self.tag is None:
                raise shell.CommandFailed(args, 128, "fatal: no tag exactly matches")
            return self.tag + "\n"
        if args[:2] == ["docker", "version"]:
            return self.arch + "\n"
        if args[:2] == ["sh", "-c"] and "host-setup.sh --check" in args[2]:
            return self.host_check + "\n"
        if args[:2] == ["docker", "pull"] and self.pull_errors:
            raise shell.CommandFailed(args, 1, "Error response from daemon: " + self.pull_errors.pop(0) + "\n")
        if args[:2] == ["docker", "pull"] or args[:2] == ["docker", "tag"]:
            return ""
        if args[:2] == ["docker", "image"] and "RepoDigests" in args[4]:
            return "mirror.example/other@sha256:" + "0" * 64 + "\n" + VMM_DIGEST + "\n"
        if args[:2] == ["docker", "image"] and args[4] == "{{.Id}}":
            return VMM_ID + "\n"
        if args[:2] == ["docker", "build"]:
            dest = Path(next(arg for arg in args if arg.startswith("type=local,dest=")).split("dest=", 1)[1])
            dest.mkdir(mode=0o700)
            for name in self.build_makes:
                (dest / name).write_text(name)
                (dest / name).chmod(0o600)
            return ""
        if args[:2] == ["docker", "run"] and "cp /kernel/vmlinux" in args[-1]:
            kernel = next(arg for arg in args if arg.endswith(",target=/kernel,readonly"))
            source = Path(kernel.split("source=", 1)[1].split(",", 1)[0])
            modes = {name: stat.S_IMODE((source / name).stat().st_mode) for name in microvms.KERNEL_FILES}
            self.copied_from_mode = (stat.S_IMODE(source.stat().st_mode), modes)
            return ""
        if args[:2] == ["docker", "run"] and args[-2:] == ["check", "/etc/tqa/gateway.toml"]:
            if self.check_fails:
                raise shell.CommandFailed(args, 1, "gateway.toml: [firecracker] vmm_image: no such image")
            return "configuration ok\n"
        if args[:2] == ["docker", "compose"] and "up" in args:
            return ""
        if args[:2] == ["docker", "compose"] and "logs" in args:
            return self.log
        raise AssertionError("a command the scripted host doesn't know: {}".format(args))

    def http(self, method, url, *, body=None, headers=None, timeout=None):
        assert url.endswith("/readyz"), url
        return 200, None

    def sleep(self, seconds):
        self.slept.append(seconds)

    def uid(self):
        return 1001

    def account(self, uid):
        return "agent"


class RestartFails(FakeSystem):
    """The scripted host whose gateway exits at the restart, with two Docker networks."""

    def run(self, args, *, env=None, capture=False, timeout=None):
        args = list(args)
        if args[:2] == ["docker", "compose"] and "up" in args:
            self.commands.append(args)
            raise shell.CommandFailed(args, 1, "container tqa-gateway exited (1)")
        if args[:3] == ["docker", "network", "ls"]:
            self.commands.append(args)
            return "bridge\ntqa-sandboxes-old\n"
        if args[:3] == ["docker", "network", "inspect"]:
            self.commands.append(args)
            return "bridge\t\t\t203.0.113.0/24 \ntqa-sandboxes-old\t\ttqa-sandboxes-old\t192.0.2.8/29 \n"
        if args == ["docker", "info", "--format", "{{.SystemTime}}"]:
            self.commands.append(args)
            return "2026-12-12T10:35:01.5+08:00\n"
        return super().run(args, env=env, capture=capture, timeout=timeout)


class MicroVMsTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.install_dir = Path(scratch.name) / "tensorquay"
        # Made by the installer's own writer, as deploy/install.sh makes it: compose.env names no runtime image,
        # gateway.toml's [runtime] does (5 Dec 2026: a fixture with TQA_RUNTIME_IMAGE in compose.env hid that every
        # installer-made installation was refused).
        key = Path(scratch.name) / "model.key"
        key.write_text("local\n")
        key.chmod(0o600)
        install_files.create({"TQA_INSTALL_DIR": str(self.install_dir), "TQA_PROVIDER_KEY_FILE": str(key),
                              "TQA_MODEL_BASE_URL": "http://192.0.2.10:8000/v1", "TQA_MODEL": "local-model",
                              "TQA_RUNTIME_IMAGE": RUNTIME_ID, "TQA_GATEWAY_IMAGE": GATEWAY, "TQA_HTTP_PORT": "8080"},
                             ROOT)
        self.toml = self.install_dir / "gateway.toml"
        self.before = self.toml.read_text()

    def run_it(self, system, *args):
        io = FakeIO()
        code = microvms.main(["--install-dir", str(self.install_dir), *args], io=io, system=system, repository=ROOT)
        return code, io.said

    # TEST: REL-U-017
    def test_adds_the_vm_host_image_a_kernel_built_here_and_its_section_then_restarts(self):
        system = FakeSystem()
        code, said = self.run_it(system)
        self.assertEqual(code, 0, said)
        steps = [command[:2] for command in system.commands]
        self.assertLess(steps.index(["docker", "pull"]), steps.index(["docker", "build"]))
        self.assertIn(["docker", "pull", "--quiet", VMM + ":18.3.1"], system.commands)
        self.assertIn(["docker", "tag", VMM_DIGEST, "tqa-vmm:local"], system.commands)
        build = next(command for command in system.commands if command[:2] == ["docker", "build"])
        self.assertEqual(build[2:6], ["-f", "images/rootfs/kernel/Dockerfile", "--target", "kernel"])
        copy = next(command for command in system.commands if "cp /kernel/vmlinux" in command[-1])
        self.assertEqual(copy[copy.index("--user") + 1], "1000:1000")
        self.assertEqual(copy[copy.index("--network") + 1], "none")
        self.assertIn(RUNTIME_ID, copy)
        self.assertIn("type=bind,source={},target=/storage".format(self.install_dir / "storage"), copy)
        # Built under umask 077, read by another uid: the folder and files are opened up before the copy.
        self.assertEqual(system.copied_from_mode, (0o755, {"vmlinux": 0o644, "manifest.json": 0o644}))
        self.assertTrue(self.toml.read_text().endswith('[firecracker]\nvmm_image = "{}"\n'.format(VMM_ID)))
        self.assertTrue(self.toml.read_text().startswith(self.before))
        check = next(command for command in system.commands if command[-2:] == ["check", "/etc/tqa/gateway.toml"])
        self.assertIn(GATEWAY, check)
        up = next(command for command in system.commands if command[:2] == ["docker", "compose"] and "up" in command)
        self.assertEqual(up[-4:], ["--no-build", "--force-recreate", "--wait", "gateway"])
        self.assertIn("MicroVMs run beside Docker.", said[-1])
        self.assertIn("Settings › Environments", said[-1])

    # TEST: REL-U-017
    def test_a_rerun_after_an_upgrade_replaces_only_its_own_section(self):
        self.toml.write_text(self.before + microvms.section("sha256:" + "1" * 64) + "[workspaces]\n"
                             "quota_bytes = 1\n")
        code, said = self.run_it(FakeSystem())
        self.assertEqual(code, 0, said)
        text = self.toml.read_text()
        self.assertEqual(text.count("[firecracker]"), 1)
        self.assertNotIn("1" * 64, text)
        self.assertIn('vmm_image = "{}"'.format(VMM_ID), text)
        self.assertIn("[workspaces]\nquota_bytes = 1\n", text)

    # TEST: REL-U-017
    def test_the_runtime_image_is_read_from_gateway_toml_and_its_absence_refused_before_any_pull(self):
        self.assertEqual(microvms.runtime_image(self.before), RUNTIME_ID)
        self.assertEqual(microvms.runtime_image('[runtime]\nbackend = "docker"\nimage = "tqa-runtime:base"\n[web]\n'),
                         "tqa-runtime:base")
        self.assertEqual(microvms.runtime_image('[firecracker]\nimage = "x"\n[runtime]\nbackend = "docker"\n'), "")
        self.toml.write_text(self.before.replace('image="{}"\n'.format(RUNTIME_ID), ""))
        system = FakeSystem()
        code, said = self.run_it(system)
        self.assertEqual(code, 2)
        self.assertIn("names no runtime image", said[-1])
        self.assertFalse([command for command in system.commands if command[:2] == ["docker", "pull"]])

    # TEST: REL-U-017
    def test_a_section_written_by_hand_is_never_touched_and_said_before_any_pull(self):
        for text in (self.before + '[firecracker]\nvmm_image = "x"\n',
                     self.before + "\n" + microvms.MARKER + '\n[firecracker]\nvmm_image = "x"\nsubnet = "192.0.2.0/24"\n'):
            with self.subTest(text=text):
                self.toml.write_text(text)
                system = FakeSystem()
                code, said = self.run_it(system)
                self.assertEqual(code, 2)
                self.assertIn("written by hand", said[-1])
                self.assertEqual(self.toml.read_text(), text)
                self.assertFalse([command for command in system.commands if command[:2] == ["docker", "pull"]])

    # TEST: REL-U-017
    def test_another_architecture_or_a_host_without_kvm_stops_before_anything_is_pulled(self):
        code, said = self.run_it(FakeSystem(arch="arm64"))
        self.assertEqual(code, 2)
        self.assertIn("amd64 (x86-64) computers only, and this Docker is arm64", said[-1])
        system = FakeSystem(host_check="kvm: /dev/kvm has no grant for uid 175535 (run --apply)\nexit=1")
        code, said = self.run_it(system)
        self.assertEqual(code, 2)
        self.assertIn("no grant for uid 175535", said[-1])
        self.assertIn("sudo deploy/firecracker/host-setup.sh --apply --user agent", said[-1])
        self.assertNotIn("exit=1", said[-1])
        self.assertFalse([command for command in system.commands if command[:2] in (["docker", "pull"],
                                                                                   ["docker", "build"])])
        self.assertEqual(self.toml.read_text(), self.before)

    # TEST: REL-U-018
    def test_a_registry_timeout_is_tried_once_more_and_the_run_goes_on(self):
        """18.4.0's release check: this pull timed out once, and the same command a minute later passed."""
        system = FakeSystem(pull_errors=[TIMEOUT])
        code, said = self.run_it(system)
        self.assertEqual(code, 0, said)
        pull = ["docker", "pull", "--quiet", VMM + ":18.3.1"]
        self.assertEqual(system.commands.count(pull), 2)
        self.assertEqual(system.slept[:1], [shell.PULL_RETRY_SECONDS])
        self.assertIn("The image registry didn't answer in time; trying once more in 10 s…", said)
        self.assertIn(VMM_ID, self.toml.read_text())

    # TEST: REL-U-018
    def test_a_second_timeout_or_another_refusal_stops_before_anything_changes(self):
        pull = ["docker", "pull", "--quiet", VMM + ":18.3.1"]
        for errors, tries in (([TIMEOUT, TIMEOUT], 2), (["manifest for {}:18.3.1 not found: manifest unknown"
                                                          .format(VMM)], 1)):
            with self.subTest(errors=errors):
                system = FakeSystem(pull_errors=errors)
                code, said = self.run_it(system)
                self.assertEqual(code, 3)
                self.assertEqual(system.commands.count(pull), tries)
                self.assertEqual(len(system.slept), tries - 1)
                report = "\n".join(said)
                self.assertIn("Pulling the VM host image failed.", report)
                self.assertIn(errors[-1], report)
                self.assertFalse([command for command in system.commands if command[:2] == ["docker", "build"]])
                self.assertEqual(self.toml.read_text(), self.before)

    # TEST: REL-U-017
    def test_a_section_the_gateway_refuses_is_taken_back_and_nothing_restarts(self):
        system = FakeSystem(check_fails=True)
        code, said = self.run_it(system)
        self.assertEqual(code, 3)
        self.assertIn("Checking gateway.toml failed.", said)
        self.assertEqual(self.toml.read_text(), self.before)
        self.assertFalse([command for command in system.commands if command[:2] == ["docker", "compose"]])

    # TEST: REL-U-017
    def interrupted(self, *words):
        """Ctrl+C while the command that holds these words runs (INST-U-019)."""
        system, real = FakeSystem(), FakeSystem.run

        def run(args, **options):
            if all(word in args for word in words):
                system.commands.append(list(args))
                raise KeyboardInterrupt
            return real(system, args, **options)
        system.run = run
        try:
            return (*self.run_it(system), system)
        except KeyboardInterrupt:
            self.fail("Ctrl+C ended in a traceback")  # unittest itself would stop at it

    def test_ctrl_c_ends_in_words_and_never_leaves_a_section_the_gateway_hasnt_checked(self):
        before = self.toml.read_text()
        code, out, system = self.interrupted("check", "/etc/tqa/gateway.toml")
        self.assertEqual(code, 130)
        self.assertIn("Stopped. To go on, run the same command again", "\n".join(out))
        self.assertEqual(self.toml.read_text(), before)
        self.assertFalse(any("up" in command for command in system.commands))

    def test_ctrl_c_while_the_gateway_restarts_is_finished_by_the_same_command(self):
        code, out, _ = self.interrupted("compose", "up")
        self.assertEqual(code, 130)
        self.assertIn("brings the gateway back", " ".join(out))
        again = FakeSystem()
        code, out = self.run_it(again)
        self.assertEqual(code, 0, out)
        self.assertTrue(any("up" in command for command in again.commands), "the gateway was never started again")

    def test_a_gateway_that_says_microvms_arent_ready_is_reported_with_its_reason(self):
        code, said = self.run_it(FakeSystem(log=READY_LOG + UNREADY_LOG))
        self.assertEqual(code, 3)
        self.assertIn("microVMs aren't ready (kernel)", said[-1])
        code, said = self.run_it(FakeSystem(log=""))
        self.assertEqual(code, 3)
        self.assertIn("its log says nothing yet", said[-1])

    # TEST: REL-U-017
    def test_a_kernel_build_that_made_nothing_changes_nothing(self):
        system = FakeSystem(build_makes=("manifest.json",))
        code, said = self.run_it(system)
        self.assertEqual(code, 3)
        self.assertIn("made no vmlinux", said[-1])
        self.assertEqual(self.toml.read_text(), self.before)
        self.assertIsNone(system.copied_from_mode)

    def test_no_installation_no_release_tag_or_a_dry_run(self):
        code, said = microvms.main(["--install-dir", str(self.install_dir / "none")], io=FakeIO(), system=FakeSystem(),
                                   repository=ROOT), None
        self.assertEqual(code, 2)
        code, said = self.run_it(FakeSystem(tag=None))
        self.assertEqual(code, 2)
        self.assertIn("Name the release", said[-1])
        system = FakeSystem()
        code, said = self.run_it(system, "--dry-run", "18.3.1")
        self.assertEqual(code, 0)
        self.assertIn("Would pull tensorquay-agent-vmm:18.3.1", said[-1])
        self.assertFalse([command for command in system.commands if command[:2] in (["docker", "pull"],
                                                                                   ["docker", "build"])])
        self.assertEqual(self.toml.read_text(), self.before)

    # TEST: REL-U-017
    def test_the_licences_are_said_once_before_the_kernel_is_built_and_in_a_dry_run(self):
        # The Product Owner's choice of 8 Dec 2026: a plain notice of what is built here and its licence, no prompt.
        code, said = self.run_it(FakeSystem())
        self.assertEqual(code, 0, said)
        notices = [index for index, line in enumerate(said) if line == microvms.LICENCES]
        building = next(index for index, line in enumerate(said) if line.startswith("Building the guest kernel"))
        self.assertEqual(len(notices), 1, said)
        self.assertLess(notices[0], building)
        for words in ("Linux (GPL-2.0)", "built on this computer", "never ships it", "Firecracker (Apache-2.0)"):
            self.assertIn(words, microvms.LICENCES)
        code, said = self.run_it(FakeSystem(), "--dry-run", "18.3.1")
        self.assertEqual(code, 0)
        self.assertEqual(said[-2:], [microvms.LICENCES, said[-1]])
        self.assertIn("Would pull", said[-1])

    # TEST: INST-U-005
    def test_a_restart_that_fails_says_the_gateways_first_error_and_the_network_it_names(self):
        log = ('{"level":"ERROR","fields":{"message":"the sandbox network pool overlaps an existing network or route",'
               '"conflict":"192.0.2.8/29","pool":"10.213.0.0/16"}}\n'
               '{"level":"ERROR","fields":{"message":"a start-up step failed","step":"sandbox backend"}}\n')
        system = RestartFails(log=log)
        code, said = self.run_it(system)
        self.assertEqual(code, 3)
        self.assertEqual(said[-2:], ["The gateway says: the sandbox network pool overlaps an existing network or route "
                                     "(conflict 192.0.2.8/29, pool 10.213.0.0/16)",
                                     "192.0.2.8/29 is Docker's network tqa-sandboxes-old, made by TensorQuay for "
                                     "tqa-sandboxes-old: if nothing needs it, docker network rm tqa-sandboxes-old "
                                     "removes it."])
        logs = next(command for command in system.commands if "logs" in command)
        self.assertEqual(logs[logs.index("--since") - 1:logs.index("--since")], ["--no-log-prefix"])


if __name__ == "__main__":
    unittest.main()
