"""Watchers and task messages (ADR-0042) at their edges, on the real stack through the public API (SBX-F-043): the
limits, the failures and the ends a person meets, where the gateway, the runtime and a real sandbox act together.
Three disposable installations of deploy/firecracker/stack.py:

- `edges` (Docker beside microVMs, Docker tasks; `[tasks]` watcher_wakes_per_hour = 4, task_messages_per_hour = 3):
  three watchers and a fourth refused, then the person's Stop ends all three and nothing wakes the task after; a command
  that isn't found and a command that exits each wake the task once with its status; the hourly bound's notice, once,
  then no wake; deleting a task with a running watcher leaves no sandbox; a recreated gateway and a watcher that wakes
  the task after it; a sandbox killed under its watcher, and one gone when the gateway starts again, each telling the
  task, whose agent starts the watcher again (GW-I-428); a watched sandbox kept past the idle limit and retired after
  Stop; a two-task exchange stopped at the fourth message
  in a row; a file that isn't there refused by name; a message to a busy task waiting, listed as the task's, then read;
  a deleted target refused; the hourly bound on a sender.
- `lifetime` (Docker beside microVMs, `max_lifetime_seconds` = 120): a watched sandbox outlives the lifetime limit, the
  same one, and nothing is told; after Stop it is retired a lifetime later (GW-I-605).
- `vm-target` (microVMs): a message with a file to a microVM task whose sandbox was retired starts it, and the file is
  there.

Run from the repository root, as stack.py's cases (the host must pass host-setup.sh --check):
    TQA_DOCKER_TESTS=1 TQA_VMM_IMAGE=<tqa-vmm image> TQA_FC_KERNEL_DIR=<kernel dir> \\
        python3 deploy/firecracker/stack_edges.py [edges|lifetime|vm-target|all] [edges case...]
"""
import json
from pathlib import Path
import secrets
import sys
import time
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))
from stack import compose, events, run, timeline, tool_results  # noqa: E402

POST = "/api/v1/conversations/{}/messages"
IDLE_SECONDS, WAKES_PER_HOUR, MESSAGES_PER_HOUR, LIFETIME_SECONDS = 30, 4, 3, 120


def reply(when, part):
    return {"when": when, "events": [part], "usage": {"prompt_tokens": 20, "completion_tokens": 10}}


def call(name, arguments):
    return {"type": "tool_call", "name": name, "split_into": 1, "arguments": arguments}


def shell(command):
    return call("shell", {"command": command})


def text(words):
    return {"type": "text", "text": words}


def send(target_title, words, attachments=()):
    return call("send_to_task", {"task_id": {"task_of": target_title}, "text": words, "attachments": list(attachments)})


def listing(title):
    return call("list_tasks", {"title": title})


def script(phrase, *parts):
    """A task's replies, by the phrase of its first message, then by turn; the last one repeats."""
    return [reply(phrase, part) for part in parts]


