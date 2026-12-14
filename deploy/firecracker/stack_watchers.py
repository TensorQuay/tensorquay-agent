"""Watchers and task messages (ADR-0042) in microVMs, through the public API (SBX-F-042): a watcher started in the
guest wakes its task, keeps its sandbox past the idle limit and stops from the person's Stop; a task message with a
file goes from one microVM task to another, which reads it and answers. A case of deploy/firecracker/stack.py's
disposable installation, in its own file to keep stack.py within the line limit.

Run from the repository root, as stack.py's cases (the host must pass host-setup.sh --check):
    TQA_DOCKER_TESTS=1 TQA_VMM_IMAGE=<tqa-vmm image> TQA_FC_KERNEL_DIR=<kernel dir> python3 deploy/firecracker/stack_watchers.py
"""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from stack import events, run, timeline, tool_results, until  # noqa: E402


def reply(when, *parts):
    return {"when": when, "events": list(parts), "usage": {"prompt_tokens": 20, "completion_tokens": 10}}


def call(name, arguments):
    return {"type": "tool_call", "name": name, "split_into": 1, "arguments": arguments}


def text(words):
    return {"type": "text", "text": words}


VM_W, VM_S, VM_M = "VM-W a watcher wakes its task", "VM-S answers tasks", "VM-M asks the other task"
# ADR-0042 in microVMs (SBX-F-042): a watcher started in the guest wakes its task, keeps its sandbox past the idle
# limit and stops from the person's Stop; a task message with a file goes from one microVM task to another and its
# answer comes back. Replies by the phrase of each task's first message, then by turn.
WATCHERS = {"model": "fixture", "select": "prompt", "responses": [
    reply(VM_W, call("shell", {"command": "tqa-watch sh -c 'sleep 3; echo ping-from-vm; sleep 3600'; "
                                          "echo \"tqa-watch exit: $?\""})),
    reply(VM_W, text("Watching.")),
    reply(VM_W, text("Woken by the watcher.")),
    reply(VM_S, text("Ready for messages.")),
    reply(VM_S, call("shell", {"command": "echo \"the note says: $(cat /workspace/uploads/note.txt)\""})),
    reply(VM_S, call("list_tasks", {"title": None})),
    reply(VM_S, call("send_to_task", {"task_id": {"task_of": VM_M}, "text": "The note was read in a microVM.",
                                      "attachments": []})),
    reply(VM_S, text("Answered.")),
    reply(VM_M, call("shell", {"command": "printf 'oak chairs x3' > /workspace/note.txt && echo saved"})),
    reply(VM_M, call("list_tasks", {"title": None})),
    reply(VM_M, call("send_to_task", {"task_id": {"task_of": VM_S}, "text": "Please read the note.",
                                      "attachments": ["note.txt"]})),
    reply(VM_M, text("Asked.")),
    reply(VM_M, text("Got the answer."))]}
WATCH_IDLE_SECONDS = 30


def user_turns(stored):
    return [frame["event"] for frame in stored if frame.get("event", {}).get("type") == "message.user"]


def until_runs(stack, conversation, count, seconds=300):
    """Stored events once `count` runs completed (bounded); a failed run fails at once."""
    import time
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        stored = events(stack, conversation)
        kinds = [frame.get("event", {}).get("type") for frame in stored]
        assert "run.failed" not in kinds, timeline(stored)
        if kinds.count("run.completed") >= count:
            return stored
        time.sleep(1)
    raise AssertionError("{} runs not completed within {} s; last events: {}".format(
        count, seconds, timeline(events(stack, conversation))))


