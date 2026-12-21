#!/usr/bin/env python3
"""Adds microVMs beside Docker to an installation made by deploy/install.sh (18.3.1, the PO's option A of 30 Nov 2026,
REL-U-017): the release's VM host image, pulled by digest; the guest kernel, built on this computer from this checkout
and never published (GPL-2.0, ADR-0006 pt 8); the kernel copied into the storage root as the gateway's user; and a
[firecracker] section that pins the VM host image by its ID. The gateway is then recreated and says whether microVMs run
beside Docker. New workspaces stay in Docker until an administrator chooses microVMs in Settings › Environments, which
builds each environment's root filesystem first. Run again after an upgrade: it pins the new release's VM host image and
kernel in the section it wrote, and never edits a section written by hand.

Usage: deploy/microvms.sh [--install-dir DIR] [--dry-run] [VERSION]"""
import argparse
import io as text_io
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import install  # noqa: E402
from install import Refused, StepFailed  # noqa: E402
import shell  # noqa: E402

# The section this command writes starts with this line, so a rerun knows it may replace the section.
MARKER = "# Written by deploy/microvms.sh: microVMs beside Docker (deploy/firecracker/README.md)."
READY_LINE = "microVMs run beside Docker's sandboxes"
UNREADY_LINE = "microVMs beside Docker are not ready"
VERSION = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$")
KERNEL_FILES = ("vmlinux", "manifest.json")
# The guest kernel compiles from source: minutes on a desktop, longer on a small machine.
KERNEL_SECONDS = 3 * 3600
# Said before anything is pulled or built (the Product Owner's choice of 8 Dec 2026: a plain notice, no prompt).
LICENCES = ("Licences: the guest kernel is Linux (GPL-2.0), built on this computer from kernel.org's source; TensorQuay "
            "Agent never ships it. The VM host runs Firecracker (Apache-2.0) with our patch (Apache-2.0). "
            "deploy/firecracker/README.md#8-licences has the details.")


def parse(argv):
    parser = argparse.ArgumentParser(
        prog="deploy/microvms.sh", allow_abbrev=False,
        description="Add microVMs beside Docker to an installation made by deploy/install.sh: pulls the release's VM "
                    "host image, builds the guest kernel on this computer, and restarts the gateway with both. New "
                    "tasks stay in Docker containers until you choose microVMs in Settings › Environments.")
    parser.add_argument("version", nargs="?", help="the release, for example 18.3.1; by default this checkout's tag")
    parser.add_argument("--install-dir", help="the installation (default ~/.local/share/tensorquay)")
    parser.add_argument("--dry-run", action="store_true", help="check, then say what it would pull, build and write")
    return parser.parse_args(argv)


def section(vmm_id):
    return "\n{}\n[firecracker]\nvmm_image = \"{}\"\n".format(MARKER, vmm_id)


# Exactly the section `section` writes; one edited by hand no longer matches and counts as hand-written.
# It ends at the file's end, a blank line or the next table: a key added to it makes it hand-written.
WRITTEN = re.compile(r"\n?" + re.escape(MARKER) + r"\n\[firecracker\]\nvmm_image = \"[^\"\n]*\"(?:\Z|\n(?=\Z|\n|\[))")


def with_section(text, vmm_id):
    """gateway.toml with this command's [firecracker] section for `vmm_id`: added, or the one it wrote earlier replaced.
    A section written or edited by hand is never touched (README section 4 has its other settings)."""
    text = WRITTEN.sub("\n", text, count=1)
    if re.search(r"^\[firecracker\]", text, re.M):
        raise Refused("gateway.toml already has a [firecracker] section written by hand; this changes nothing. Pin the "
                      "VM host image there yourself (deploy/firecracker/README.md, section 4).")
    return text.rstrip("\n") + "\n" + section(vmm_id)


def runtime_image(text):
    """gateway.toml's [runtime] image, where deploy/install.sh names the runtime image; "" when it names none."""
    table = re.search(r"^\[runtime\][ \t]*$(.*?)(?=^\[|\Z)", text, re.M | re.S)
    found = table and re.search(r'^image[ \t]*=[ \t]*"([^"]+)"[ \t]*$', table[1], re.M)
    return found[1] if found else ""


def checkout_version(system):
    try:
        tag = system.run(["git", "describe", "--tags", "--exact-match"], capture=True, timeout=30).strip()
    except subprocess.CalledProcessError:
        return ""
    return tag[1:] if tag.startswith("v") else tag