SLEEPER = "tqa-watch sh -c 'sleep 3600'"
TICKS = "i=0; while :; do i=$((i+1)); echo tick-$i; sleep 11; done"
EDGES = {"model": "fixture", "select": "prompt", "responses": (
    script("EDGE-W3", shell("for i in 1 2 3 4; do tqa-watch sh -c 'sleep 3600'; echo \"rc=$?\"; done"),
           text("Started what I could."))
    + script("EDGE-WX", shell("tqa-watch nosuchcmd-edge; echo \"rc=$?\""), text("Watching."), text("It ended."))
    + script("EDGE-WE", shell("tqa-watch sh -c 'echo done-edge; sleep 1; echo oops-edge >&2; exit 3'"),
             text("Watching."), text("Noted."))
    + script("EDGE-WL", shell("tqa-watch sh -c '" + TICKS + "'"), text("Watching."), text("Tick noted."))
    + script("EDGE-WD", shell("tqa-watch sh -c 'sleep 3600'"), text("Watching."))
    + script("EDGE-WG", shell("tqa-watch sh -c 'sleep 90; echo after-restart'"), text("Watching."),
             text("Woken after the restart."))
    + script("EDGE-WK", shell(SLEEPER), text("Watching."), shell(SLEEPER), text("Watching again."))
    + script("EDGE-WB", shell(SLEEPER), text("Watching."), shell(SLEEPER), text("Watching again."))
    + script("EDGE-WR", shell("tqa-watch sh -c 'sleep 3600'"), text("Watching."))
    # Two tasks pass messages until the fourth in a row is refused.
    + script("EDGE-HA", listing("Edge HB"), send("Edge HB", "ping 1"), text("Asked."),
             send("Edge HB", "ping 2"), text("Asked again."))
    + script("EDGE-HB", text("Ready."), listing("Edge HA"), send("Edge HA", "pong 1"), text("Answered."),
             send("Edge HA", "pong 2"), text("Stopping here."))
    + script("EDGE-AT", listing("Edge AB"), send("Edge AB", "See the file.", ["missing-edge.txt"]), text("Tried."))
    + script("EDGE-AB", text("Ready."), text("Got something."))
    + script("EDGE-BB", shell("sleep 45; echo busy-done"), text("Busy work done."), text("Read the message."))
    + script("EDGE-BA", listing("Edge BB"), send("Edge BB", "While you were busy."), text("Sent."))
    + script("EDGE-DA", listing("Edge DB"), text("Listed."), send("Edge DB", "Are you there?"), text("Tried."))
    + script("EDGE-DB", text("Ready."))
    + script("EDGE-RA", listing("Edge RB"), send("Edge RB", "one"), send("Edge RB", "two"),
             send("Edge RB", "three"), send("Edge RB", "four"), text("Sent what I could."))
    + script("EDGE-RB", text("Noted."))
)}
LIFETIME = {"model": "fixture", "select": "prompt", "responses": (
    script("EDGE-LT", shell(SLEEPER), text("Watching.")))}
VM_TARGET = {"model": "fixture", "select": "prompt", "responses": (
    script("EDGE-VB", text("Ready."), shell("echo \"the note says: $(cat /workspace/uploads/vm-note.txt)\""),
           text("Read it."))
    + script("EDGE-VA", shell("printf 'retired vm note' > /workspace/vm-note.txt && echo saved"),
             listing("Edge VB"), send("Edge VB", "Please read the note.", ["vm-note.txt"]), text("Asked.")))}


# --- what the checks read ---------------------------------------------------------------------------------------------

def kinds(stored):
    return [frame.get("event", {}).get("type") for frame in stored]


def user_turns(stored):
    return [frame["event"] for frame in stored if frame.get("event", {}).get("type") == "message.user"]


def origin_turns(stored, kind):
    return [turn for turn in user_turns(stored) if (turn.get("origin") or {}).get("kind") == kind]


def turn_text(turn):
    return json.dumps(turn.get("text", turn), ensure_ascii=False)


def ended(stored):
    return [frame["event"] for frame in stored if frame.get("event", {}).get("type") == "watcher.ended"]


def wait_for(probe, seconds, what):
    """`probe()`'s first truthy answer within `seconds` (polling every second), else a failure naming `what`."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        answer = probe()
        if answer:
            return answer
        time.sleep(1)
    raise AssertionError("{} within {} s".format(what, seconds))


def task(stack, title, first):
    conversation = stack.request("/api/v1/conversations", {"title": title, "model_route": "local"})["id"]
    stack.request(POST.format(conversation), {"text": first, "attachments": []})
    return conversation


def runs(stack, conversation, count, seconds=240):
    """Stored events once `count` runs completed; a failed run fails at once."""
    def done():
        stored = events(stack, conversation)
        assert "run.failed" not in kinds(stored), timeline(stored)
        return stored if kinds(stored).count("run.completed") >= count else None
    return wait_for(done, seconds, "{} completed runs of {}".format(count, conversation))


def watchers(stack, conversation):
    return stack.request("/api/v1/conversations/{}/watchers".format(conversation))["watchers"]


def stop(stack, conversation):
    stack.request("/api/v1/conversations/{}/watchers/stop".format(conversation), {})


def containers(stack, conversation, every=False):
    """The task's running sandbox containers (with `every`, stopped ones too)."""
    output = compose.command(["docker", "ps", "-q"] + (["-a"] if every else []) + [
        "--filter", "label=tqa.conversation=" + conversation], stack.env, capture=True).stdout
    return output.split()


