"""WEB-E2E-316 to 320: a task from the person's side on the real stack: a loud command stopped with its children, the
model and the environment changed in a running conversation, the whole installation restarted under a half-written text,
a task and a workspace deleted after real runs, and three people waiting for one place. The scripted model is
fixtures/tasks.json. What the browser can't do, `Hands` does on the spec's request: it stops and starts the
installation's services together, and looks for a task's or workspace's traces on the disk and in the engine."""

import json
import os
from pathlib import Path
import tempfile
import threading
import time

import compose
from demo_task_page_recovery import TASK, scale

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
SECOND_ROUTE = "second"
SECOND_DISPLAY_NAME = "Second model"
SERVICES = ["gateway", "web", "postgres"]
# Where a task or a workspace leaves something under the storage root, one entry each, named by its id.
PLACES = ("workspaces", "runtime-state", "sandboxes", "blobs", "handed", "screens", "changes")

_hands = None


def configure(directory, env):
    """A second route to the scripted model, which answers with that model's own words, and an environment to move
    to."""
    if env.get("TQA_STACK_BACKEND") != "firecracker" and not env.get("TQA_DESKTOP_TEST_IMAGE"):
        raise ValueError("The tasks suite needs TQA_DESKTOP_TEST_IMAGE: WEB-E2E-317 moves a task to Desktop")
    compose.ownership(directory, env)
    models = directory / "models.toml"
    text = models.read_text()
    for wanted in ("name='local'", "model='fixture'"):
        if text.count(wanted) != 1:
            raise ValueError("The stack's models file has no single " + wanted)
    second = text.replace("name='local'", "name='{}'\ndisplay_name='{}'".format(SECOND_ROUTE, SECOND_DISPLAY_NAME))
    compose.write(models, text + "\n" + second.replace("model='fixture'", "model='second'"))
    compose.ownership(directory, env, "1000:1000")


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/tasks.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "tasks.json").resolve()), "Unexpected scenario source"


class Hands:
    """Answers the spec's requests, one at a time: `ask` holds {"do": "restart"} or {"do": "look", "id": ...}; the
    answer is `answer`, {"ok": ...} or {"failed": why}."""

    def __init__(self, markers, configuration, env):
        self.markers = Path(markers)
        self.configuration = configuration
        self.env = env
        self.stop = threading.Event()
        self.restarts = 0
        self.failed = None
        self.thread = threading.Thread(target=self.run, name="tasks-hands", daemon=True)

    def start(self):
        self.markers.mkdir(mode=0o700, exist_ok=True)
        self.thread.start()
        return self

    def run(self):
        deadline = time.monotonic() + 1800 * scale(self.env)
        ask = self.markers / "ask"
        while not self.stop.wait(0.2) and time.monotonic() < deadline:
            if not ask.exists():
                continue
            try:
                wanted = json.loads(ask.read_text())
                answer = {"ok": self.can()[wanted["do"]](wanted)}
            except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
                self.failed = compose.redact("{}: {}".format(type(error).__name__, error), self.env)
                answer = {"failed": self.failed}
            ask.unlink(missing_ok=True)
            partial = self.markers / "answer.partial"
            partial.write_text(json.dumps(answer))
            os.replace(partial, self.markers / "answer")

    def can(self):
        return {"restart": self.restart, "look": self.look}

    def restart(self, _):
        """All down at once, then all up, as when the computer restarts or the installation is upgraded."""
        compose.command(self.configuration + ["stop"] + SERVICES, self.env, timeout=120)
        compose.command(self.configuration + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "120"] + SERVICES,
                        self.env, timeout=180)
        self.restarts += 1
        return self.restarts

    def look(self, wanted):
        """What still bears this id: entries under the storage root, and containers of the task, stopped ones too. The
        storage is the containers' user's, so a container reads its names."""
        identity = wanted["id"]
        if not TASK.fullmatch(identity):
            raise ValueError("not an id: {!r}".format(str(identity)[:80]))
        listed = compose.command(["docker", "run", "--rm", "--network", "none", "--mount",
                                  "type=bind,source={},target=/storage,readonly".format(self.env["TQA_STORAGE_ROOT"]),
                                  compose.TOYBOX, "find", "/storage", "-maxdepth", "2", "-name", "*" + identity + "*"],
                                 self.env, capture=True).stdout.split()
        paths = [str(Path(path).relative_to("/storage")) for path in listed]
        strange = [path for path in paths if path.split("/")[0] not in PLACES]
        if strange:
            raise RuntimeError("the id is in a place this suite doesn't know: {}".format(strange))
        boxes = compose.command(["docker", "ps", "-aq",
                                 "--filter", "label=tqa.instance=" + self.env["TQA_SANDBOX_NETWORK"],
                                 "--filter", "label=tqa.conversation=" + identity],
                                self.env, capture=True).stdout.split()
        return {"paths": sorted(paths), "containers": len(boxes)}

    def finish(self):
        self.stop.set()
        self.thread.join(timeout=30)
        return self


def start(configuration, env):
    """Starts `Hands` and tells the browser run where its markers are (`TQA_TASKS_MARKERS`)."""
    global _hands
    markers = Path(tempfile.mkdtemp(prefix="tqa-tasks-")) / "markers"
    env["TQA_TASKS_MARKERS"] = str(markers)
    _hands = Hands(markers, configuration, env).start()


def verify_result(_env):
    """The installation was restarted once, and no request of the spec's failed."""
    hands = _hands.finish()
    assert hands.failed is None and hands.restarts == 1, "Expected one restart, made {}: {}".format(
        hands.restarts, hands.failed)
    print("Tasks: stopped, moved, deleted and in line; the installation restarted once under an open task", flush=True)
