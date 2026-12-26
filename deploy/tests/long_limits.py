"""E2E-LONG-015 to 017: what happens to a task at the limits of what its environment keeps, on a real installation.

- log-run    the environment's own log (64 MiB on one unbroken link) is full in the middle of a run, a watcher beside it
- log-watch  the same limit is met between two runs, by a line of a watcher: does the task hear it?
- log-days   more than the whole log in two runs on one link, with a rest behind each; then the watcher prints
- history    the task's whole history passes 256 MiB: does it ever start again?
- proof      an installation for a program that finds the size at which a task stops answering (TQA_LONG_PROOF)

It writes down what it sees, step by step, with the environments' own logs. `log-run` and `log-days` also say what has to
hold, each with `holds` or `FAILS`; with --must-hold a `FAILS` ends the program with 1, for a version that has the cure.

  TQA_DOCKER_TESTS=1 TQA_*_IMAGE=... python3 deploy/tests/long_limits.py --output DIR --story log-watch
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error

from long_e2e import LongStack, cleanup_actions, compose, require
from long_stories import STORIES as TOLD, Story, answer, long_runs, reply

MIB = 1 << 20
BY_MODEL = TOLD["l9"].by_model
LOG_BYTES = 64 * MIB
# Prints as many characters as the file `size` says, on one line, none of which JSON escapes, never the same twice.
PRINT = "head -c $(( $(cat size) * 3 / 4 + 3 )) /dev/urandom | base64 -w 0 | head -c $(cat size)"
# Silent until somebody puts a line into the file `ring`.
WATCH = "tqa-watch sh -c 'while :; do if [ -s ring ]; then cat ring; rm ring; fi; sleep 1; done'"


def call(command):
    return {"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": command}}


def story(prints):
    """Hello with the watcher; then `prints` runs, each with so many calls that print; then short answers."""
    replies = [reply([{"type": "text", "text": "Watching."}, call(WATCH)]), answer("It runs.")]
    if not prints:
        replies = []
    if prints == "hung":
        leaves = reply([call("echo the files of the first task > left.txt")])
        return Story(window=32_000, max_output=4096, summaries=0, messages=[], by_model=BY_MODEL,
                     replies=[leaves, answer("Ready."), *long_runs(6, 18), answer("I'm here.")])
    for calls in prints:
        for at in range(0, calls, 8):
            replies.append(reply([call(PRINT) for _ in range(min(8, calls - at))]))
        replies.append(answer("Printed."))
    return Story(window=200_000, max_output=4096, summaries=0, messages=[], replies=[*replies, answer("I'm here.")])


class Seen:
    """What happens to one task, by the database, the engine and the environment's own files."""

    def __init__(self, stack, name, output):
        self.stack, self.name, self.output, self.followed, self.failed = stack, name, output, set(), []
        self.task = stack.request("/api/v1/conversations", {"title": name, "model_route": name})["id"]
        threading.Thread(target=self.follow, daemon=True).start()

    def say(self, *words):
        print(time.strftime("%H:%M:%S"), self.name, *words, flush=True)

    def holds(self, what, whether):
        self.say("holds" if whether else "FAILS", what)
        if not whether:
            self.failed.append(what)

    def woken(self, line, seconds=60):
        """The watcher prints `line`; whether the task is woken and its run ends."""
        before, ended = self.journal().get("watcher.woke", (0, 0))[0], self.ends()
        self.inside(f"echo {line} > ring")
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if self.journal().get("watcher.woke", (0, 0))[0] > before and self.ends() > ended:
                return True
            time.sleep(1)
        return False

    def follow(self):
        """Every environment's log goes into a file of its own, as it is written: a dead one's is gone otherwise."""
        while True:
            try:
                for box in self.stack.sandbox_ids(self.task, every=True):
                    if box not in self.followed:
                        self.followed.add(box)
                        file = open(self.output / f"{self.name}-environment-{len(self.followed)}.log", "wb")
                        subprocess.Popen(["docker", "logs", "-f", "--timestamps", box], stdout=file, stderr=file)
                        self.say(f"environment {len(self.followed)}: {box[:12]}")
            except Exception as error:
                self.say("following:", type(error).__name__)
            time.sleep(0.5)

    def inside(self, script):
        boxes = self.stack.sandbox_ids(self.task)
        if not boxes:
            return None
        done = subprocess.run(["docker", "exec", boxes[0], "sh", "-c", "cd /workspace; " + script], capture_output=True,
                              text=True, timeout=30, check=False)
        return done.stdout.strip() if done.returncode == 0 else None

    def log_size(self):
        found = self.inside("find / -name events.jsonl -not -path '/proc/*' -exec stat -c %s {} + 2>/dev/null; true")
        return int(found.split()[0]) if found else None

    def journal(self):
        """How many events of each kind the gateway has, and the last sequence."""
        text = self.stack.sql(f"SELECT COALESCE(lifecycle, frame->'event'->>'type', 'file'), COUNT(*), MAX(seq) FROM events "
                              f"WHERE conversation_id='{self.task}' GROUP BY 1")
        return {kind: (int(count), int(last)) for kind, count, last in (line.split("|") for line in text.splitlines())}

    def ends(self):
        kinds = self.journal()
        return sum(kinds.get(kind, (0, 0))[0] for kind in ("run.completed", "run.failed", "run.cancelled"))

    def send(self, text):
        self.stack.request(f"/api/v1/conversations/{self.task}/messages", {"text": text})

    def run(self, text, seconds=900):
        """Sends a message and waits for its run's end; whether it came."""
        ended, begun = self.ends(), time.monotonic()
        self.send(text)
        while time.monotonic() - begun < seconds:
            if self.ends() > ended:
                return True
            time.sleep(1)
        return False

    def state(self, when):
        page = self.stack.request(f"/api/v1/conversations/{self.task}")
        shown = {key: page[key] for key in ("state", "status", "sandbox_state", "watchers", "activity") if key in page}
        self.say(when, "| log", self.log_size(), "| environments so far", len(self.followed), "| page", json.dumps(shown)[:300],
                 "| journal", json.dumps({kind: count for kind, (count, _) in self.journal().items()}))


