"""Stories of people with microVMs, each from its beginning to its end, through the public API; cases of
deploy/firecracker/stack.py's disposable installation, in their own file to keep stack.py within the line limit.

SBX-F-048 (`room-again`): a task fills its workspace's disk and frees it again. Its microVM then ends, and the next one
starts a watcher. What the watcher prints must wake the task, as before the disk was full: the disk has room. The
gateway counts how much of the disk's image was ever used, which freeing doesn't lower, so it takes the workspace for
full from then on and drops the watcher's report. With TQA_NEXT_GATEWAY_IMAGE set (`room-again-upgraded`), the gateway
is replaced by that image while the microVM with the full disk still runs, as an upgrade does, and the microVM stays.

SBX-F-050 (`mid-run`): the gateway is replaced by TQA_NEXT_GATEWAY_IMAGE while one microVM task runs a command of two
minutes and another has a watcher running. Both microVMs stay, the command runs once to its end, its run completes, and
the watcher wakes its task afterwards.

SBX-F-052 (`mid-answer`): the gateway is replaced by TQA_NEXT_GATEWAY_IMAGE while the model writes an answer to one
microVM task and hasn't begun one to another. Both microVMs stay, and each task ends its run with its whole answer.

SBX-F-051 (`team-copy`): an agent whose microVM's disk was full once, and has room again, starts a helper with a copy of
its files. The helper finds them in a microVM of its own, and its file comes back with its report. In a second round, which
the person's follow-up opens, the lead brings it back: the file that it never reported is still in its copy.

SBX-F-053 (`gives-place`): two places, both taken by a lead at work and its helper, which waits for the lead, and another
task of the person's. The helper gives its place, the other task runs, and when the lead writes, the helper is woken in a
microVM of its own again, with its files, and every run ends.

SBX-F-049 (`own-image`, `own-image-alone`): an administrator builds an image of their own from Minimal, adds it as an
environment and runs a task in it in a microVM. `own-image` is an installation with microVMs beside Docker, `own-image-
alone` one of microVMs only, where the image's check needs the VM disk that the gateway builds meanwhile. Nobody runs a
script on the host.

Run from the repository root, as stack.py's cases (the host must pass host-setup.sh --check):
    TQA_DOCKER_TESTS=1 TQA_VMM_IMAGE=<tqa-vmm image> TQA_FC_KERNEL_DIR=<kernel dir> \\
        python3 deploy/firecracker/stack_stories.py room-again|room-again-upgraded|mid-run|mid-answer|team-copy|disk-full|longest-life|blocked|gives-place|own-image|own-image-alone
"""
import json
import os
from pathlib import Path
import secrets
import sys
import tempfile
import time
import urllib.error
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))
from stack import (backend_view, compose, completed_runs, events, image_id, rootfs_states, run,  # noqa: E402
                   template_image, tool_results, until)
from stack_watchers import call, reply, text, until_runs, user_turns  # noqa: E402

POST = "/api/v1/conversations/{}/messages"

# --- SBX-F-048 -----------------------------------------------------------------------------------------------------------
ROOM = "VM-R fill the disk and make room again"
QUOTA = 64 << 20
IDLE_SECONDS = 30
# Long enough that the microVM still runs when its gateway has been replaced.
UPGRADE_IDLE_SECONDS = 90
# Filled again after a sync, as SBX-C-015 does: ext4 gives back what it had reserved once the data is on the disk.
FILL = ("dd if=/dev/zero of=fill bs=1M count=512 2>/dev/null; sync; dd if=/dev/zero of=rest bs=4k 2>/dev/null; sync; "
        "echo \"full: $(df --output=pcent /workspace | tail -1)\"; rm -f fill rest; sync; "
        "echo \"freed: $(df --output=pcent /workspace | tail -1)\"")
ROOM_AGAIN = {"model": "fixture", "select": "prompt", "responses": [
    reply(ROOM, call("shell", {"command": FILL})),
    reply(ROOM, text("There is room again.")),
    reply(ROOM, call("shell", {"command": "tqa-watch sh -c 'sleep 5; echo heard-after-full; sleep 3600'"})),
    reply(ROOM, text("Watching.")),
    reply(ROOM, text("Woken by the watcher."))]}


def woken_by_watcher(stored):
    return [turn for turn in user_turns(stored) if (turn.get("origin") or {}).get("kind") == "watcher"]


def workspace_of(stack, conversation):
    identity = stack.request("/api/v1/conversations/" + conversation)["workspace_id"]
    return stack.request("/api/v1/workspaces/" + identity)


def upgraded(stack):
    """The gateway replaced as an upgrade does it: another image, then `up` for the whole installation, with nothing
    forced. Then a fresh sign-in. Returns when the new one began and when it was ready."""
    before = gateway_container(stack)
    stack.env["TQA_GATEWAY_IMAGE"] = image_id(os.environ["TQA_NEXT_GATEWAY_IMAGE"], stack.env)
    began = time.monotonic()
    compose.command(stack.configuration + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "120"], stack.env,
                    timeout=240)
    after = gateway_container(stack)
    assert after[0] != before[0] and after[1] == stack.env["TQA_GATEWAY_IMAGE"] != before[1], (before, after)
    stack.client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor())
    stack.request("/api/v1/auth/login", {"email": "firecracker@example.invalid",
                                         "password": stack.env["TQA_STACK_PASSWORD"]})
    print("the gateway was replaced in {:.0f} s: {} -> {}".format(time.monotonic() - began, before[1][7:19],
                                                                 after[1][7:19]), flush=True)