class MicroVMs:
    def __init__(self, args, io, system, repository):
        self.args, self.io, self.system, self.repository = args, io, system, Path(repository)
        self.install_dir = Path(args.install_dir or install.default_install_dir()).expanduser().absolute()
        self.compose_env = self.install_dir / "compose.env"
        self.gateway_toml = self.install_dir / "gateway.toml"
        self.env = {}

    def step(self, name, args, timeout, *, pull=False):
        """Runs one step's command; a pull (`pull`) is tried once more when the registry timed out (REL-U-018)."""
        try:
            if pull:
                return shell.run_pull(self.system, self.io, args, env=install.commands_environment(), capture=True,
                                      timeout=timeout)
            return self.system.run(args, env=install.commands_environment(), capture=True, timeout=timeout)
        except subprocess.CalledProcessError as error:
            report = text_io.StringIO()
            shell.command_failure(args, self.env, error, file=report)
            raise StepFailed(name + " failed.\n" + report.getvalue().rstrip()) from None

    def compose(self, *more):
        return ["docker", "compose", "--env-file", str(self.compose_env), "-f", "deploy/compose/docker.yml", *more]

    def installation(self):
        if not (self.compose_env.is_file() and self.gateway_toml.is_file()):
            raise Refused("No installation in {}: install it with deploy/install.sh first, or name it with "
                          "--install-dir.".format(self.install_dir))
        self.env = dict(line.partition("=")[::2] for line in self.compose_env.read_text().splitlines() if "=" in line)
        for name in ("TQA_GATEWAY_IMAGE", "TQA_HTTP_PORT"):
            if not self.env.get(name):
                raise Refused("{} names no {}: it wasn't made by deploy/install.sh, so add microVMs by hand "
                              "(deploy/firecracker/README.md).".format(self.compose_env, name))
        # The installer names the runtime image in gateway.toml's [runtime] table, not in compose.env.
        self.env["TQA_RUNTIME_IMAGE"] = runtime_image(self.gateway_toml.read_text())
        if not self.env["TQA_RUNTIME_IMAGE"]:
            raise Refused("{} names no runtime image ([runtime] image): it wasn't made by deploy/install.sh, so add "
                          "microVMs by hand (deploy/firecracker/README.md).".format(self.gateway_toml))
        storage = Path(self.env.get("TQA_STORAGE_ROOT") or self.install_dir / "storage")
        if not storage.is_dir():
            raise Refused("The installation's storage folder {} is missing.".format(storage))
        return storage

    def version(self):
        version = (self.args.version or checkout_version(self.system)).removeprefix("v")
        if not VERSION.match(version):
            raise Refused("Name the release, for example: deploy/microvms.sh 18.3.1 (this checkout is on no release "
                          "tag).")
        return version

    def host(self):
        """amd64, and KVM granted to the VM hosts' user: the one root step, said in full when it is missing."""
        arch = self.step("Asking Docker for its architecture", ["docker", "version", "--format",
                                                                 "{{.Server.Arch}}"], 60).strip()
        if arch != "amd64":
            raise Refused("MicroVMs (Firecracker) run on amd64 (x86-64) computers only, and this Docker is {}: tasks "
                          "run in Docker containers here.".format(arch or "unknown"))
        # The check's own lines (one per item, with its remedy) are kept whatever its exit, and said when it fails.
        found = self.step("Checking this computer for microVMs", [
            "sh", "-c", 'deploy/firecracker/host-setup.sh --check 2>&1; echo "exit=$?"'], 120)
        if not found.rstrip().endswith("exit=0"):
            found = found.rstrip().rsplit("\n", 1)[0] if "\n" in found.rstrip() else ""
            raise Refused("This computer isn't ready for microVMs yet:\n{}\nThe one step that needs root: sudo "
                          "deploy/firecracker/host-setup.sh --apply --user {}\nThen run deploy/microvms.sh again."
                          .format(found.strip(), self.system.account(self.system.uid()) or "$USER"))

    def pull(self, version):
        """The release's VM host image by digest, tagged tqa-vmm:local; its ID is what [firecracker] pins."""
        registry = os.environ.get("TQA_IMAGE_REGISTRY", "ghcr.io/tensorquay")
        repository = "{}/tensorquay-agent-vmm".format(registry)
        self.step("Pulling the VM host image", ["docker", "pull", "--quiet", "{}:{}".format(repository, version)],
                  3600, pull=True)
        digests = self.step("Reading the VM host image's digest", [
            "docker", "image", "inspect", "--format", "{{range .RepoDigests}}{{println .}}{{end}}",
            "{}:{}".format(repository, version)], 60).split()
        pinned = next((line for line in digests if line.startswith(repository + "@sha256:")), None)
        if pinned is None:
            raise StepFailed("{}:{} has no digest from {}; nothing was changed.".format(repository, version, registry))
        self.step("Tagging the VM host image", ["docker", "tag", pinned, "tqa-vmm:local"], 60)
        return self.step("Reading the VM host image's ID", ["docker", "image", "inspect", "--format", "{{.Id}}",
                                                             pinned], 60).strip()

    def kernel(self, storage, scratch):
        """Built from this checkout's pinned source into `scratch`, then copied into the storage root as the gateway's
        user (uid 1000 in its container owns that folder, mode 700) with no network."""
        built = Path(scratch) / "kernel"
        self.io.say("Building the guest kernel on this computer (it compiles from source: several minutes)…")
        self.step("Building the guest kernel", [
            "docker", "build", "-f", "images/rootfs/kernel/Dockerfile", "--target", "kernel", "--output",
            "type=local,dest={}".format(built), "images/rootfs/kernel"], KERNEL_SECONDS)
        missing = [name for name in KERNEL_FILES if not (built / name).is_file()]
        if missing:
            raise StepFailed("The kernel build made no {}; nothing was changed.".format(", ".join(missing)))
        # Made under this command's umask (077); the copy runs as the gateway's container user, another uid here.
        built.chmod(0o755)
        for name in KERNEL_FILES:
            (built / name).chmod(0o644)
        self.step("Copying the guest kernel into the storage folder", [
            "docker", "run", "--rm", "--network", "none", "--user", "1000:1000", "--entrypoint", "sh",
            "--mount", "type=bind,source={},target=/storage".format(storage),
            "--mount", "type=bind,source={},target=/kernel,readonly".format(built), self.env["TQA_RUNTIME_IMAGE"],
            "-c", "mkdir -p /storage/kernel && cp /kernel/vmlinux /kernel/manifest.json /storage/kernel/"], 300)

    def configure(self, vmm_id):
        """The section written and checked by the gateway itself; the old file comes back when the check fails."""
        before = self.gateway_toml.read_text()
        after = with_section(before, vmm_id)
        if after == before:
            return False
        self.gateway_toml.write_text(after)
        try:
            self.step("Checking gateway.toml", [
                "docker", "run", "--rm", "--network", "none", "--mount",
                "type=bind,source={},target=/etc/tqa/gateway.toml,readonly".format(self.gateway_toml),
                self.env["TQA_GATEWAY_IMAGE"], "check", "/etc/tqa/gateway.toml"], 120)
        except (StepFailed, KeyboardInterrupt):
            self.gateway_toml.write_text(before)
            raise
        return True

    def restart(self):
        self.io.say("Restarting the gateway with microVMs beside Docker…")
        started = time.monotonic()
        try:
            self.step("Restarting the gateway", self.compose("up", "-d", "--no-build", "--force-recreate", "--wait",
                                                             "gateway"), 900)
        except StepFailed as failed:
            said = install.gateway_says(self.system, self.compose, time.monotonic() - started, self.env)
            raise StepFailed(str(failed) + said) from None
        base = "http://127.0.0.1:{}".format(self.env["TQA_HTTP_PORT"])
        waited = 0
        while True:
            try:
                status, _ = self.system.http("GET", base + "/readyz", timeout=5)
            except OSError:
                status = None
            if status == 200:
                break
            if waited >= install.READY_SECONDS:
                raise StepFailed("The gateway didn't answer ready within 3 minutes after the restart.")
            self.system.sleep(2)
            waited += 2
        log = self.step("Reading the gateway's log", self.compose("logs", "--since", "10m", "gateway"), 120)
        lines = [line for line in log.splitlines() if READY_LINE in line or UNREADY_LINE in line]
        if not lines or UNREADY_LINE in lines[-1]:
            # The gateway logs JSON ("reason":"kernel"); a plain-text format writes reason=kernel.
            reason = re.search(r'reason"?\s*[:=]\s*"?([A-Za-z0-9_.-]+)', lines[-1]) if lines else None
            raise StepFailed("The gateway runs, Docker's tasks as before, but microVMs aren't ready ({}). Settings › "
                             "Environments › Where tasks run says what to do.".format(
                                 reason.group(1) if reason else "its log says nothing yet"))

    def run(self):
        storage = self.installation()
        # A section written by hand is said before minutes of pulling and building, not after.
        with_section(self.gateway_toml.read_text(), "sha256:" + "0" * 64)
        version = self.version()
        self.host()
        self.io.say(LICENCES)
        if self.args.dry_run:
            self.io.say("Would pull tensorquay-agent-vmm:{} and tag it tqa-vmm:local, build the guest kernel here and "
                        "copy it into {}, add [firecracker] to {} and restart the gateway.".format(
                            version, storage / "kernel", self.gateway_toml))
            return 0
        vmm_id = self.pull(version)
        with tempfile.TemporaryDirectory(prefix="tqa-kernel-") as scratch:
            self.kernel(storage, scratch)
        self.configure(vmm_id)
        self.restart()
        self.io.say("MicroVMs run beside Docker. New tasks still run in Docker containers until you choose microVMs in "
                    "Settings › Environments › Where tasks run, which first builds each environment for them.")
        return 0


def main(argv=None, io=None, system=None, repository=None):
    args = parse(sys.argv[1:] if argv is None else argv)
    repository = Path(repository or install.REPOSITORY)
    io = io or install.TerminalIO()
    try:
        return MicroVMs(args, io, system or install.HostSystem(repository), repository).run()
    except Refused as refused:
        io.say(str(refused))
        return 2
    except StepFailed as failed:
        for line in str(failed).splitlines():
            io.say(line)
        return 3
    except KeyboardInterrupt:
        io.say("\nStopped. To go on, run the same command again: it repeats what was done, finishes it and brings the "
               "gateway back if it was just restarting.")
        return 130


if __name__ == "__main__":
    os.umask(0o077)
    sys.exit(main())