def delete(stack, conversation):
    """The person's delete, under an idempotency key as every client sends one; answered 204."""
    request = urllib.request.Request(stack.origin + "/api/v1/conversations/" + conversation, method="DELETE",
                                     headers={"Origin": stack.origin, "Idempotency-Key": secrets.token_hex(16)})
    with stack.client.open(request, timeout=30) as response:
        assert response.status == 204, response.status


def started(stack, conversation, phrase, count=1):
    """Stored events once the first run ended and `count` watchers' starts are journaled (a start notice is journaled
    once the run that started it ends, RT-I-079)."""
    runs(stack, conversation, 1)
    return wait_for(lambda: (lambda s: s if kinds(s).count("watcher.started") >= count else None)(
        events(stack, conversation)), 60, "{}: {} watcher start(s)".format(phrase, count))


def say(case, words):
    print("{}: {}".format(case, words), flush=True)


# --- the cases --------------------------------------------------------------------------------------------------------

def three_and_a_fourth(stack):
    w = task(stack, "Edge W3", "EDGE-W3 start four watchers")
    stored = started(stack, w, "EDGE-W3", count=3)
    output = " ".join(result.get("content", "") for result in tool_results(stored))
    assert output.count("rc=0") == 3 and "rc=" in output.replace("rc=0", ""), output
    assert kinds(stored).count("watcher.started") == 3, timeline(stored)
    assert len(watchers(stack, w)) == 3, watchers(stack, w)
    stop(stack, w)
    stored = wait_for(lambda: (lambda s: s if len(ended(s)) >= 3 else None)(events(stack, w)), 60, "three ends")
    assert {item["reason"] for item in ended(stored)} == {"stopped_by_person"}, ended(stored)
    wait_for(lambda: not watchers(stack, w), 30, "an empty list after Stop")
    turns = len(user_turns(stored))
    time.sleep(20)
    assert len(user_turns(events(stack, w))) == turns, "a stopped watcher woke the task"
    say("SBX-F-043 EDGE-W3", "three watchers ran, the fourth was refused; Stop ended all three and nothing woke after")


def command_not_found(stack):
    w = task(stack, "Edge WX", "EDGE-WX watch a missing command")
    stored = runs(stack, w, 2)
    woken = origin_turns(stored, "watcher")
    assert woken and "exit status: 127" in turn_text(woken[-1]), user_turns(stored)
    assert "wasn't found" in turn_text(woken[-1]), woken[-1]
    assert [item["reason"] for item in ended(stored)] == ["exited"], ended(stored)
    say("SBX-F-043 EDGE-WX", "a command that isn't found woke the task once with status 127 and what it means")


def own_exit(stack):
    w = task(stack, "Edge WE", "EDGE-WE watch a command that ends")
    stored = wait_for(lambda: (lambda s: s if ended(s) and origin_turns(s, "watcher") and
                               kinds(s).count("run.completed") >= 2 else None)(events(stack, w)), 120, "the exit wake")
    said = " ".join(turn_text(turn) for turn in origin_turns(stored, "watcher"))
    for words in ("done-edge", "exit status: 3", "oops-edge"):
        assert words in said, (words, said)
    say("SBX-F-043 EDGE-WE", "a watcher that exits woke the task with its line, its status and its last stderr line")


def hourly_bound(stack):
    w = task(stack, "Edge WL", "EDGE-WL watch ticks")
    limited = "Your watchers woke this task {} times in the last hour".format(WAKES_PER_HOUR)
    stored = wait_for(lambda: (lambda s: s if any(limited in turn_text(t) for t in user_turns(s)) else None)(
        events(stack, w)), 150, "the hourly bound's notice")
    notices = [turn for turn in user_turns(stored) if limited in turn_text(turn)]
    assert len(notices) == 1, notices
    before = len(user_turns(stored))
    time.sleep(40)
    stored = events(stack, w)
    assert len(user_turns(stored)) == before, "a wake past the hourly bound: {}".format(user_turns(stored)[before:])
    assert watchers(stack, w), "the watcher still runs; only its wakes are dropped"
    stop(stack, w)
    say("SBX-F-043 EDGE-WL", "past {} wakes the task got one notice, then no wake for 40 s".format(WAKES_PER_HOUR))