def gateway_container(stack):
    identity = compose.command(stack.configuration + ["ps", "-q", "gateway"], stack.env, capture=True).stdout.strip()
    return compose.command(["docker", "inspect", "-f", "{{.Id}} {{.Image}}", identity], stack.env,
                           capture=True).stdout.split()


def gone(stack, seconds=240):
    deadline = time.monotonic() + seconds
    while stack.vm_hosts():
        assert time.monotonic() < deadline, "the idle microVM never ended"
        time.sleep(2)


def room_again(stack, upgrade=False):
    """SBX-F-048: a disk that was full and has room again keeps no watcher silent."""
    stack.sign_in()
    task = stack.request("/api/v1/conversations", {"title": "Room again", "model_route": "local"})["id"]
    stack.request(POST.format(task), {"text": ROOM, "attachments": []})
    said = tool_results(until_runs(stack, task, 1, seconds=420))[-1]["content"]
    print("SBX-F-048: in the microVM: " + said.strip().replace("\n", " | "), flush=True)
    freed = int(said.rsplit("freed:", 1)[1].strip().split("%")[0])
    assert "full: 100%" in said.replace("  ", " ") and freed < 20, "the disk was full and has room again: " + said
    if upgrade:
        hosts = stack.vm_hosts()
        assert len(hosts) == 1 and workspace_of(stack, task).get("size_bytes") is None, "its microVM runs, unmeasured"
        upgraded(stack)
        assert stack.vm_hosts() == hosts, "the microVM stays through the gateway's replacement"
    # The size is taken when the microVM ends.
    gone(stack)
    deadline = time.monotonic() + 60
    while (workspace := workspace_of(stack, task)).get("size_bytes") is None and time.monotonic() < deadline:
        time.sleep(1)
    print("SBX-F-048: the gateway counts {} of {} bytes".format(workspace.get("size_bytes"), workspace.get("quota_bytes")),
          flush=True)
    assert workspace["size_bytes"] > (workspace.get("quota_bytes") or QUOTA), "a size past the quota: {}".format(workspace)
    stack.request(POST.format(task), {"text": "Watch for me.", "attachments": []})
    until_runs(stack, task, 2, seconds=420)
    stored = until_runs(stack, task, 3, seconds=90)
    woken = woken_by_watcher(stored)
    assert woken and "heard-after-full" in json.dumps(woken[0]), user_turns(stored)
    print("SBX-F-048: a watcher woke its task on a disk that had been full", flush=True)


# --- SBX-F-050 -----------------------------------------------------------------------------------------------------------
BUSY, HEARD = "VM-B a command of two minutes", "VM-H watch across the replacement"
MID_RUN = {"model": "fixture", "select": "prompt", "responses": [
    reply(BUSY, call("shell", {"command": "echo began >> times; for n in $(seq 120); do sleep 1; echo $n > second; done; "
                                          "echo \"times begun: $(wc -l < times), last second: $(cat second)\"",
                               "timeout_ms": 240000})),
    reply(BUSY, text("Done.")),
    reply(HEARD, call("shell", {"command": "tqa-watch sh -c 'sleep 150; echo heard-after-replacement; sleep 3600'"})),
    reply(HEARD, text("Watching.")),
    reply(HEARD, text("Woken by the watcher."))]}


def mid_run(stack):
    """SBX-F-050: the gateway replaced while a command and a watcher run in microVMs."""
    stack.sign_in()
    heard = stack.request("/api/v1/conversations", {"title": "Heard", "model_route": "local"})["id"]
    stack.request(POST.format(heard), {"text": HEARD, "attachments": []})
    until_runs(stack, heard, 1, seconds=420)
    busy = stack.request("/api/v1/conversations", {"title": "Busy", "model_route": "local"})["id"]
    stack.request(POST.format(busy), {"text": BUSY, "attachments": []})
    until(stack, busy, ("tool.call",), seconds=240)
    time.sleep(15)
    hosts = sorted(stack.vm_hosts())
    assert len(hosts) == 2 and not tool_results(events(stack, busy)), "both microVMs run, and the command: {}".format(hosts)
    upgraded(stack)
    assert not tool_results(events(stack, busy)), "the command still ran when the new gateway was ready"
    # On a host where the second microVM starts slowly, the watcher may be done before the replacement: that shows nothing.
    assert not woken_by_watcher(events(stack, heard)), "the watcher still waited when the new gateway was ready"
    assert sorted(stack.vm_hosts()) == hosts, "both microVMs stay through the gateway's replacement"
    stored = until_runs(stack, busy, 1, seconds=300)
    results = tool_results(stored)
    kinds = [frame["event"]["type"] for frame in stored if frame.get("event", {}).get("type", "").startswith("run.")]
    print("SBX-F-050: the command said: {} ({})".format(results[-1]["content"].strip(), " ".join(kinds)), flush=True)
    assert len(results) == 1 and "times begun: 1, last second: 120" in results[0]["content"], results
    stored = until_runs(stack, heard, 2, seconds=240)
    woken = woken_by_watcher(stored)
    assert len(woken) == 1 and "heard-after-replacement" in json.dumps(woken[0]), user_turns(stored)
    assert set(hosts) >= set(stack.vm_hosts()), "no other microVM took over"
    print("SBX-F-050: both microVMs stayed, the command ran once to its end, and the watcher woke its task", flush=True)


