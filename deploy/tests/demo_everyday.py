"""WEB-E2E-293 to 301 and 376: everyday life with a task, and what goes wrong then, on the real stack: messages that wait, a run
that fails, a message taken back, a page left at once, several files on New task, a password changed elsewhere, an
environment that stops five times or right after its start, a full workspace and a model that is down. The scripted model is
fixtures/everyday.json. The browser can't make an environment stop, so `FiveStops` does it on the spec's request."""

import json
from pathlib import Path
import re
import tempfile
import time
import uuid

import compose
from demo_task_page_recovery import FAILED, KILLED, Killer, TASK, WANTED, scale

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"
# Room for a 24 MiB upload, and little enough that one command fills it. In Docker a run may go 256 MiB past it (the
# margin's floor, crates/tqa-gateway/src/config/workspaces.rs); a microVM's disk is made this large.
QUOTA = 64 * 1024 * 1024
# A route whose server isn't there (nothing listens on that port of the scripted model's container), with the working
# route behind it, as an administrator sets up a second model.
DOWN_ROUTE = "first"
DOWN_DISPLAY_NAME = "First model"
STOPS = 5
# What the spec writes behind the task's id to have the replacement ended too, as it starts (WEB-E2E-376).
REPLACEMENT = "replacement"

_stops = None


def configure(directory, env):
    """A small workspace quota, measured every 5 s, and the route that is down."""
    compose.ownership(directory, env)
    config = directory / "gateway.toml"
    text = config.read_text()
    if "[workspaces]" in text:  # the microVM installation's own, with its quota
        text, changed = re.subn(r"(?m)^quota_bytes\s*=.*$", "quota_bytes={}\ncheck_seconds=5".format(QUOTA), text)
        if changed != 1:
            raise ValueError("Expected one workspace quota in the installation, found {}".format(changed))
    else:
        text += "\n[workspaces]\nquota_bytes={}\ncheck_seconds=5\n".format(QUOTA)
    compose.write(config, text)
    models = directory / "models.toml"
    text = models.read_text()
    compose.write(models, text + "\n" + down_route(text))
    compose.ownership(directory, env, "1000:1000")


def down_route(local):
    """The local route once more, under its own name, at an address where nothing listens, falling back to local."""
    for wanted in ("name='local'", "base_url='http://fake-model:8080/v1'"):
        if local.count(wanted) != 1:
            raise ValueError("The stack's models file has no single " + wanted)
    return (local.replace("name='local'", "name='{}'\ndisplay_name='{}'".format(DOWN_ROUTE, DOWN_DISPLAY_NAME))
            .replace("http://fake-model:8080/v1", "http://fake-model:9/v1") + "fallbacks=['local']\n")


def verify_overlay(env, configuration):
    """The scripted model may read only the declared scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/everyday.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "everyday.json").resolve()), "Unexpected scenario source"


class FiveStops(Killer):
    """Ends the named task's own environment each time the spec writes `kill-wanted`. The gateway replaces the first
    four; whether it does, and that it leaves the fifth alone, is the spec's to see on the page. Where the spec asks for
    it, the replacement is ended as well, at once: before the gateway has seen that it is ready."""

    # The requests that ended the replacement too.
    quick = 0

    def run(self):
        deadline = time.monotonic() + 1800 * scale(self.env)
        wanted = self.markers / WANTED
        while not self.stop.wait(0.2) and time.monotonic() < deadline:
            if not wanted.exists():
                continue
            try:
                task, _, also = wanted.read_text().strip().partition(" ")
                if not TASK.fullmatch(task) or also not in ("", REPLACEMENT):
                    raise ValueError("not a task id: {!r}".format(task[:80]))
                running = self.sandboxes(task)
                if len(running) != 1:
                    raise RuntimeError("expected one running environment for the task, found {}".format(len(running)))
                compose.command(["docker", "kill", running[0]], self.env)
                if also:
                    compose.command(["docker", "kill", self.replacement(task, running[0])], self.env)
                    self.quick += 1
                wanted.unlink()
                self.kills += 1
                self.mark(KILLED, running[0])
            except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
                self.outcome = "the stop failed: {}".format(compose.redact(str(error), self.env))
                self.mark(FAILED, self.outcome)
                return

    def replacement(self, task, ended):
        """The environment that comes after `ended`, as soon as it runs: no wait between the looks."""
        limit = time.monotonic() + self.replacement_seconds * scale(self.env)
        while time.monotonic() < limit and not self.stop.is_set():
            after = [one for one in self.sandboxes(task) if one != ended]
            if after:
                return after[0]
        raise RuntimeError("no replacement within {} s".format(self.replacement_seconds))


def start(env):
    """Starts `FiveStops` and tells the browser run where its markers are (`TQA_EVERYDAY_MARKERS`)."""
    global _stops
    markers = Path(tempfile.mkdtemp(prefix="tqa-everyday-")) / "markers"
    env["TQA_EVERYDAY_MARKERS"] = str(markers)
    _stops = FiveStops(markers, env).start()


# Each run of a task, by its id: how often it started (a run that goes on in a new environment keeps its id) and how it
# ended.
RUNS = """
SELECT coalesce(json_agg(json_build_object('run', run, 'ends', ends) ORDER BY first), '[]') FROM (
  SELECT frame->>'run_id' AS run, min(seq) AS first,
         array_remove(array_agg(CASE WHEN frame->'event'->>'type' IN ('run.completed', 'run.cancelled', 'run.failed')
                                     THEN frame->'event'->>'type' END ORDER BY seq), NULL) AS ends
  FROM events WHERE conversation_id = '{task}' AND frame->>'run_id' IS NOT NULL GROUP BY 1) runs
"""
# What the gateway must have stored for the tasks the spec names: each run's one end, in order.
EXPECTED = {
    "waiting": [["run.completed"], ["run.completed"]],
    "failed": [["run.failed"], ["run.completed"]],
    "stops": [["run.completed"], ["run.completed"]],
    "quick": [["run.completed"]],
}


def record(configuration, env):
    """Reads the named tasks' runs from the gateway's own record, while the stack is up."""
    tasks = json.loads(Path(env["TQA_STACK_RESULT"]).read_text())
    runs = {name: json.loads(compose.command(
        configuration + ["exec", "-T", "postgres", "psql", "-v", "ON_ERROR_STOP=1", "-At", "-U", "tqa", "-d", "gateway",
                         "-c", RUNS.format(task=str(uuid.UUID(tasks[name])))], env, capture=True).stdout)
        for name in EXPECTED}
    env["TQA_EVERYDAY_RUNS"] = json.dumps(runs)


def verify_result(env):
    """Two messages that waited went as one run; the failed run stayed failed and the message sent again was a run of its
    own; the runs whose environment stopped five times, or twice at once, ended once, under the id they began with."""
    runs = json.loads(env["TQA_EVERYDAY_RUNS"])
    for name, expected in EXPECTED.items():
        found = [run["ends"] for run in runs[name]]
        assert found == expected, "{}: the gateway's runs ended {}, expected {}".format(name, found, expected)
    stops = _stops.finish()
    assert stops.outcome is None and (stops.kills, stops.quick) == (STOPS + 1, 1), \
        "Expected {} stops and one with its replacement, made {} with {}: {}".format(
            STOPS, stops.kills, stops.quick, stops.outcome)
    print("Everyday: two waiting messages went as one run, a failed run's message went again, and a run went on after "
          "its environment stopped five times, another after two stops at once", flush=True)
