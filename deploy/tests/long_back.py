"""E2E-LONG-021: going back in the middle of a task of 60,000 events, with a watcher at work and a restart of the server.

Nobody plays 60,000 events in a test. The story plays a real stretch of work with a summary in it, then copies that stretch
in its own installation's journal, each copy with a word, runs and places of its own, until the task is that long.
"""
import json
from pathlib import Path
import subprocess
import time
import urllib.error

import context_check
from long_stories import Story, answer, command, reply
from soak_audit import require

EVENTS = 60_000
ROUNDS = 6
WATCHER = "while :; do if [ -s ring ]; then cat ring; rm ring; fi; sleep 1; done"
# A message on so long a task is answered within this; the first one after the copies reads the task anew.
SOON = 60


# What the server itself holds stays under this, half of what its container may have. It once needed all of it for one long task.
# The most a container ever used says nothing: that counts the files the kernel keeps in memory, up to the limit, and gives back.
GATEWAY_MIB = 256


def word(copy):
    return f"COPY-{copy:04}."


def shell(script):
    return reply([{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": script}}])


def psql(stack, script):
    """Statements and data for this installation's own database, by its input: they are too long for an argument."""
    done = subprocess.run(["docker", "exec", "-i", stack.database, "psql", "-U", "tqa", "-d", "gateway", "-v",
                           "ON_ERROR_STOP=1", "-qAt"], input=script, capture_output=True, text=True, timeout=900, check=False)
    require(done.returncode == 0, "psql: " + done.stderr.strip()[:300])
    return done.stdout


def copy_of(rows, number, length):
    """The stretch once more, `number` lengths later. Its places in the journal are its own, and so are its runs: a run is
    named after its message's place, `r-11` after the event 11, as the runtime names it. So is its word."""
    further = number * length
    runs = {run: f"r-{int(run.removeprefix('r-')) + further}" for run in {row["run_id"] for row in rows} - {None}}
    for row in rows:
        made = json.loads(json.dumps(row).replace(word(0), word(number)))
        frame = made["frame"]
        made["seq"] += further
        frame["seq"] = made["seq"]
        made["run_id"] = frame["run_id"] = runs.get(row["run_id"])
        if "run_id" in frame["event"]:
            frame["event"]["run_id"] = runs[frame["event"]["run_id"]]
        if frame["event"]["type"] == "compaction":
            frame["event"]["through_seq"] += further
        yield json.dumps(made)


def built(log):
    """Whether every microVM file system that the server began since its last start is built, by its log."""
    lines = [json.loads(line)["fields"] for line in log.splitlines() if line.startswith("{") and '"fields"' in line]
    begun = sum(line.get("started", 0) for line in lines if line.get("message") == "microVM root filesystems are being built")
    return begun <= sum(line.get("message") == "built a microVM root filesystem" for line in lines)


def all_built(stack):
    """On microVMs the server builds the environments' file systems beside the tasks, once. That is its own memory, not a long
    task's: the story goes on when nothing is being built (found on 29 Dec 2026: at most 395 MiB, 34 on Docker). By its log: its
    view names only the environments that are offered, and one without its file system isn't yet."""
    if stack.backend == "firecracker":
        def log():
            return subprocess.run(["docker", "logs", stack.gateway], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                                  timeout=60, check=True).stdout
        stack.until(lambda: built(log()), 900,
                    "the microVMs' file systems were not built within 15 minutes")


def lengthen(stack, conversation, first):
    """Copies everything from the event `first` on until the task has its 60,000 events; returns the last copy's number."""
    stack.command(["docker", "stop", stack.gateway], timeout=120)
    for box in stack.sandbox_ids(conversation):
        stack.command(["docker", "rm", "-f", box], timeout=60)
    rows = [json.loads(line) for line in psql(
        stack, f"SELECT to_jsonb(e) FROM events e WHERE conversation_id='{conversation}' AND seq>={first} ORDER BY seq;"
    ).splitlines()]
    require(all(row["frame"] for row in rows), "an event of the stretch is kept as a file")
    require([row["seq"] for row in rows] == list(range(first, first + len(rows))), "the stretch has gaps")
    ends = [row["frame"]["event"]["through_seq"] for row in rows if row["frame"]["event"]["type"] == "compaction"]
    require(ends and min(ends) >= first, "the stretch has no summary of its own")
    copies = -(-(EVENTS - first) // len(rows)) - 1
    data = "\n".join(line.replace("\\", "\\\\") for number in range(1, copies + 1)
                     for line in copy_of(rows, number, len(rows)))
    psql(stack, f"CREATE TEMP TABLE made (j jsonb);\nCOPY made FROM STDIN;\n{data}\n\\.\n"
                "INSERT INTO events SELECT (jsonb_populate_record(NULL::events, j)).* FROM made;\nANALYZE events;\n")
    stack.command(["docker", "start", stack.gateway], timeout=60)
    stack.wait_ready()
    return copies


def weighed(group):
    """A control group's memory: what its processes hold now, what it used at most with the kernel's file pages, both in MiB, and
    how many processes the kernel has ended for want of memory."""
    def numbers(name):
        return {key: int(value) for key, value in (line.split() for line in Path(group, name).read_text().splitlines())}
    stat = numbers("memory.stat")
    return ((stat["anon"] + stat["shmem"]) >> 20, int(Path(group, "memory.peak").read_text()) >> 20,
            numbers("memory.events")["oom_kill"])


def memory(container):
    """`weighed` for a running container: read outside, as the gateway's image has no shell."""
    process = subprocess.run(["docker", "inspect", "-f", "{{.State.Pid}}", container], capture_output=True, text=True,
                             timeout=30, check=True).stdout.strip()
    return weighed("/sys/fs/cgroup" + Path(f"/proc/{process}/cgroup").read_text().strip().split("::", 1)[1])


def too_much(who, held, killed, when, most=None):
    """What is wrong with a container's memory, in words."""
    if killed:
        yield f"the kernel ended {killed} process{'es' if killed > 1 else ''} of {who} for want of memory, seen {when}"
    if most is not None and held > most:
        yield f"{who} held {held} MiB {when}, more than {most}"


def l17():
    seen = {}

    def weigh(stack, conversation, name, when):
        """The gateway's memory and the environment's; a microVM's is its machine's whole."""
        held, peak, killed = memory(stack.gateway)
        boxes = [memory(box) for box in stack.sandbox_ids(conversation)[:1]]
        note(name, f"memory {when}: gateway holds {held} MiB, {peak} at most with file pages"
                   + "".join(f"; environment {now} MiB, {most} at most" for now, most, _ in boxes))
        wrong = [*too_much("the gateway", held, killed, when, GATEWAY_MIB),
                 *(what for now, _, ended in boxes for what in too_much("the environment", now, ended, when))]
        seen[name].setdefault("large", []).extend(wrong)

    def note(name, text):
        print(f"{time.strftime('%H:%M:%S')} {name}: {text}", flush=True)

    def user_messages(stack, conversation):
        return [frame for frame in stack.frames(conversation)
                if (frame.get("event") or {}).get("type") == "message.user"]

    def quickly(text):
        def act(stack, conversation, name):
            began = time.monotonic()
            end = stack.say(conversation, text, 300)
            took = time.monotonic() - began
            seen[name].setdefault("slow", []).extend([f"{text!r} took {took:.0f} s"] if took > SOON else [])
            note(name, f"{text!r} in {took:.1f} s: {end['type']}")
            return end
        return act

    def longer(stack, conversation, name):
        """The copies; then the first message on the long task."""
        first = next(frame["seq"] for frame in user_messages(stack, conversation) if word(0) in frame["event"]["text"])
        all_built(stack)
        note(name, "memory of the server so far: {} MiB, at most {} with file pages".format(*memory(stack.gateway)[:2]))
        seen[name] = {"copies": lengthen(stack, conversation, first)}
        held = stack.sql(f"SELECT count(*) FROM events WHERE conversation_id='{conversation}'")
        note(name, f"{seen[name]['copies']} copies, {held} events")
        end = quickly("LATER-1: go on, please.")(stack, conversation, name)
        weigh(stack, conversation, name, "before going back")
        return end

    def ring(mark):
        """The watcher prints a line, which has to reach the agent once, as a turn of its own."""
        def act(stack, conversation, name):
            ended = len(stack.ends(conversation))
            stack.send(conversation, f"Ring with {mark}.")
            stack.wait_end(conversation, ended, 120)
            stack.until(lambda: len(stack.ends(conversation)) > ended + 1, 60, f"{mark} woke nobody within a minute")
            return stack.ends(conversation)[-1]
        return act

    def change(stack, conversation, act):
        """A change of what is left out, asked again while something is still on its way."""
        path = f"/api/v1/conversations/{conversation}/history/left-out"
        for _ in range(20):
            state = {"last_seq": stack.frames(conversation)[-1]["seq"],
                     "left_out": stack.request(f"/api/v1/conversations/{conversation}").get("left_out") or []}
            try:
                return act(path, state)["left_out"]
            except urllib.error.HTTPError as error:
                if error.code != 409:
                    raise
                refused = error.read(400).decode(errors="replace")
            time.sleep(1)
        raise RuntimeError(f"still refused after 20 s: {refused}")

    def back(stack, conversation, name):
        middle = seen[name]["copies"] // 2
        at = next(frame["seq"] for frame in user_messages(stack, conversation) if word(middle) in frame["event"]["text"])
        began = time.monotonic()
        parts = change(stack, conversation, lambda path, state: stack.authorized(
            lambda: stack.call(path, {"from": at, **state}, method="PUT"), path))
        require([part["from"] for part in parts] == [at], f"left out: {parts}, asked from {at}")
        seen[name].update(middle=middle, parts=parts)
        note(name, f"went back to before copy {middle}, event {at}, in {time.monotonic() - began:.1f} s")
        end = quickly("AFTERWARDS-1: where are we?")(stack, conversation, name)
        weigh(stack, conversation, name, "after going back")
        return end

    def restart(stack, conversation, name):
        stack.fault(conversation, "gateway")
        stack.wait_ready()
        kept = stack.request(f"/api/v1/conversations/{conversation}").get("left_out")
        require(kept == seen[name]["parts"], f"after the restart {kept} is left out")
        end = quickly("AFTERWARDS-2: and now?")(stack, conversation, name)
        weigh(stack, conversation, name, "after the restart")
        return end

    def judge_requests(stack, conversation, name):
        """Between going back and bringing back: nothing of what is left out reaches the model or its file."""
        records = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
        bodies = [json.dumps(record["body"], ensure_ascii=False) for record in records]
        since = next(number for number, body in enumerate(bodies) if "AFTERWARDS-1" in body)
        gone = [word(copy) for copy in range(seen[name]["middle"], seen[name]["copies"] + 1)] + ["LATER-1"]
        filed = stack.history(conversation) or ""
        seen[name]["found"] = [f"{mark} is in a request" for mark in gone if any(mark in body for body in bodies[since:])] \
            + [f"{mark} is in the history file" for mark in gone if mark in filed]
        seen[name]["kept"] = word(seen[name]["middle"] - 1) in bodies[since] + filed
        note(name, f"{len(bodies) - since} requests since, history file {len(filed) >> 10} KiB, "
                   f"{len(seen[name]['found'])} words of what was left out")

    def bring_back(stack, conversation, name):
        judge_requests(stack, conversation, name)
        parts = change(stack, conversation, lambda path, state: stack.request(path + "/bring-back", state))
        require(parts == [], f"after bringing all back {parts} is left out")
        return quickly("AFTERWARDS-3: is it all there again?")(stack, conversation, name)

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        yield from seen[name]["found"][:5]
        yield from seen[name].get("slow", []) + seen[name].get("large", [])
        if not seen[name]["kept"]:
            yield "what came right before the point is in neither the request nor the file"
        if len(frames) < EVENTS:
            yield f"test: only {len(frames)} events"
        texts = [frame["event"] for frame in frames if (frame.get("event") or {}).get("type") == "message.user"]
        for mark in ("RING-1", "RING-2", "RING-3"):
            woke = sum(mark in event["text"] for event in texts if event.get("origin"))
            if woke != 1:
                yield f"the watcher's {mark} reached the agent {woke} times"

    def rung(mark):
        return [shell(f"echo {mark} > ring"), answer("Rung."), answer(f"I saw {mark}.")]

    rounds = []
    for number in range(1, ROUNDS + 1):
        rounds += [command(f"{number}.{step}", 60) for step in range(1, 6)] + [answer(f"Round {number} is done.")]
    return Story(
        window=32_000, max_output=4096, summaries=1, after=after, own_judge=True,
        replies=[answer("Ready."), *rounds, answer("Going on."),
                 shell(f"tqa-watch sh -c '{WATCHER}'"), answer("Watching."), *rung("RING-1"),
                 answer("Here."), *rung("RING-2"), answer("Still here."), *rung("RING-3"), answer("All there.")],
        messages=["Hello. A long piece of work comes."]
        + [f"{word(0)} Round {number}: check the five parts of it." for number in range(1, ROUNDS + 1)]
        + [longer, "Watch the ring from now on.", ring("RING-1"), back, ring("RING-2"), restart, ring("RING-3"), bring_back])


STORIES = {"l17": l17()}