# --- SBX-F-052 -----------------------------------------------------------------------------------------------------------
WRITES, THINKS = "VM-A write a long answer", "VM-Q think before you answer"
PIECES = ["part-{} ".format(number) for number in range(1, 61)]
MID_ANSWER = {"model": "fixture", "select": "prompt", "responses": [
    dict(reply(WRITES, *[text(piece) for piece in PIECES]), delay_ms=1000),
    dict(reply(THINKS, text("Thought it over.")), wait_ms=60000)]}


def answer(stored):
    """What the run's last attempt wrote: a retry begins the answer again."""
    said = []
    for frame in stored:
        event = frame.get("event", {})
        if event.get("type") in ("provider.retry", "step.started", "run.resumed"):
            said = []
        elif event.get("type") == "text.delta":
            said.append(event["text"])
    return "".join(said)


def mid_answer(stack):
    """SBX-F-052: the gateway replaced while the model answers."""
    stack.sign_in()
    tasks = {}
    for name in (WRITES, THINKS):
        tasks[name] = stack.request("/api/v1/conversations", {"title": name, "model_route": "local"})["id"]
        stack.request(POST.format(tasks[name]), {"text": name, "attachments": []})
        until(stack, tasks[name], ("step.started",), seconds=240)
    until(stack, tasks[WRITES], ("text.delta",), seconds=60)
    hosts = sorted(stack.vm_hosts())
    before = answer(events(stack, tasks[WRITES]))
    assert len(hosts) == 2 and before != "".join(PIECES), (hosts, before)
    upgraded(stack)
    print("SBX-F-052: replaced after {} of {} parts were written".format(len(before.split()), len(PIECES)), flush=True)
    for name, whole in ((WRITES, "".join(PIECES)), (THINKS, "Thought it over.")):
        deadline = time.monotonic() + 420
        kinds, stored = set(), []
        while not kinds & {"run.completed", "run.failed", "run.cancelled"}:
            assert time.monotonic() < deadline, "{}: no end".format(name)
            time.sleep(1)
            stored = events(stack, tasks[name])
            kinds = {frame.get("event", {}).get("type") for frame in stored}
        told = [{key: value for key, value in frame["event"].items() if key != "provider_message"} for frame in stored
                if frame.get("event", {}).get("type", "").startswith(("run.", "provider.", "step."))]
        print("SBX-F-052: {}: {}".format(name, json.dumps(told)[:1500]), flush=True)
        assert told[-1]["type"] == "run.completed", "{} ended {}".format(name, told[-1])
        assert answer(stored).strip() == whole.strip(), "{} answered: {}".format(name, answer(stored))
    assert sorted(stack.vm_hosts()) == hosts, "both microVMs stay"
    print("SBX-F-052: both microVMs stayed, and each task has its whole answer", flush=True)


# --- SBX-F-051 -----------------------------------------------------------------------------------------------------------
TEAM, HELPER = "VM-T fill the disk, then share the work", "copy-reader"
TEAM_COPY = {"model": "fixture", "select": "prompt", "responses": [
    reply(TEAM, call("shell", {"command": "echo from-the-lead > marker; " + FILL, "timeout_ms": 240000})),
    reply(TEAM, call("start_member", {"role": HELPER, "workspace": "own_copy", "profile": None, "brief": {
        "objective": "Read marker and write result.md.", "output": "result.md, reported to the lead.", "sources": None,
        "boundaries": "Don't edit the lead's files."}})),
    *[reply(TEAM, call("read_reports", {"wait": 30, "limit": None})) for _ in range(4)],
    reply(TEAM, call("done", {"summary": "The helper reported."})),
    reply(TEAM, text("Done.")),
    reply(TEAM, call("start_member", {"role": HELPER, "workspace": "own_copy", "profile": None, "files": "keep", "brief": {
        "objective": "Read what you kept.", "output": "One line to the lead.", "sources": None,
        "boundaries": "Don't edit anything."}})),
    *[reply(TEAM, call("read_reports", {"wait": 30, "limit": None})) for _ in range(4)],
    reply(TEAM, call("done", {"summary": "The helper reported again."})),
    reply(TEAM, text("Done again.")),
    reply("You are " + HELPER, call("shell", {"command": "echo \"found: $(cat marker), kernel $(uname -r)\" > result.md; "
                                                         "cat result.md; echo not-reported > kept.md"})),
    reply("You are " + HELPER, call("send_to_lead", {"type": "report", "text": "Wrote result.md.",
                                                     "files": ["result.md"]})),
    reply("You are " + HELPER, text("Reported.")),
    reply("You are " + HELPER, call("shell", {"command": "echo \"kept: $(cat kept.md)\""})),
    reply("You are " + HELPER, call("send_to_lead", {"type": "report", "text": "Still there.", "files": None})),
    reply("You are " + HELPER, text("Reported again."))]}


