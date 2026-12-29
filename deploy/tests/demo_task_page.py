"""The feature matrix (G6): Stop, a held message and a long answer on the real stack, with a scripted model that holds
one reply until Stop and streams another slowly (fixtures/task-page.json)."""

import json
from pathlib import Path
import uuid

import compose
import demo_task_page_recovery
import demo_task_page_starts

# This file's fixtures, found from its own location so the suite passes from any working directory.
FIXTURES = Path(__file__).resolve().parent / "fixtures"


def verify_overlay(env, configuration):
    """The scripted model may read only the declared task-page scenario, read-only."""
    config = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)
    mounts = config["services"]["fake-model"].get("volumes", [])
    assert len(mounts) == 1, "Unexpected model fixture mounts"
    mount = mounts[0]
    assert mount.get("type") == "bind" and mount.get("read_only") is True, "The scenario mount must be read-only"
    assert mount.get("target") == "/scenarios/task-page.json", "Unexpected scenario target"
    assert mount.get("source") == str((FIXTURES / "task-page.json").resolve()), "Unexpected scenario source"
    demo_task_page_recovery.start(env)  # WEB-E2E-042's sandbox killer, on the spec's markers
    demo_task_page_starts.start(env, configuration)  # WEB-E2E-278's failed starts, likewise


# How far a journalled time may stand from the gateway's own clock at the moment it stored that event (WEB-E2E-201).
CLOCK_SECONDS = 2.0
CLOCKS = """
SELECT coalesce(json_agg(json_build_object('kind', frame->'event'->>'type',
                                           'apart', round(abs(extract(epoch FROM created_at - ts))::numeric, 3))
                         ORDER BY conversation_id, seq), '[]')
FROM events WHERE conversation_id IN ('{held}', '{long}')
  AND frame->'event'->>'type' IN ('message.user', 'run.started', 'run.completed', 'run.cancelled', 'run.failed')
"""


def record(configuration, env):
    """Reads the two tasks' journalled times beside the gateway's own, while the stack is up (WEB-E2E-201)."""
    tasks = json.loads(Path(env["TQA_STACK_RESULT"]).read_text())
    ids = {name: str(uuid.UUID(tasks[name]["id"])) for name in ("held", "long")}
    env["TQA_TASK_CLOCKS"] = compose.command(
        configuration + ["exec", "-T", "postgres", "psql", "-v", "ON_ERROR_STOP=1", "-At", "-U", "tqa", "-d", "gateway",
                         "-c", CLOCKS.format(**ids)], env, capture=True).stdout.strip()
    print("Journalled times beside the gateway's clock: " + env["TQA_TASK_CLOCKS"], flush=True)


def verify_clocks(env):
    """Each message's and each run's time, which the page shows, is within CLOCK_SECONDS of the gateway's clock."""
    rows = json.loads(env["TQA_TASK_CLOCKS"])
    kinds = sorted(row["kind"] for row in rows)
    assert kinds == ["message.user", "message.user", "run.cancelled", "run.completed", "run.started", "run.started"], (
        "Unexpected journalled times: {}".format(kinds))
    late = [row for row in rows if row["apart"] > CLOCK_SECONDS]
    assert not late, "Journalled times more than {} s from the gateway's clock: {}".format(CLOCK_SECONDS, late)


def verify_result(env):
    """The page stopped the held run (the gateway says cancelled) and followed the long answer to its end."""
    demo_task_page_recovery.verify_result()  # WEB-E2E-042: two kills, each replaced
    demo_task_page_starts.verify_result()  # WEB-E2E-278: three starts out of memory
    result = Path(env["TQA_STACK_RESULT"])
    assert result.stat().st_size <= 4096, "Task-page result exceeded its bound"
    record = json.loads(result.read_text())
    uuid.UUID(record["held"]["id"])
    uuid.UUID(record["long"]["id"])
    assert record["held"]["run_status"] == "cancelled", "The held run was not stopped"
    verify_clocks(env)
    print("Task page: Stop ended the held run, a waiting message was cancelled and one dropped; the long answer "
          "copied and followed", flush=True)