def log_run(seen):
    seen.run("Hello. Please watch the door.")
    seen.inside(f"echo {MIB - 200} > size")
    seen.state("before")
    came = seen.run("Print it 72 times, please.")
    seen.state(f"after 72 MiB in one run, its end came: {came}")
    seen.holds("the run ended", came)
    seen.holds("the run stayed in its environment", len(seen.followed) == 1)
    seen.holds("a watcher's line after it wakes the task", seen.woken("Somebody is at the door"))
    seen.state("after the watcher's line")
    seen.holds("a next message's run ended", seen.run("Are you there?", 120))
    seen.state("at the end")


def log_days(seen):
    """What a busy week does to one link, in minutes: 112 MiB, never more than 56 at once."""
    seen.run("Hello. Please watch the door.")
    seen.holds("control: a line wakes the task", seen.woken("Somebody is at the door"))
    for part in (1, 2):
        seen.inside(f"echo {MIB - 200} > size")
        seen.holds(f"run {part} of 56 MiB ended", seen.run("Print it 56 times, please."))
        # The link asks again after 30 s when the last event wasn't stored yet.
        time.sleep(75)
        seen.state(f"75 s after run {part}")
        size = seen.log_size()
        seen.holds(f"the log is short again after run {part} ({size} bytes)", size is not None and size < 16 * MIB)
        seen.holds(f"a line wakes the task after run {part}", seen.woken(f"Somebody rings for the time {part}"))
    seen.holds("all of it in one environment", len(seen.followed) == 1)
    seen.holds("a message is answered", seen.run("Are you there?", 120))
    seen.state("at the end")


def log_watch(seen):
    seen.run("Hello. Please watch the door.")
    seen.inside("echo Somebody is at the door > ring")
    time.sleep(20)
    seen.state("control: 20 s after a first line, with room in the log")
    seen.inside(f"echo {MIB - 200} > size")
    seen.run("Print it 56 times, please.")
    # How much a run of one call adds beside what it prints.
    grown = []
    for size in (300_000, 600_000):
        seen.inside(f"echo {size} > size")
        before = seen.log_size()
        seen.run("Once more, please.")
        time.sleep(2)
        grown.append((size, seen.log_size() - before))
    # What it prints is written in pages, each with an envelope: a little more than one byte for each byte.
    each = (grown[1][1] - grown[0][1]) / (grown[1][0] - grown[0][0])
    beside = grown[0][1] - each * grown[0][0]
    seen.say("a run adds", grown, f"so {each:.5f} for each byte and {beside:.0f} beside")
    # The last run prints about as much as the first measured one, so that the reckoning is good to some bytes.
    for left in (each * 300_000 + beside + 110, 110):
        while (LOG_BYTES - seen.log_size() - left - beside) / each > MIB - 200:
            seen.inside(f"echo {MIB - 200} > size")
            seen.run("Once more, please.")
            time.sleep(1)
        size = int((LOG_BYTES - seen.log_size() - left - beside) / each)
        if size > 20_000:
            seen.inside(f"echo {size} > size")
            seen.run("Once more, please.")
            time.sleep(2)
        seen.say("left in the log:", LOG_BYTES - seen.log_size())
    environments = len(seen.followed)
    seen.state("full, and nothing runs")
    for line in ("Somebody is at the door again", "And it rains in"):
        seen.inside(f"echo {line} > ring")
        time.sleep(45)
        seen.state(f"45 s after the line '{line}'")
    seen.say("still the same environment:", len(seen.followed) == environments, "| the watcher's file was read:",
             seen.inside("ls ring 2>/dev/null || echo yes"), "| watcher processes:", seen.inside("ps ax | grep -c '[r]ing' || true"))
    seen.say("a person writes; the run ended:", seen.run("Are you there?", 180))
    time.sleep(15)
    seen.state("after the person wrote")
    seen.inside("echo Somebody rings a last time > ring")
    time.sleep(40)
    seen.state("40 s after one more line")