def watchers(stack):
    """SBX-F-042: watchers and task messages (ADR-0042) in microVMs, through the public API."""
    import time
    stack.sign_in()
    post = "/api/v1/conversations/{}/messages"
    # The watcher's task.
    w = stack.request("/api/v1/conversations", {"title": "VM watcher", "model_route": "local"})["id"]
    stack.request(post.format(w), {"text": VM_W, "attachments": []})
    stored = until_runs(stack, w, 2, seconds=420)
    kinds = [frame.get("event", {}).get("type") for frame in stored]
    assert "watcher.started" in kinds, timeline(stored)
    started = next(frame["event"] for frame in stored if frame["event"].get("type") == "watcher.started")
    woken = [turn for turn in user_turns(stored)[1:] if (turn.get("origin") or {}).get("kind") == "watcher"]
    assert woken, "a turn from the watcher: {}".format(user_turns(stored))
    assert "ping-from-vm" in json.dumps(woken[0]), woken[0]
    listed = stack.request("/api/v1/conversations/{}/watchers".format(w))["watchers"]
    assert [item["id"] for item in listed] == [started["watcher"]], listed
    print("SBX-F-042: a watcher started in the guest ({}) woke its task with its line".format(started["watcher"]),
          flush=True)
    # Two tasks message each other, the first with a file.
    s = stack.request("/api/v1/conversations", {"title": VM_S, "model_route": "local"})["id"]
    stack.request(post.format(s), {"text": VM_S, "attachments": []})
    until_runs(stack, s, 1)
    m = stack.request("/api/v1/conversations", {"title": VM_M, "model_route": "local"})["id"]
    stack.request(post.format(m), {"text": VM_M, "attachments": []})
    stored_m = until_runs(stack, m, 2, seconds=420)
    stored_s = until_runs(stack, s, 2, seconds=60)
    asked = [turn for turn in user_turns(stored_s)[1:] if (turn.get("origin") or {}).get("kind") == "task"]
    assert asked and asked[0]["origin"]["task"] == m and asked[0]["origin"]["hop"] == 1, user_turns(stored_s)
    read = [r for r in tool_results(stored_s) if "the note says:" in r.get("content", "")]
    assert read and "oak chairs x3" in read[0]["content"], tool_results(stored_s)
    answered = [turn for turn in user_turns(stored_m)[1:] if (turn.get("origin") or {}).get("kind") == "task"]
    assert answered and answered[0]["origin"]["task"] == s and answered[0]["origin"]["hop"] == 2, user_turns(stored_m)
    print("SBX-F-042: a task message with a file reached a microVM task, which read it and answered", flush=True)
    # Past the idle limit, the watcher's sandbox stays and the others are retired.
    hosts_before = set(stack.vm_hosts())
    assert len(hosts_before) == 3, hosts_before
    time.sleep(WATCH_IDLE_SECONDS * 3)
    hosts_after = set(stack.vm_hosts())
    assert len(hosts_after) == 1, "only the watcher's VM stays past the idle limit: {}".format(hosts_after)
    assert stack.request("/api/v1/conversations/{}/watchers".format(w))["watchers"], "the watcher still runs"
    print("SBX-F-042: past the idle limit only the watcher's microVM stayed", flush=True)
    # The person's Stop ends it.
    stack.request("/api/v1/conversations/{}/watchers/stop".format(w), {})
    stored = until(stack, w, ("watcher.ended",), seconds=60)
    ended = [frame["event"] for frame in stored if frame["event"].get("type") == "watcher.ended"]
    assert ended[-1]["watcher"] == started["watcher"], ended
    deadline = time.monotonic() + 30
    while stack.request("/api/v1/conversations/{}/watchers".format(w))["watchers"] and time.monotonic() < deadline:
        time.sleep(1)
    assert not stack.request("/api/v1/conversations/{}/watchers".format(w))["watchers"], "no watcher after Stop"
    print("SBX-F-042: Stop watchers ended it ({})".format(ended[-1].get("reason")), flush=True)


def main():
    run("watchers", WATCHERS, watchers, sandbox_settings="idle_seconds={}\n".format(WATCH_IDLE_SECONDS))


if __name__ == "__main__":
    main()