def ended(stack, task, rounds, seconds=600):
    """The task's team once its round `rounds` ended."""
    deadline, team = time.monotonic() + seconds, {}
    while (team.get("round"), team.get("state")) != (rounds, "ended"):
        assert time.monotonic() < deadline, "round {} never ended: {}".format(rounds, team)
        time.sleep(2)
        try:
            team = stack.request("/api/v1/conversations/{}/team".format(task))
        except urllib.error.HTTPError as error:
            assert error.code == 404, error
    return team


def team_copy(stack):
    """SBX-F-051: a helper gets its copy of a disk that had been full."""
    stack.sign_in()
    task = stack.request("/api/v1/conversations", {"title": "Team", "model_route": "local"})["id"]
    stack.request(POST.format(task), {"text": TEAM, "attachments": []})
    team = ended(stack, task, 1)
    print("SBX-F-051: in the lead's microVM: " + tool_results(events(stack, task))[0]["content"].replace("\n", " | "),
          flush=True)
    said = stack.request("/api/v1/conversations/{}/team/messages?after=0&limit=200".format(task))["items"]
    print("SBX-F-051: the team's messages: " + json.dumps([(item["type"], item.get("text")) for item in said])[:900],
          flush=True)
    helper = team["helpers"][0]["conversation"]
    assert helper, "the helper never had a task of its own: {}".format(team["helpers"])
    found = tool_results(events(stack, helper))
    assert found and "found: from-the-lead, kernel 6.18" in found[0]["content"], found
    assert [item for item in said if item["type"] == "report"], "no report"
    print("SBX-F-051: the helper found its lead's files in a microVM of its own, and reported", flush=True)
    until_runs(stack, task, 1, seconds=120)
    stack.request(POST.format(task), {"text": "And once more, please.", "attachments": []})
    ended(stack, task, 2)
    found = [result["content"].strip() for result in tool_results(events(stack, helper))]
    assert "kept: not-reported" in found, "the helper's own file is gone: {}".format(found)
    print("SBX-F-051: brought back in round 2, the helper still has the file it never reported", flush=True)


# --- SBX-F-053 -----------------------------------------------------------------------------------------------------------
LEADS, WAITS, OTHER = "VM-L lead while others wait", "place-giver", "VM-O another task of mine"
BOOT = "echo \"boot $(cat /proc/sys/kernel/random/boot_id)\""
HELD_SECONDS = 150
GIVES_PLACE = {"model": "fixture", "select": "prompt", "responses": [
    reply(LEADS, call("start_member", {"role": WAITS, "workspace": "own_copy", "profile": None, "brief": {
        "objective": "Write place.md, then wait for my word.", "output": "One line to the lead.", "sources": None,
        "boundaries": "Don't edit the lead's files."}})),
    reply(LEADS, call("shell", {"command": "sleep {}; echo held".format(HELD_SECONDS), "timeout_ms": 240000})),
    reply(LEADS, call("ask_all", {"text": "What does place.md say?"})),
    # As ask_all tells it, the lead ends its turn: its place is free for the helper, whose report wakes it.
    reply(LEADS, text("Asked; I wait for the report.")),
    reply(LEADS, call("read_reports", {"wait": 0, "limit": None})),
    reply(LEADS, call("done", {"summary": "Heard."})),
    reply(LEADS, text("Done.")),
    reply("You are " + WAITS, call("shell", {"command": "echo mine > place.md; " + BOOT})),
    reply("You are " + WAITS, call("wait_for_lead", {"wait": 30, "limit": None})),
    reply("You are " + WAITS, text("Waiting for the lead.")),
    reply("You are " + WAITS, call("wait_for_lead", {"wait": 30, "limit": None})),
    reply("You are " + WAITS, call("shell", {"command": "echo \"place.md: $(cat place.md)\"; " + BOOT})),
    reply("You are " + WAITS, call("send_to_lead", {"type": "report", "text": "It says mine.", "files": None})),
    reply("You are " + WAITS, text("Reported.")),
    reply(OTHER, call("shell", {"command": "uname -r"})),
    reply(OTHER, text("The other task is done."))]}