def delete_while_watching(stack):
    w = task(stack, "Edge WD", "EDGE-WD watch then be deleted")
    started(stack, w, "EDGE-WD")
    assert containers(stack, w), "the watched task has a sandbox"
    delete(stack, w)
    wait_for(lambda: not containers(stack, w, every=True), 120, "no sandbox left after the delete")
    say("SBX-F-043 EDGE-WD", "deleting a task with a running watcher left no sandbox")


def gateway_recreated(stack):
    from stack import recreate_gateway
    w = task(stack, "Edge WG", "EDGE-WG watch across a restart")
    started(stack, w, "EDGE-WG")
    recreate_gateway(stack)
    assert watchers(stack, w), "the watcher is listed after the gateway was recreated"
    stored = wait_for(lambda: (lambda s: s if any("after-restart" in turn_text(t) for t in origin_turns(s, "watcher"))
                               else None)(events(stack, w)), 180, "the wake after the restart")
    wakes = [turn for turn in origin_turns(stored, "watcher") if "after-restart" in turn_text(turn)]
    assert len(wakes) == 1, wakes
    stop(stack, w)
    say("SBX-F-043 EDGE-WG", "a watcher kept running while the gateway was recreated and woke the task once after")


def told_and_restarted(stack, conversation, why, seconds):
    """GW-I-428 on the real stack: the task's next turn is its watcher's, saying its sandbox ended and why; the agent's
    run starts the watcher again, and the new sandbox lists it."""
    told = wait_for(lambda: [turn for turn in origin_turns(events(stack, conversation), "watcher")
                             if "its sandbox" in turn_text(turn)], seconds, "the turn saying the sandbox ended")
    assert len(told) == 1 and why in turn_text(told[0]) and "sleep 3600" in turn_text(told[0]), told
    runs(stack, conversation, 2, seconds=300)
    listed = wait_for(lambda: watchers(stack, conversation), 60, "the watcher started again in the new sandbox")
    assert len(listed) == 1 and "sleep 3600" in listed[0]["command"], listed
    return told[0]


def sandbox_killed(stack):
    w = task(stack, "Edge WK", "EDGE-WK watch then lose the sandbox")
    started(stack, w, "EDGE-WK")
    compose.command(["docker", "kill"] + containers(stack, w), stack.env, timeout=60)
    told_and_restarted(stack, w, "stopped unexpectedly", 120)
    stop(stack, w)
    say("SBX-F-043 EDGE-WK", "a killed sandbox's task was told its watcher stopped and why; its agent started it "
        "again in the new sandbox")


def restarted_without_it(stack):
    """The host restarted: the gateway comes back and the watched sandbox doesn't."""
    w = task(stack, "Edge WB", "EDGE-WB watch across a host restart")
    started(stack, w, "EDGE-WB")
    compose.command(stack.configuration + ["stop", "gateway"], stack.env, timeout=120)
    compose.command(["docker", "kill"] + containers(stack, w), stack.env, timeout=60)
    from stack import recreate_gateway
    recreate_gateway(stack)
    told_and_restarted(stack, w, "was gone when the gateway started again", 180)
    stop(stack, w)
    say("SBX-F-043 EDGE-WB", "after a restart without its sandbox the task was told its watcher stopped; its agent "
        "started it again")


def retired_after_stop(stack):
    w = task(stack, "Edge WR", "EDGE-WR watch past the idle limit")
    started(stack, w, "EDGE-WR")
    time.sleep(IDLE_SECONDS * 3)
    assert containers(stack, w) and watchers(stack, w), "kept past the idle limit while watching"
    stop(stack, w)
    wait_for(lambda: not containers(stack, w), IDLE_SECONDS * 6, "the sandbox retired after Stop")
    say("SBX-F-043 EDGE-WR", "a watched sandbox stayed past the idle limit and was retired after Stop ({} stopped "
        "container(s) left)".format(len(containers(stack, w, every=True))))


