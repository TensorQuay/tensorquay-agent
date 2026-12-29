"""WEB-E2E-321 to 327: files from the person's side on the real stack: thirty-two files at once with one at the limit,
pictures and a sound to models that take them and one that doesn't, the upload space full and free again, a download of
300 MB, an open preview over a restart of the installation, and a PDF asked for and opened. The scripted model is
fixtures/attachments.json; it quotes what its request carried. The restart is demo_tasks' `Hands`."""

import json
from pathlib import Path
import re
import tempfile

import compose
import demo_tasks

FIXTURES = Path(__file__).resolve().parent / "fixtures"
MIB = 1024 * 1024
# Room for one upload at the limit and thirty-one small ones, not for two large ones.
UPLOADS = 30 * MIB
DOWNLOAD = 400 * MIB
QUOTA = 1024 * MIB
# Routes to the same scripted model, by what each takes, with their names in the picker.
SENSES = {"sees": ("Model that sees", "vision=true\n"), "hears": ("Model that hears", "hearing=true\n")}

_hands = None


def configure(directory, env):
    """A small upload space, downloads up to 400 MiB, and one route that sees and one that hears."""
    compose.ownership(directory, env)
    config = directory / "gateway.toml"
    text = config.read_text()
    if re.search(r"(?m)^\[files\]", text):
        raise ValueError("The stack's gateway.toml has a [files] table already")
    if "[workspaces]" in text:  # the microVM installation's own, with its quota
        text, changed = re.subn(r"(?m)^quota_bytes\s*=.*$", "quota_bytes={}".format(QUOTA), text)
        if changed != 1:
            raise ValueError("Expected one workspace quota in the installation, found {}".format(changed))
    compose.write(config, text + "\n[files]\nuploads_bytes={}\ndownload_bytes={}\n".format(UPLOADS, DOWNLOAD))
    models = directory / "models.toml"
    local = models.read_text()
    if local.count("name='local'") != 1:
        raise ValueError("The stack's models file has no single local route to copy")
    routes = [local] + [local.replace("name='local'", "name='{}'\ndisplay_name='{}'".format(name, display)) + sense
                        for name, (display, sense) in SENSES.items()]
    compose.write(models, "\n".join(routes))
    compose.ownership(directory, env, "1000:1000")


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/attachments.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "attachments.json").resolve()), "Unexpected scenario source"


def start(configuration, env):
    """Restarts the installation when the spec asks (`TQA_TASKS_MARKERS`)."""
    global _hands
    markers = Path(tempfile.mkdtemp(prefix="tqa-attachments-")) / "markers"
    env["TQA_TASKS_MARKERS"] = str(markers)
    _hands = demo_tasks.Hands(markers, configuration, env).start()


def verify_result(_env):
    """No request of the spec's failed."""
    hands = _hands.finish()
    assert hands.failed is None, "The restart failed: {}".format(hands.failed)
    print("Attachments: sent, seen, heard, refused, downloaded and previewed; {} restarts".format(hands.restarts),
          flush=True)