def gives_place(stack):
    """SBX-F-053: a helper that waits gives its place, and gets one again when its lead writes."""
    stack.sign_in()
    leading = stack.request("/api/v1/conversations", {"title": "Lead", "model_route": "local"})["id"]
    stack.request(POST.format(leading), {"text": LEADS, "attachments": []})
    deadline, helper = time.monotonic() + 300, None
    while helper is None or not tool_results(events(stack, helper)):
        assert time.monotonic() < deadline, "the helper never worked"
        time.sleep(1)
        try:
            helpers = stack.request("/api/v1/conversations/{}/team".format(leading))["helpers"]
        except urllib.error.HTTPError as error:
            assert error.code == 404, error
            continue
        helper = helpers[0]["conversation"] if helpers else None
    first = tool_results(events(stack, helper))[0]["content"]
    assert len(stack.vm_hosts()) == 2, "both places are taken: {}".format(stack.vm_hosts())
    other = stack.request("/api/v1/conversations", {"title": "Other", "model_route": "local"})["id"]
    stack.request(POST.format(other), {"text": OTHER, "attachments": []})
    until_runs(stack, other, 1, seconds=HELD_SECONDS)
    held = [result["content"].strip() for result in tool_results(events(stack, leading))]
    assert "held" not in held, "the other task ran only once the lead was done: no place was given"
    print("SBX-F-053: the waiting helper gave its place, and the other task ran", flush=True)
    team = ended(stack, leading, 1)
    assert team["stop_reason"] == "done", team
    # Its first run ended when it had asked; the second is the one the report woke.
    until_runs(stack, leading, 2, seconds=120)
    again = [result["content"] for result in tool_results(until_runs(stack, helper, 2, seconds=120))
             if "place.md: mine" in result["content"]]
    boots = [text_.rsplit("boot ", 1)[1].strip() for text_ in [first] + again[:1]]
    assert len(boots) == 2 and boots[0] != boots[1], "woken in a microVM of its own again, with its files: {}".format(boots)
    print("SBX-F-053: its lead's word woke the helper in a new microVM with its files, and every run ended", flush=True)


# --- SBX-F-049 -----------------------------------------------------------------------------------------------------------
OWN = "office-tools"
GREETING = "Hello from the office image " + secrets.token_hex(4)
GREET = "VM-G greet me"
OWN_IMAGE = {"model": "fixture", "select": "prompt", "responses": [
    reply(GREET, call("shell", {"command": "office-greeting && uname -r"})),
    reply(GREET, text("Done."))]}


def built_from(stack, base):
    """The administrator's own image: Minimal with one program more. Returns its ID and its tag; the caller removes it."""
    context = stack.directory.parent / "own-image"
    context.mkdir()
    tag = "tqa-sbx-f-049:" + secrets.token_hex(6)
    compose.command(["docker", "image", "tag", base, tag + "-base"], stack.env)
    try:
        (context / "office-greeting").write_text("#!/bin/sh\necho '{}'\n".format(GREETING))
        (context / "Dockerfile").write_text(
            "FROM {}-base\nUSER 0:0\nCOPY office-greeting /usr/local/bin/office-greeting\n"
            "RUN chmod 0755 /usr/local/bin/office-greeting\nUSER 1000:1000\n".format(tag))
        compose.command(["docker", "build", "-q", "--network", "none", "-t", tag, str(context)], stack.env, capture=True,
                        timeout=300)
    finally:
        compose.command(["docker", "image", "rm", tag + "-base"], stack.env)
    own = image_id(tag, stack.env)
    # Declared for the sandbox image guard (`compose.retire`), as stack.newer_build does.
    declared = [image for image in stack.env.get("TQA_BUILT_IMAGES", "").split(",") if image]
    stack.env["TQA_BUILT_IMAGES"] = ",".join(sorted(set(declared) | {own}))
    return own, tag


def template(stack, name):
    return next(item for item in stack.request("/api/v1/admin/templates")["items"] if item["name"] == name)


def minimal_ready(stack, seconds=600):
    deadline = time.monotonic() + seconds
    while (check := template(stack, "minimal")["check"])["state"] != "verified":
        assert time.monotonic() < deadline, "Minimal was never verified: {}".format(check)
        time.sleep(3)


def verified(stack, name, seconds=900):
    """What an administrator does with a refused environment by the page's words: check it again after a while. Returns
    the states and reasons it went through."""
    deadline, seen = time.monotonic() + seconds, []
    while True:
        check = template(stack, name)["check"]
        said = check["state"] + (" ({})".format(check["reason"]) if check.get("reason") else "")
        if not seen or seen[-1] != said:
            seen.append(said)
        if check["state"] == "verified":
            return seen
        assert time.monotonic() < deadline, "the environment went " + " -> ".join(seen)
        if check["state"] == "refused":
            assert check["reason"] == "rootfs_missing", "refused for another reason: " + " -> ".join(seen)
            time.sleep(15)
            stack.request("/api/v1/admin/templates/{}/check".format(name), method="POST")
        time.sleep(3)


def own_image(stack):
    """SBX-F-049: an administrator's own image, from the list of the host's images to a task in a microVM."""
    stack.sign_in()
    minimal_ready(stack)
    if stack.beside:
        view = stack.request("/api/v1/admin/sandbox-backend")
        assert view["firecracker"] == {"ready": True, "reason": None}, view
        stack.request("/api/v1/admin/sandbox-backend", {"default": "firecracker", "version": view["version"]},
                      method="PUT")
        backend_view(stack)
    own, tag = built_from(stack, template_image(stack, "minimal"))
    try:
        offered = stack.request("/api/v1/admin/environment-images")["items"]
        found = next((item for item in offered if item["id"] == own), None)
        assert found and found["runtime"] == "current", "the page's list of the host's images: {}".format(found)
        stack.request("/api/v1/admin/templates/" + OWN, {
            "display_name": "Office tools", "description": None, "image": own, "capabilities": ["shell", "python"],
            "enabled": True}, method="PUT")
        went = verified(stack, OWN)
        disk = rootfs_states(stack, OWN)
        assert disk[-1] == "ready", "its VM disk went {}".format(" -> ".join(disk))
        task = stack.request("/api/v1/conversations", {"title": "Office", "model_route": "local", "template": OWN})["id"]
        stack.request(POST.format(task), {"text": GREET, "attachments": []})
        said = tool_results(completed_runs(stack, task, 1, seconds=420))[-1]["content"]
        assert GREETING in said and "\n6.18" in "\n" + said, "not its program, or not a microVM: " + said
        assert len(stack.vm_hosts()) == 1, stack.vm_hosts()
    finally:
        compose.command(["docker", "image", "rm", "--force", tag], stack.env)
    print("SBX-F-049 ({}): an own image was added as an environment ({}), its VM disk was built by the gateway ({}), and "
          "a task ran its program in a microVM".format("beside Docker" if stack.beside else "microVMs only",
                                                      " -> ".join(went), " -> ".join(disk)), flush=True)