def fourth_in_a_row(stack):
    b = task(stack, "Edge HB", "EDGE-HB wait for messages")
    runs(stack, b, 1)
    a = task(stack, "Edge HA", "EDGE-HA start an exchange")
    stored_b = runs(stack, b, 3, seconds=300)
    # A's third run is the notice's (GW-I-471): read after it, so the turns below never depend on timing.
    stored_a = runs(stack, a, 3, seconds=120)
    # The refusal as 18.5.1 words it (GW-I-471): what the limit is, and not to send it again.
    refused = [result for result in tool_results(stored_b) if result.get("content", "").startswith(
        "hop_limit: not sent: tasks may send each other at most 3 messages in a row")]
    assert refused, tool_results(stored_b)
    assert [turn["origin"]["hop"] for turn in origin_turns(stored_b, "task")] == [1, 3], origin_turns(stored_b, "task")
    # The asker gets B's answer (hop 2), then one notice in the system's words from B instead of the refused fourth
    # message (GW-I-471, hop 4): why, and its own question quoted; never the refused message itself.
    turns_a = origin_turns(stored_a, "task")
    assert [turn["origin"]["hop"] for turn in turns_a] == [2, 4], turns_a
    assert "pong 1" in turn_text(turns_a[0]), turns_a[0]
    notice = turn_text(turns_a[1])
    for words in ("can't answer your last message", "at most 3 messages in a row", "This notice is the system's",
                  "ping 2"):
        assert words in notice, (words, notice)
    assert "pong 2" not in notice, notice
    time.sleep(10)
    later = origin_turns(events(stack, a), "task")
    assert len(later) == 2 and not any("pong 2" in turn_text(turn) for turn in later), \
        "the refused fourth message reached its target: {}".format(later)
    say("SBX-F-043 EDGE-HOP", "two tasks passed three messages; the fourth in a row was refused in words, and the "
        "asking task was told so once")


def missing_file(stack):
    b = task(stack, "Edge AB", "EDGE-AB wait")
    runs(stack, b, 1)
    a = task(stack, "Edge AT", "EDGE-AT send a file that isn't there")
    stored = runs(stack, a, 1)
    said = " ".join(result.get("content", "") for result in tool_results(stored))
    assert "missing-edge.txt" in said, tool_results(stored)
    time.sleep(10)
    assert not origin_turns(events(stack, b), "task"), "a refused send reached its target"
    say("SBX-F-043 EDGE-ATT", "a message with a missing file was refused naming it, and nothing reached the target")


def busy_target(stack):
    b = task(stack, "Edge BB", "EDGE-BB do something long")
    wait_for(lambda: "tool.start" in kinds(events(stack, b)), 120, "the busy task's long command")
    a = task(stack, "Edge BA", "EDGE-BA message the busy task")
    runs(stack, a, 1)
    queued = stack.request(POST.format(b) + "/queued")["items"]
    from_task = [item for item in queued if (item.get("origin") or {}).get("kind") == "task"]
    assert from_task and from_task[0]["origin"]["task"] == a, queued
    stored = runs(stack, b, 2, seconds=120)
    assert origin_turns(stored, "task"), user_turns(stored)
    say("SBX-F-043 EDGE-BUSY", "a message to a busy task waited, listed as the other task's, and was read after")


def deleted_target(stack):
    b = task(stack, "Edge DB", "EDGE-DB wait")
    runs(stack, b, 1)
    a = task(stack, "Edge DA", "EDGE-DA list then send")
    runs(stack, a, 1)
    delete(stack, b)
    stack.request(POST.format(a), {"text": "Send it now.", "attachments": []})
    stored = runs(stack, a, 2)
    said = " ".join(result.get("content", "") for result in tool_results(stored))
    assert "no such task of yours" in said, tool_results(stored)
    say("SBX-F-043 EDGE-DEL", "a message to a task deleted after the listing was refused in words")


