"""WEB-E2E-392: one installation whose tasks run in Docker and in microVMs, as an administrator sets it up on Settings (ADR-0006,
amended 29 Nov 2026), with a Desktop on offer, which runs only in Docker. The page's story is about a task whose files are in a
microVM. Reported on 29 Dec 2026 from an installation in use; no suite with a browser had both engines."""

import json
from pathlib import Path

import compose
from demo_previews import firecracker_stack

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
NEEDED = ("TQA_VMM_IMAGE", "TQA_FC_KERNEL_DIR", "TQA_DESKTOP_TEST_IMAGE")


def configure(directory, env, runtime):
    """MicroVMs beside Docker, which stays the default: the spec chooses them for its task, as a person does."""
    missing = [name for name in NEEDED if not env.get(name)]
    if missing:
        raise ValueError("The both-engines suite needs " + ", ".join(missing))
    microvm = firecracker_stack()
    vmm_image = microvm.image_id(env["TQA_VMM_IMAGE"], env)
    microvm.vm_host_under_test(env, vmm_image)
    compose.ownership(directory, env)
    config = Path(directory) / "gateway.toml"
    text = config.read_text()
    if "desktop = " not in text.split("[runtime.builtin_images]", 1)[-1]:
        raise ValueError("The gateway's file pins no Desktop image")
    compose.write(config, microvm.beside_config(text, vmm_image))
    # The file system of Minimal, from the cache if it is there; the gateway builds the others.
    microvm.artefacts(Path(directory) / "storage", env, runtime, vmm_image)
    compose.ownership(directory, env, "1000:1000")


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert [(mount["type"], mount["target"], mount.get("read_only")) for mount in mounts] == [
        ("bind", "/scenarios/both-engines.json", True)], "Unexpected model fixture mounts"


def verify_result(env):
    """The spec's own words of where its task ran: in Docker the story would prove nothing."""
    result = json.loads(Path(env["TQA_STACK_RESULT"]).read_text())
    assert result == {"ran": ["firecracker"]}, "Unexpected result: {}".format(result)
    print("Both engines: a task in a microVM kept its environment when a Desktop was chosen, and went on", flush=True)