# --- E2E-VM-014 ----------------------------------------------------------------------------------------------------------
FULL, COPY = "VM-D fill the disk with my work", "VM-C read the copy"
# The disk stays full: the last command fails for it. Filled again after a sync, as FILL.
FILL_UP = ("echo 'the only copy' > notes.txt; dd if=/dev/zero of=big bs=1M count=512 2>/dev/null; sync; "
           "dd if=/dev/zero of=rest bs=4k 2>/dev/null; sync; dd if=/dev/zero of=last bs=4k count=64")
WRITE = {"path": "more.txt", "content": "more " * 2000}
DISK_FULL = {"model": "fixture", "select": "prompt", "responses": [
    reply(FULL, call("shell", {"command": FILL_UP})), reply(FULL, call("write_file", WRITE)), reply(FULL, text("It is full.")),
    # The next message, in the same microVM.
    reply(FULL, call("write_file", WRITE)), reply(FULL, text("It still is.")),
    # Then in a new microVM, which starts on the full disk.
    reply(FULL, call("shell", {"command": "cat notes.txt; rm -f big rest last; sync; df --output=pcent /workspace | tail -1"})),
    reply(FULL, call("write_file", WRITE)), reply(FULL, text("There is room again.")),
    reply(COPY, call("shell", {"command": "cat notes.txt"})), reply(COPY, text("Read."))]}
SAID = "The workspace is full. Ask the agent to delete what you don't need."


def disk_full(stack):
    """E2E-VM-014: a microVM's disk is full, for good: what the person reads, and that nothing of theirs is stuck in it."""
    from sandboxes_stack import Person, browse  # noqa: PLC0415  (the page as a person reads it)
    stack.sign_in()
    stack.command = lambda args: compose.command(args, stack.env, capture=True).stdout.strip()
    person = Person(stack)
    person.client = stack.client
    out = Path(os.environ.get("TQA_WEB_EVIDENCE_DIR") or tempfile.mkdtemp(prefix="e2e-vm-014-"))
    out.mkdir(parents=True, exist_ok=True)
    task = stack.request("/api/v1/conversations", {"title": "Full disk", "model_route": "local"})["id"]

    def ask(words, count):
        stack.request(POST.format(task), {"text": words, "attachments": []})
        stored = until_runs(stack, task, count, seconds=420)
        for result in tool_results(stored)[told:]:
            print("E2E-VM-014: the agent was told: {}".format(result["content"].strip()[-300:]), flush=True)
        return stored
    told = 0
    stored = ask(FULL, 1)
    full = [frame for frame in stored if frame.get("event", {}).get("type") == "workspace.full"]
    print("E2E-VM-014: {} notice(s) that the workspace is full".format(len(full)), flush=True)
    for width, words in browse(person, out, "read", path="/c/" + task, name="1-full")["texts"].items():
        print("--- the page at {}:\n{}".format(width, words[-1200:]), flush=True)
        assert SAID in words, "the page at {} doesn't say that the workspace is full".format(width)
    told = len(tool_results(stored))
    told = len(tool_results(ask("Go on.", 2)))
    # A copy of a full workspace, and a task on it.
    source = workspace_of(stack, task)["id"]
    copy = stack.request("/api/v1/workspaces/{}/fork".format(source), {"name": "Copy of the full one"})["id"]
    deadline = time.monotonic() + 240
    while (state := stack.request("/api/v1/workspaces/" + copy)["state"]) == "forking":
        assert time.monotonic() < deadline, "the copy was never made"
        time.sleep(1)
    print("E2E-VM-014: the copy is {}".format(state), flush=True)
    assert state == "ready", state
    other = stack.request("/api/v1/conversations", {"title": "On the copy", "model_route": "local", "workspace_id": copy})["id"]
    stack.request(POST.format(other), {"text": COPY, "attachments": []})
    assert "the only copy" in tool_results(until_runs(stack, other, 1, seconds=420))[0]["content"], "the copy lacks the notes"
    # Its microVM ends, and the next one starts on the full disk.
    gone(stack)
    stored = ask("Make room: delete what is big.", 3)
    results = tool_results(stored)
    assert "the only copy" in results[told]["content"], results[told]
    assert int(results[told]["content"].strip().split()[-1].rstrip("%")) < 20, results[told]
    kinds = [frame["event"].get("status") for frame in stored if frame.get("event", {}).get("type") == "tool.end"]
    print("E2E-VM-014: the calls ended: {}".format(" ".join(kinds)), flush=True)
    assert kinds == ["error"] * 3 + ["ok"] * 2, kinds
    browse(person, out, "read", path="/c/" + task, name="2-room-again")
    print("E2E-VM-014: the page said that the workspace is full; it could be copied, and a new microVM started on it and made "
          "room", flush=True)