def sender_bound(stack):
    b = task(stack, "Edge RB", "EDGE-RB take messages")
    runs(stack, b, 1)
    a = task(stack, "Edge RA", "EDGE-RA send four")
    stored = runs(stack, a, 1)
    results = [result.get("content", "") for result in tool_results(stored)][1:]
    assert [("Sent to task" in result) for result in results] == [True] * MESSAGES_PER_HOUR + [False], results
    wait_for(lambda: len(origin_turns(events(stack, b), "task")) >= MESSAGES_PER_HOUR, 120, "three messages read")
    time.sleep(10)
    assert len(origin_turns(events(stack, b), "task")) == MESSAGES_PER_HOUR, "a send past the hourly bound arrived"
    say("SBX-F-043 EDGE-RATE", "a task's fourth send in the hour was refused: {}".format(results[-1][:160]))


EDGE_CASES = (three_and_a_fourth, command_not_found, own_exit, hourly_bound, delete_while_watching, retired_after_stop,
              fourth_in_a_row, missing_file, busy_target, deleted_target, sender_bound, sandbox_killed,
              gateway_recreated, restarted_without_it)
ONLY = []


def edges(stack):
    stack.sign_in()
    for case in EDGE_CASES:
        if not ONLY or case.__name__ in ONLY:
            case(stack)


def lifetime(stack):
    """GW-I-605: a watcher runs until it is stopped, past the lifetime limit too; the lifetime counts from its end."""
    stack.sign_in()
    w = task(stack, "Edge LT", "EDGE-LT watch past the lifetime")
    started(stack, w, "EDGE-LT")
    first = containers(stack, w)
    # Past the lifetime and the grace a busy sandbox has after it.
    time.sleep(LIFETIME_SECONDS * 2 + 60)
    assert first and containers(stack, w) == first, "the lifetime ended a watched sandbox"
    assert watchers(stack, w) and not origin_turns(events(stack, w), "watcher"), "its watcher ended"
    stop(stack, w)
    wait_for(lambda: not containers(stack, w), LIFETIME_SECONDS + 120, "the sandbox retired a lifetime after Stop")
    say("SBX-F-043 EDGE-LT", "a watched sandbox outlived the lifetime limit, the same one, and was retired after Stop")


def vm_target(stack):
    stack.sign_in()
    b = task(stack, "Edge VB", "EDGE-VB wait for a note")
    runs(stack, b, 1, seconds=420)
    wait_for(lambda: not stack.vm_hosts(), IDLE_SECONDS * 8, "the target's microVM retired")
    a = task(stack, "Edge VA", "EDGE-VA send a note")
    stored_b = runs(stack, b, 2, seconds=420)
    read = [result for result in tool_results(stored_b) if "the note says: retired vm note" in result.get("content", "")]
    assert read, tool_results(stored_b)
    assert origin_turns(stored_b, "task")[0]["origin"]["task"] == a, origin_turns(stored_b, "task")
    say("SBX-F-043 EDGE-VM", "a message with a file started a retired microVM task, which read the file")


def main(which, only=()):
    """Runs a group, or all; `only` names `edges` cases to run alone (for example on images that predate a fix)."""
    unknown = sorted(set(only) - {case.__name__ for case in EDGE_CASES})
    if unknown:
        raise SystemExit("no such edges case: {}".format(", ".join(unknown)))
    ONLY[:] = only
    groups = {
        "edges": lambda: run("edges", EDGES, edges, sandbox_settings="idle_seconds={}\n".format(IDLE_SECONDS),
                             task_settings="watcher_wakes_per_hour={}\ntask_messages_per_hour={}\n".format(
                                 WAKES_PER_HOUR, MESSAGES_PER_HOUR), beside=True),
        "lifetime": lambda: run("lifetime", LIFETIME, lifetime, sandbox_settings="idle_seconds=3600\n"
                                "max_lifetime_seconds={}\n".format(LIFETIME_SECONDS), beside=True),
        "vm-target": lambda: run("vm-target", VM_TARGET, vm_target,
                                 sandbox_settings="idle_seconds={}\n".format(IDLE_SECONDS)),
    }
    for name in (groups if which == "all" else [which]):
        groups[name]()


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "all", sys.argv[2:])