def history(seen):
    seen.run("Hello. Please watch the door.")
    seen.inside(f"echo {MIB - 200} > size")
    for part in range(1, 7):
        came = seen.run("Print it 48 times, please.", 600)
        seen.state(f"part {part}, {part * 48} MiB printed in all, its end came: {came}")
        if not came:
            break
    for number in range(1, 4):
        came = seen.run("Are you there?", 150)
        seen.state(f"message {number} after it, its run's end came: {came}")


def proof(seen):
    """Runs TQA_LONG_PROOF with the installation's address, its password in a file, its names, and a folder."""
    stack, out = seen.stack, seen.output / "proof"
    secret = Path(tempfile.mkdtemp(prefix="tqa-proof-")) / "password"
    secret.write_text(stack.account["password"])
    secret.chmod(0o600)
    try:
        done = subprocess.run([*os.environ["TQA_LONG_PROOF"].split(), stack.origin, str(secret),
                               stack.env["TQA_SANDBOX_NETWORK"], stack.gateway, stack.database, str(out), "--email",
                               stack.account["email"], *os.environ.get("TQA_LONG_PROOF_OPTIONS", "").split()], check=False)
        seen.say("the proof ended with", done.returncode)
    finally:
        secret.unlink()
        secret.parent.rmdir()


def hung(seen):
    """A task that 18.6.1 stopped for good (a summary as large as one may be). Then the installation goes to the images of
    TQA_NEW_*: does Stop work on it, and does a new task start on the same workspace, before and after?"""
    stack, name = seen.stack, seen.name
    record = stack.request(f"/api/v1/conversations/{seen.task}")
    seen.say("workspace", record["workspace_id"])
    seen.run("Hello. A long piece of work follows.")
    (stack.records / f"{name}.mode").write_text("large")
    # What happens to it: `always`, every summary is as large; `written`, a person writes before the upgrade; `stopped`,
    # Stop after it.
    how = os.environ.get("TQA_LONG_HUNG", "").split(",")
    seen.say("its run ended:", seen.run("Now the long piece of work.", 60), "| how:", how)
    if "always" not in how:
        (stack.records / f"{name}.mode").unlink()

    def look(when):
        lines = stack.sql(f"SELECT lifecycle, run_id FROM events WHERE conversation_id='{seen.task}' AND lifecycle IS NOT "
                          "NULL ORDER BY seq DESC LIMIT 1").splitlines()
        rows = stack.sql(f"SELECT phase FROM sandbox_instances WHERE conversation_id='{seen.task}'") or "none"
        lease = stack.sql(f"SELECT COALESCE(lease_conversation_id::text, 'nobody') FROM workspaces WHERE "
                          f"id='{record['workspace_id']}'")
        seen.say(when, "| last", lines, "| environments", stack.sandbox_ids(seen.task, every=True), "| record", rows,
                 "| the workspace is held by", "this task" if lease == seen.task else lease)
        return lines[0].split("|")[1] if lines else None

    def stop(when, run):
        try:
            answered = stack.request(f"/api/v1/conversations/{seen.task}/runs/{run}/cancel", {})
        except urllib.error.HTTPError as error:
            answered = f"{error.code} {error.read(300).decode(errors='replace')}"
        time.sleep(30)
        seen.say(when, "Stop was answered", json.dumps(answered)[:200])
        return look(when + ", 30 s after Stop")

    def another(when):
        """A new task on the same workspace: does it answer, and does it see the first one's file?"""
        first = stack.request("/api/v1/conversations", {"title": when, "model_route": "local",
                                                        "workspace_id": record["workspace_id"]})["id"]
        stack.request(f"/api/v1/conversations/{first}/messages", {"text": "Hello, are the files there?"})
        begun, ended = time.monotonic(), None
        while time.monotonic() - begun < 150 and not ended:
            ended = stack.sql(f"SELECT lifecycle FROM events WHERE conversation_id='{first}' AND lifecycle IN "
                              "('run.completed','run.failed')")
            time.sleep(1)
        read = "no environment"
        for box in stack.sandbox_ids(first):
            read = stack.command(["docker", "exec", box, "sh", "-c", "cat /workspace/left.txt 2>&1 || true"])
        seen.say(when, f"a new task on the same workspace: {ended or 'NO ANSWER'} after {time.monotonic() - begun:.0f} s, reads",
                 repr(read[:80]))
        stack.call_delete(f"/api/v1/conversations/{first}")
        time.sleep(5)
        return first
    run = look("18.6.1, hung")
    kept = "SELECT COUNT(*) FROM events WHERE conversation_id='{}' AND (frame->'event'->>'type'='compaction')".format(seen.task)
    seen.say("summaries in the stored journal:", stack.sql(kept))
    if "written" in how:
        seen.say("a person writes; the run ended:", seen.run("Are you there?", 90))
        run = look("18.6.1, after a message") or run
    another("18.6.1, hung,")
    stack.upgrade(seen.task, name)
    time.sleep(30)
    run = look("upgraded, nobody has written") or run
    if "stopped" in how:
        stop("upgraded,", run)
    if "page" in how:
        # A person at a browser: what does the page show, is there a Stop, and does it help?
        subprocess.run(os.environ["TQA_LONG_PAGE"].split(), check=False, timeout=300, text=True, input=json.dumps({
            "origin": stack.origin, "cookies": [{"name": cookie.name, "value": cookie.value} for cookie in stack.jar],
            "path": f"/c/{seen.task}", "out": str(seen.output / name)}))
        look("upgraded, after the page")
    another("upgraded,")
    seen.say("a person writes to the old task; its run ended:", seen.run("Are you there now?", 120))
    look("at the end")
    seen.say("summaries in the stored journal:", stack.sql(kept))