# --- E2E-VM-015 ----------------------------------------------------------------------------------------------------------
LONGEST = "VM-L work past the longest life"
LIFETIME_SECONDS = 60
# Longer than the lifetime and the two minutes that a busy environment gets to finish.
WORK_SECONDS = 400
LONGEST_LIFE = {"model": "fixture", "select": "prompt", "responses": [
    reply(LONGEST, call("shell", {"command": "echo workspace > notes.txt; echo home > ~/notes.txt; echo temporary > /tmp/notes.txt; "
                                            "cat /proc/sys/kernel/random/boot_id"})),
    reply(LONGEST, call("shell", {"command": "echo begun >> work.txt; sleep {}; echo ended >> work.txt".format(WORK_SECONDS),
                                  "timeout_ms": 600000})),
    reply(LONGEST, call("shell", {"command": "cat work.txt notes.txt; echo \"home: $(cat ~/notes.txt 2>&1)\"; "
                                            "echo \"tmp: $(cat /tmp/notes.txt 2>&1)\"; cat /proc/sys/kernel/random/boot_id"})),
    reply(LONGEST, text("The work went on in a new environment.")),
    reply(LONGEST, text("The message that waited is answered."))]}


def longest_life(stack):
    """E2E-VM-015: a microVM reaches its longest life while its task works."""
    from sandboxes_stack import Person, browse  # noqa: PLC0415  (the page as a person reads it)
    stack.command = lambda args: compose.command(args, stack.env, capture=True).stdout.strip()
    stack.sign_in()
    person = Person(stack)
    person.client = stack.client
    task = stack.request("/api/v1/conversations", {"title": "Longest life", "model_route": "local"})["id"]
    stack.request(POST.format(task), {"text": LONGEST, "attachments": []})
    until(stack, task, ("tool.result",), seconds=420)
    first, began = sorted(stack.vm_hosts()), time.monotonic()
    stack.request(POST.format(task), {"text": "And this one waits.", "attachments": []})
    while sorted(stack.vm_hosts()) == first:
        assert time.monotonic() - began < LIFETIME_SECONDS + 120 + 90, "the microVM outlived its longest life"
        time.sleep(1)
    print("E2E-VM-015: the first microVM went {:.0f} s after its first command".format(time.monotonic() - began), flush=True)
    stored = until_runs(stack, task, 2, seconds=420)
    kinds = [frame["event"]["type"] for frame in stored if frame.get("event", {}).get("type", "").startswith("run.")]
    results = [result["content"].strip() for result in tool_results(stored)]
    print("E2E-VM-015: {}; the commands said: {}".format(" ".join(kinds), json.dumps(results)), flush=True)
    assert kinds == ["run.started", "run.resumed", "run.completed", "run.started", "run.completed"], kinds
    after = results[-1].splitlines()
    assert after[:2] == ["begun", "workspace"] and "home: home" in after, "the workspace and the home folder stay: {}".format(after)
    assert not [line for line in after if line == "tmp: temporary"], "the old environment's /tmp: {}".format(after)
    assert after[-1] != results[0].splitlines()[-1], "another microVM"
    out = Path(os.environ.get("TQA_WEB_EVIDENCE_DIR") or tempfile.mkdtemp(prefix="e2e-vm-015-"))
    out.mkdir(parents=True, exist_ok=True)
    for width, words in browse(person, out, "read", path="/c/" + task, name="longest-life")["texts"].items():
        print("--- the page at {}:\n{}".format(width, words[-1200:]), flush=True)
        assert "The work went on in a new environment." in words and "The message that waited is answered." in words, words[-1200:]
    print("E2E-VM-015: the run went on in a new microVM with the workspace and the home folder; /tmp was gone", flush=True)


# --- E2E-VM-016 ----------------------------------------------------------------------------------------------------------
REACHES, BY_COMMAND, BY_TOOL = "VM-I read two sites", "command.example.com", "tool.example.com"
BLOCKED = {"model": "fixture", "select": "prompt", "responses": [
    reply(REACHES, call("shell", {"command": "git ls-remote https://{}/it.git 2>&1".format(BY_COMMAND)})),
    reply(REACHES, call("fetch_url", {"url": "https://{}/".format(BY_TOOL)})), reply(REACHES, text("Neither could be read.")),
    reply(REACHES, call("shell", {"command": "git ls-remote https://{}/it.git 2>&1".format(BY_COMMAND)})), reply(REACHES, text("Tried again."))]}
SEEN = "The agent couldn't reach {}:443: it wasn't on the list of allowed sites."


