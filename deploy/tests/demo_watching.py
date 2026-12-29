"""WEB-E2E-336 to 339: watchers as a person meets them on the page, on the real stack: reports that wait and are dropped,
Stop watchers pressed in two windows at once, a watcher that prints without end, and one whose key lives in a file and
outlasts its environment. The scripted model is fixtures/watching.json."""

import json
from pathlib import Path
import tempfile

import compose
from demo_everyday import FiveStops

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
# Few enough that a watcher without end meets it within the test, more than any other story needs.
WAKES_PER_HOUR = 6

_killer = None


def configure(directory, env):
    """The most an hour's watchers may wake a task, as an administrator sets it."""
    compose.ownership(directory, env)
    config = directory / "gateway.toml"
    text = config.read_text()
    if text.count("[tasks]\n") != 1:
        raise ValueError("Expected one [tasks] table in the installation")
    compose.write(config, text.replace("[tasks]\n", "[tasks]\nwatcher_wakes_per_hour={}\n".format(WAKES_PER_HOUR)))
    compose.ownership(directory, env, "1000:1000")
    env["TQA_WATCHING_WAKES"] = str(WAKES_PER_HOUR)


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/watching.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "watching.json").resolve()), "Unexpected scenario source"


def start(env):
    """Ends the environment of WEB-E2E-339's task when the spec asks for it (`TQA_WATCHING_MARKERS`)."""
    global _killer
    markers = Path(tempfile.mkdtemp(prefix="tqa-watching-")) / "markers"
    env["TQA_WATCHING_MARKERS"] = str(markers)
    _killer = FiveStops(markers, env).start()


def verify_result(env):
    killer = _killer.finish()
    assert killer.outcome is None and killer.kills == 1, "Expected one stop, made {}: {}".format(killer.kills, killer.outcome)
    print("Watching: reports waited, went and were dropped; two windows stopped one watcher, whose command is dead; one "
          "without end was bounded; one signed in again after its environment was lost", flush=True)
