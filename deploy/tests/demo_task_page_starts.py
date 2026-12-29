"""WEB-E2E-278 on the task-page stack: an environment that starts, runs out of memory while it loads its task's history,
three times, and then goes on. The spec asks in three steps, with the task's id. `fill-wanted`: the task gets a long
history (small events of no run, which no page and no model shows). `starve-wanted`: its idle sandbox is frozen, so that
the spec can send into it at its leisure. `starve-sent`: that sandbox is ended, and each of the next three is left enough
memory to start and register, too little for the history, so the system itself ends it;
`starved` names them once the last has ended. Started and read as the killer of `demo_task_page_recovery` is."""

from pathlib import Path
import tempfile
import time

import compose
from demo_task_page_recovery import FAILED, Killer, TASK, scale

FILL_WANTED = "fill-wanted"
FILLED = "filled"
WANTED = "starve-wanted"
WATCHING = "starve-watching"
SENT = "starve-sent"
STARVED = "starved"
TIMES = 3
# Measured on 18.6.4: a runtime registers within 16 MB and goes on in 12; with this history it takes up to 48.
LEFT = "20m"
EVENTS = 60000
FILL = """
INSERT INTO events (conversation_id, seq, ts, frame)
SELECT '{task}', last.seq + n, now(), jsonb_build_object(
  'type', 'event', 'seq', last.seq + n, 'run_id', null, 'step', null, 'ts', '2026-12-27T00:00:00Z',
  'event', jsonb_build_object('type', 'tool.output', 'call_id', 'filler', 'chunk', 0, 'last', true,
                              'data', repeat(md5(n::text), 4)))
FROM (SELECT max(seq) AS seq FROM events WHERE conversation_id = '{task}') last, generate_series(1, {events}) n
"""

_starver = None


class Starver(Killer):
    # How long a next start may take to come: the loss schedule's longest wait is 45 s.
    replacement_seconds = 120

    def __init__(self, markers, env, configuration):
        super().__init__(markers, env)
        self.configuration = configuration
        self.starved = []

    def run(self):
        try:
            task = self.asked(FILL_WANTED)
            if task is None:
                return
            compose.command(self.configuration + ["exec", "-T", "postgres", "psql", "-v", "ON_ERROR_STOP=1", "-q", "-U", "tqa",
                                                  "-d", "gateway", "-c", FILL.format(task=task, events=EVENTS)], self.env)
            self.mark(FILLED, task)
            task = self.asked(WANTED)
            if task is None:
                return
            before = self.sandboxes(task)
            if len(before) != 1:
                raise RuntimeError("expected one running sandbox for the task, found {}".format(len(before)))
            # Frozen first: ended at once, it was sometimes gone before the message was sent, and the page took none.
            compose.command(["docker", "pause", before[0]], self.env)
            self.mark(WATCHING, task)
            if self.asked(SENT) is None:
                return
            compose.command(["docker", "kill", before[0]], self.env)
            while len(self.starved) < TIMES:
                self.starved.append(self.starve(task, before + self.starved))
            self.outcome = "{} starts ran out of memory".format(TIMES)
            self.mark(STARVED, " ".join(self.starved))
        except Exception as error:  # Reported to the spec, which fails naming it, and kept for the verdict.
            self.outcome = "the starving failed: {}".format(compose.redact(str(error), self.env))
            self.mark(FAILED, self.outcome)

    def asked(self, name):
        """The task the spec names in the marker `name`; none once the browser run is over."""
        while not (self.markers / name).exists():
            if self.stop.wait(0.05):
                self.outcome = "the spec never wrote {}".format(name)
                return None
        task = (self.markers / name).read_text().strip()
        if not TASK.fullmatch(task):
            raise ValueError("not a task id: {!r}".format(task[:80]))
        return task

    def starve(self, task, before):
        """Leaves the task's next sandbox too little memory and waits until the system has ended it."""
        limit = time.monotonic() + self.replacement_seconds * scale(self.env)
        while True:
            fresh = [container for container in self.sandboxes(task) if container not in before]
            if fresh:
                break
            if time.monotonic() > limit:
                raise RuntimeError("no next start within {} s".format(self.replacement_seconds))
            time.sleep(0.02)
        container, since = fresh[0], int(time.time()) - 1
        compose.command(["docker", "update", "--memory", LEFT, "--memory-swap", LEFT, container], self.env)
        limit = time.monotonic() + 30 * scale(self.env)
        while container in self.sandboxes(task):
            if time.monotonic() > limit:
                raise RuntimeError("the sandbox went on with {}".format(LEFT))
            time.sleep(0.05)
        said = compose.command(["docker", "events", "--since", str(since), "--until", str(int(time.time()) + 1),
                                "--filter", "container=" + container, "--filter", "event=oom",
                                "--filter", "event=kill", "--filter", "event=die",
                                "--format", '{{.Action}} {{index .Actor.Attributes "exitCode"}}'],
                               self.env, capture=True).stdout
        if not for_memory(said):
            raise RuntimeError("the sandbox didn't end for its memory: {}".format(
                ", ".join(line.strip() for line in said.splitlines()) or "the engine told of no end"))
        return container


def for_memory(said):
    """Whether the engine's events, oldest first, say that the system ended a sandbox left without memory: its own word
    (`oom`), or an end by SIGKILL (137) that nobody asked the engine for. The engine can miss the first (27 Dec 2026, a
    runner of GitHub's: the third start died with 137 and there was no `oom`); a kill asked of it always leaves a `kill`
    before the end."""
    for line in said.splitlines():
        action, _, code = line.strip().partition(" ")
        if action == "oom":
            return True
        if action == "kill":
            return False
        if action == "die":
            # An `oom` is told before the end or right after it.
            return code == "137" or "oom" in said.split()
    return False


def start(env, configuration):
    """Starts the starver and tells the browser run where its markers are (`TQA_TASK_PAGE_STARTS_MARKERS`)."""
    global _starver
    if "TQA_SANDBOX_NETWORK" not in env:
        return
    markers = Path(tempfile.mkdtemp(prefix="tqa-task-page-starts-")) / "markers"
    env["TQA_TASK_PAGE_STARTS_MARKERS"] = str(markers)
    _starver = Starver(markers, env, configuration).start()


def verify_result():
    """The three starts the spec asked for ran out of memory. Nothing to check when no starver was started."""
    if _starver is None:
        return
    starver = _starver.finish()
    assert len(starver.starved) == TIMES and (starver.outcome or "").endswith("ran out of memory"), \
        "Failed starts case: {}".format(starver.outcome)
    print("Task page: a task's environment ran out of memory three times as it started, and the next one answered", flush=True)