def blocked(stack):
    """E2E-VM-016: a microVM's task is refused two sites; its person reads which, and an administrator allows one."""
    from sandboxes_stack import Person, browse  # noqa: PLC0415  (the page as a person uses it)
    # The page waits for the words, longer than another command may take.
    stack.command = lambda args: compose.command(args, stack.env, capture=True, timeout=300).stdout.strip()
    stack.sign_in()
    person = Person(stack)
    person.client = stack.client
    out = Path(os.environ.get("TQA_WEB_EVIDENCE_DIR") or tempfile.mkdtemp(prefix="e2e-vm-016-"))
    out.mkdir(parents=True, exist_ok=True)
    task = stack.request("/api/v1/conversations", {"title": "Two sites", "model_route": "local"})["id"]
    page = browse(person, out, "say", path="/c/" + task, name="1-blocked", text=REACHES, seconds=90,
                  answer="Neither could be read.", sees=[SEEN.format(BY_COMMAND), SEEN.format(BY_TOOL)])
    print("--- the page:\n{}".format(page["texts"][-1500:]), flush=True)
    results = [result["content"].strip() for result in tool_results(until_runs(stack, task, 1))]
    print("E2E-VM-016: the agent was told: {}".format(json.dumps(results)[:1500]), flush=True)
    refusals = stack.request("/api/v1/admin/egress/refusals")["items"]
    print("E2E-VM-016: Recently refused has: {}".format(json.dumps(refusals)[:900]), flush=True)
    assert not page["missing"], "the open page doesn't say: {}".format(page["missing"])
    assert {item["host"] for item in refusals} == {BY_COMMAND, BY_TOOL}, refusals
    person.ok("/api/v1/admin/egress/" + BY_COMMAND, {"ports": [443]}, method="PUT", expect=(200, 201, 204))
    page = browse(person, out, "say", path="/c/" + task, name="2-allowed", text="Try the first again.", seconds=90,
                  answer="Tried again.", sees=[])
    again = tool_results(until_runs(stack, task, 2))[-1]["content"].strip()
    print("E2E-VM-016: once allowed: {}".format(again[-400:]), flush=True)
    assert not page["missing"] and "403" not in again and "allow" not in again and SEEN.format(BY_COMMAND) not in page["texts"].split("Try the first again.")[1], again
    # Whoever comes back later reads both, once each: they stay with the task.
    for width, words in browse(person, out, "read", path="/c/" + task, name="3-later", unfold=True)["texts"].items():
        said = [words.count(SEEN.format(site)) for site in (BY_COMMAND, BY_TOOL)]
        assert said == [1, 1], "at {}, opened again, the page says the two sites {} times: {}".format(width, said, words[-1500:])
    listed = {item["host"]: item["allowed"] for item in stack.request("/api/v1/admin/egress/refusals")["items"]}
    assert listed == {BY_COMMAND: True, BY_TOOL: False}, "the list marks the allowed one: {}".format(listed)
    print("E2E-VM-016: the page named both sites as they were refused and when it was opened again, the settings listed them, and the allowed one is refused no more",
          flush=True)


def main():
    case = sys.argv[1] if len(sys.argv) == 2 else ""
    if case == "room-again":
        run(case, ROOM_AGAIN, room_again, sandbox_settings="idle_seconds={}\n".format(IDLE_SECONDS),
            workspace_quota=QUOTA)
    elif case == "room-again-upgraded":
        run(case, ROOM_AGAIN, lambda stack: room_again(stack, upgrade=True),
            sandbox_settings="idle_seconds={}\n".format(UPGRADE_IDLE_SECONDS), workspace_quota=QUOTA)
    elif case == "disk-full":
        run(case, DISK_FULL, disk_full, sandbox_settings="idle_seconds={}\n".format(IDLE_SECONDS), workspace_quota=QUOTA)
    elif case == "longest-life":
        run(case, LONGEST_LIFE, longest_life, sandbox_settings="idle_seconds=3600\nmax_lifetime_seconds={}\n".format(LIFETIME_SECONDS))
    elif case == "blocked":
        run(case, BLOCKED, blocked, sandbox_settings="idle_seconds=3600\n")
    elif case == "gives-place":
        run(case, GIVES_PLACE, gives_place, sandbox_settings="idle_seconds=3600\n",
            appended="\n[admission]\nslots=2\nper_user=2\n[agent_teams]\nenabled = true\n")
    elif case == "mid-answer":
        run(case, MID_ANSWER, mid_answer, sandbox_settings="idle_seconds=3600\n")
    elif case == "team-copy":
        run(case, TEAM_COPY, team_copy, sandbox_settings="idle_seconds=3600\n", workspace_quota=QUOTA,
            appended="\n[agent_teams]\nenabled = true\n")
    elif case == "mid-run":
        run(case, MID_RUN, mid_run, sandbox_settings="idle_seconds=3600\n")
    elif case in ("own-image", "own-image-alone"):
        run(case, OWN_IMAGE, own_image, sandbox_settings="idle_seconds=3600\n", beside=case == "own-image")
    else:
        raise SystemExit("usage: stack_stories.py room-again|room-again-upgraded|mid-run|mid-answer|team-copy|disk-full|longest-life|blocked|gives-place|own-image|own-image-alone")


if __name__ == "__main__":
    main()