class LimitStack(LongStack):
    """An environment's memory from TQA_LONG_MEMORY_MIB, and for the proof a model that only answers on every route."""

    def configure(self, rehearsal):
        super().configure(rehearsal)
        if "hung" in self.tasks:
            compose.write(self.directory / "scenario.json", json.dumps(story([]).scenario()))
        if "proof" in self.tasks:
            compose.write(self.directory / "scenario.json", json.dumps(self.tasks["proof"][0].scenario()))
        memory = os.environ.get("TQA_LONG_MEMORY_MIB")
        if memory:
            config = self.directory / "gateway.toml"
            compose.write(config, config.read_text().replace("[sandbox]\n", f"[sandbox]\nmemory_bytes={int(memory) * MIB}\n"))


# A run of one short answer, for a wake: no call.
ONE_WAKE = [0]
STORIES = {"proof": (proof, []), "hung": (hung, "hung"), "log-run": (log_run, [72]), "log-days": (log_days, ONE_WAKE + [56] + ONE_WAKE + [56]), "log-watch": (log_watch, [0, 56] + [1] * 40), "history": (history, [48] * 6)}


def main(argv=None):
    parser = argparse.ArgumentParser(description="A task at the limits of its environment (E2E-LONG-015 to 017)")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--story", required=True, choices=STORIES)
    parser.add_argument("--must-hold", action="store_true", help="end with 1 when something that has to hold fails")
    options = parser.parse_args(argv)
    require(os.environ.get("TQA_DOCKER_TESTS") == "1", "set TQA_DOCKER_TESTS=1")
    act, prints = STORIES[options.story]
    compose.teardown_on_signals()
    options.output.mkdir(parents=True, mode=0o700)
    env = os.environ.copy()
    temporary = tempfile.TemporaryDirectory(prefix="tqa-long-", dir=options.output)
    directory = Path(temporary.name).resolve() / "installation"
    directory.mkdir(mode=0o700)
    seen = None
    stack, failure = LimitStack(directory, env, options.output.resolve(), {options.story: (story(prints), "chat")}), None
    try:
        stack.prepare(rehearsal=True)
        print(f"up: {stack.origin} project {env['COMPOSE_PROJECT_NAME']}", flush=True)
        seen = Seen(stack, options.story, options.output.resolve())
        act(seen)
    except BaseException as error:
        failure = error
    finally:
        failure = cleanup_actions([stack.save_logs], failure)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)
    return 1 if options.must_hold and seen.failed else 0


if __name__ == "__main__":
    sys.exit(main())
