"""WEB-E2E-303 to 309: two people on one installation, on the real stack: a post that wakes a real agent, a file on a
post, work on a colleague's workspace, a share taken back and a person disabled while their agent works and a watcher
runs, a password changed, and the Usage page's number. The scripted model is fixtures/people.json.

An agent names its channel by id, which exists only once the page made the channel: the spec asks, and `Channels` writes
the id into the scenario's copy and restarts the scripted model."""

import json
import os
from pathlib import Path
import shutil
import tempfile
import threading
import time
import uuid

import compose
from demo_task_page_recovery import scale

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
WANTED, READY, FAILED = "channel-wanted", "channel-ready", "channel-failed"
# The channels the scenario names, each once per story.
NAMES = ("answers", "files")
# How long after the owner's or administrator's click an agent's command may still write: the documents say "within a few
# seconds", the server's own test 5 s (GW-I-461); the rest is the click's way and the clock's whole seconds.
STOP_SECONDS = 10

_channels = None


def configure(directory, env):
    """The scenario's copy, readable to the scripted model's own user."""
    folder = Path(tempfile.mkdtemp(prefix="tqa-people-"))
    folder.chmod(0o755)
    copy = folder / "people.json"
    shutil.copyfile(FIXTURES / "people.json", copy)
    copy.chmod(0o644)
    env["TQA_PEOPLE_SCENARIO"] = str(copy)


def verify_overlay(env, configuration):
    """The scripted model may read only the scenario's copy, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/people.json", "Unexpected scenario target"
    assert mount.get("source") == env["TQA_PEOPLE_SCENARIO"], "Unexpected scenario source"


class Channels:
    """Completes the scenario each time the spec writes `channel-wanted` ({"name", "id"}), then writes `channel-ready`."""

    def __init__(self, markers, configuration, env):
        self.markers = Path(markers)
        self.configuration = configuration
        self.env = env
        self.stop = threading.Event()
        self.named = []
        self.outcome = None
        self.thread = threading.Thread(target=self.run, name="people-channels", daemon=True)

    def start(self):
        self.markers.mkdir(mode=0o700, exist_ok=True)
        self.thread.start()
        return self

    def run(self):
        deadline = time.monotonic() + 1800 * scale(self.env)
        wanted = self.markers / WANTED
        while not self.stop.wait(0.2) and time.monotonic() < deadline:
            if not wanted.exists():
                continue
            try:
                asked = json.loads(wanted.read_text())
                self.name(asked["name"], str(uuid.UUID(asked["id"])))
                wanted.unlink()
                self.mark(READY, asked["name"])
            except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
                self.outcome = "a channel could not be named: {}".format(compose.redact(str(error), self.env))
                self.mark(FAILED, self.outcome)
                return

    def name(self, name, identity):
        if name not in NAMES:
            raise ValueError("the scenario has no channel {!r}".format(name))
        scenario = Path(self.env["TQA_PEOPLE_SCENARIO"])
        text, placeholder = scenario.read_text(), "CHANNEL_OF_" + name
        if placeholder not in text:
            raise ValueError("the channel {!r} was named already".format(name))
        # In place: the container's mount follows this file, not its name.
        scenario.write_text(text.replace(placeholder, identity))
        compose.command(self.configuration + ["restart", "fake-model"], self.env, timeout=120)
        compose.command(self.configuration + ["up", "-d", "--no-build", "--no-recreate", "--wait", "--wait-timeout",
                                              "60", "fake-model"], self.env, timeout=120)
        self.named.append(name)

    def mark(self, name, text):
        """Whole or not at all: the spec waits for the file to exist and then reads it."""
        partial = self.markers / (name + ".partial")
        partial.write_text(text)
        os.replace(partial, self.markers / name)

    def finish(self):
        self.stop.set()
        self.thread.join(timeout=10)
        return self


def start(configuration, env):
    """Starts `Channels` and tells the browser run where its markers are (`TQA_PEOPLE_MARKERS`)."""
    global _channels
    markers = Path(tempfile.mkdtemp(prefix="tqa-people-markers-")) / "markers"
    env["TQA_PEOPLE_MARKERS"] = str(markers)
    _channels = Channels(markers, configuration, env).start()


# What the tools gave one task's agent, as the gateway stored it.
RESULTS = """
SELECT coalesce(string_agg(frame->'event'->>'content', E'\\n' ORDER BY seq), '') FROM events
WHERE conversation_id = '{task}' AND frame->'event'->>'type' = 'tool.result'
"""


def record(configuration, env):
    """Reads what the agent that got a post's file and the colleague's agent were given, while the stack is up."""
    kept = json.loads(Path(env["TQA_STACK_RESULT"]).read_text())
    given = {name: compose.command(
        configuration + ["exec", "-T", "postgres", "psql", "-v", "ON_ERROR_STOP=1", "-At", "-U", "tqa", "-d", "gateway",
                         "-c", RESULTS.format(task=str(uuid.UUID(kept[name]["task"])))], env, capture=True).stdout
        for name in ("file", "handbook")}
    env["TQA_PEOPLE_GIVEN"] = json.dumps(given)


def verify_beats(root, name, story):
    """Both writers wrote until the click, and neither did from `STOP_SECONDS` after it on, although the spec stayed
    longer than that before it ended."""
    workspace = root / "workspaces" / str(uuid.UUID(story["workspace"]))
    assert workspace.is_dir() and not workspace.is_symlink(), "Missing workspace"
    assert story["left"] - story["cut"] > STOP_SECONDS + 5, "{}: the spec left too early to judge".format(name)
    for writer in ("run", "watcher"):
        beats = workspace / (writer + "-beats.txt")
        assert beats.is_file() and not beats.is_symlink(), "{}: the {} wrote nothing".format(name, writer)
        times = [int(line) for line in beats.read_text().split()]
        assert any(story["cut"] - 5 <= at <= story["cut"] for at in times), (
            "{}: the {} was not writing when it was cut".format(name, writer))
        late = times[-1] - story["cut"]
        assert late <= STOP_SECONDS, "{}: the {} still wrote {:.0f} s after it was cut".format(name, writer, late)


def verify_result(env):
    kept, given = json.loads(Path(env["TQA_STACK_RESULT"]).read_text()), json.loads(env["TQA_PEOPLE_GIVEN"])
    assert kept["file"]["line"] in given["file"], "The woken agent did not read the posted file"
    assert "The shop opens at nine." in given["handbook"], "The colleague's agent did not read the shared file"
    root = Path(env["TQA_STORAGE_ROOT"]).resolve()
    for name in ("share", "disabled"):
        verify_beats(root, name, kept[name])
    channels = _channels.finish()
    assert channels.outcome is None and sorted(channels.named) == sorted(NAMES), "Channels named: {}: {}".format(
        channels.named, channels.outcome)
    print("People: a post woke an agent that answered, one read the file of a post, a colleague's agent read the shared "
          "file; a run and a watcher stopped writing when the share was taken back and when the person was disabled",
          flush=True)
