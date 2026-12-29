"""WEB-E2E-365 to 368: a whole task by touch alone and by keyboard alone, the marks in the task list, and a page whose
model or server says nothing, on the real stack. The scripted model is fixtures/hands.json. The browser can't make the
server hang, so `Freezer` does it on the spec's request: the gateway's container is paused, so it takes connections and
answers none, as a server that has no memory or disk left."""

import json
import os
from pathlib import Path
import tempfile
import threading
import time

import compose
from demo_task_page_recovery import scale

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
ASKED, DONE, FAILED = ("pause", "unpause"), "frozen-", "freeze-failed"

_freezer = None


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/hands.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "hands.json").resolve()), "Unexpected scenario source"


class Freezer:
    """Pauses and unpauses the gateway when the spec writes `pause` or `unpause`; `frozen-<word>` is the answer."""

    def __init__(self, markers, configuration, env):
        self.markers, self.configuration, self.env = Path(markers), configuration, env
        self.stop, self.done, self.outcome = threading.Event(), [], None
        self.thread = threading.Thread(target=self.run, name="hands-freezer", daemon=True)

    def start(self):
        self.markers.mkdir(mode=0o700, exist_ok=True)
        self.thread.start()
        return self

    def run(self):
        deadline = time.monotonic() + 1800 * scale(self.env)
        while not self.stop.wait(0.2) and time.monotonic() < deadline:
            for word in ASKED:
                if not (self.markers / word).exists():
                    continue
                try:
                    compose.command(self.configuration + [word, "gateway"], self.env, timeout=60)
                    (self.markers / word).unlink()
                    self.done.append(word)
                    self.mark(DONE + word, "ok")
                except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
                    self.outcome = "{} failed: {}".format(word, compose.redact(str(error), self.env))
                    self.mark(FAILED, self.outcome)
                    return

    def mark(self, name, text):
        """Whole or not at all: the spec waits for the file to exist and then reads it."""
        partial = self.markers / (name + ".partial")
        partial.write_text(text)
        os.replace(partial, self.markers / name)

    def finish(self):
        self.stop.set()
        self.thread.join(timeout=90)
        # A gateway left paused could not be stopped in its order.
        if self.done.count("pause") > self.done.count("unpause"):
            compose.command(self.configuration + ["unpause", "gateway"], self.env, timeout=60)
        return self


def start(configuration, env):
    global _freezer
    markers = Path(tempfile.mkdtemp(prefix="tqa-hands-")) / "markers"
    env["TQA_HANDS_MARKERS"] = str(markers)
    _freezer = Freezer(markers, configuration, env).start()


def stop():
    """Before the stack is taken down, whatever happened."""
    if _freezer is not None:
        _freezer.finish()


def verify_result(env):
    assert _freezer.outcome is None and _freezer.done == list(ASKED), "The gateway was frozen so: {}: {}".format(
        _freezer.done, _freezer.outcome)
    print("Hands: a task by touch alone and one by keyboard alone, from signing in to the file; the list's marks came and "
          "went by themselves; a silent model and a server that hung were said and over by themselves", flush=True)
