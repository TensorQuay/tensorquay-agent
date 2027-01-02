"""Environments that don't start for a while, through the public API; cases of deploy/firecracker/stack.py's disposable
installation. The guest kernel is taken away, so no microVM starts, and then put back.

SBX-F-059 (`brief`): a helper's first microVM doesn't start. It is failed, and its lead is told why, where before it read as
working for good. Once one can start, its person writes to it: it reads its brief first, then their words, and reports.

SBX-F-060 (`watcher`): a microVM is killed under its watcher, and none starts for over ten minutes. That long the server tries
to replace it by itself (manager/losses.rs); then the page is told since when what the watcher had to say waits, and when the
next try comes. Once one can start, the task hears by itself, once, that its watcher ended. It takes about fifteen minutes.

SBX-F-062 (`restore`): as an administrator's way back by the backup leaves it: the microVM stopped while no gateway ran, and its
environment's file system to be built anew. The task hears by itself, once, that its watcher ended, and nobody has to write.

SBX-F-063 (`lead`): a team's lead has no microVM when its helper reports, and none starts. Once one can, the lead is woken by
itself, reads the report, and reads it once (GW-I-846).

SBX-F-064 (`channel`): the same with an agent that a post in its channel wakes: it reads the post and answers, once (GW-I-847).

Run from the repository root, as stack.py's cases (the host must pass host-setup.sh --check):
    TQA_DOCKER_TESTS=1 TQA_VMM_IMAGE=<tqa-vmm image> TQA_FC_KERNEL_DIR=<kernel dir> \\
        python3 deploy/firecracker/stack_no_start.py brief|watcher|restore|lead|channel
"""
import datetime
import json
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from stack import backend_view, compose, events, move_kernel, run, scenario_for, timeline, tool_results  # noqa: E402
from stack_watchers import call, reply, text, until_runs, user_turns  # noqa: E402

POST = "/api/v1/conversations/{}/messages"
# The last of the server's own tries to replace a lost environment (manager/losses.rs, CREATE_RETRIES).
GIVES_UP_SECONDS = 600
AWAY_SECONDS = 75
LEAD, HELPER, GO_ON = "VM-B lead one helper", "brief-reader", "Go on, please."
BRIEF = {"model": "fixture", "select": "prompt", "responses": [
    # Time to take the kernel away while the lead's own microVM runs.
    reply(LEAD, call("shell", {"command": "sleep 40; echo ready", "timeout_ms": 120000})),
    reply(LEAD, call("start_member", {"role": HELPER, "workspace": "own_copy", "profile": None, "brief": {
        "objective": "Write result.md.", "output": "result.md, reported to the lead.", "sources": None,
        "boundaries": "Don't edit the lead's files."}})),
    reply(LEAD, text("I wait for the report.")),
    reply(LEAD, call("read_reports", {"wait": 0, "limit": None})),
    reply(LEAD, text("The helper couldn't start, I was told.")),
    reply(LEAD, call("read_reports", {"wait": 0, "limit": None})),
    reply(LEAD, text("Heard.")),
    reply("You are " + HELPER, call("shell", {"command": "echo done > result.md; cat result.md"})),
    reply("You are " + HELPER, call("send_to_lead", {"type": "report", "text": "Wrote result.md.",
                                                     "files": ["result.md"]})),
    reply("You are " + HELPER, text("Reported.")),
    reply("You are " + HELPER, text("I go on."))]}
WATCH, CHAT = "VM-W2 watch my chat", "chat-watcher"
WATCHER = {"model": "fixture", "select": "prompt", "responses": [
    reply(WATCH, call("shell", {"command": "tqa-watch sh -c 'echo {}; sleep 3600'".format(CHAT)})),
    *[reply(WATCH, text("Answer {}.".format(n))) for n in range(1, 6)]]}

WAITS, SCRIBE, FOUND = "VM-L lead two helper", "scribe", "The total is 240."
LEADS = {"model": "fixture", "select": "prompt", "responses": [
    reply(WAITS, call("start_member", {"role": SCRIBE, "workspace": "own_copy", "profile": None, "brief": {
        "objective": "Count the stock.", "output": "The total, reported to the lead.", "sources": None,
        "boundaries": "Don't edit the lead's files."}})),
    reply(WAITS, text("I wait for the report.")),
    # Each further wake reads what is there, so a report told twice would show twice.
    *[part for _ in range(4) for part in (reply(WAITS, call("read_reports", {"wait": 0, "limit": None})),
                                          reply(WAITS, text("Read.")))],
    # Time to stop the lead's microVM and to take the kernel away.
    reply("You are " + SCRIBE, call("shell", {"command": "sleep 90; echo counted", "timeout_ms": 180000})),
    reply("You are " + SCRIBE, call("send_to_lead", {"type": "report", "text": FOUND, "files": []})),
    reply("You are " + SCRIBE, text("Reported.")), reply("You are " + SCRIBE, text("I go on."))]}
ROOM, COUNTER = "VM-C answer the room", "Counter"
ASKED, ANSWER = "how many pieces are there?", "There are 240 pieces."


def channel_script(channel):
    """What the agent in `channel` answers: the channel's id is known only once it is made."""
    woken = (reply(ROOM, call("channel_read", {"channel": channel, "since": 0})),
             reply(ROOM, call("channel_post", {"channel": channel, "type": "text", "text": ANSWER})),
             reply(ROOM, text("Answered.")))
    return {"model": "fixture", "select": "prompt", "responses": [
        reply(ROOM, text("I am ready for the channel.")), *woken, *woken]}


def waited(what, ready, seconds):
    """What `ready` answers once that is something, within `seconds`."""
    deadline = time.monotonic() + seconds
    while True:
        found = ready()
        if found:
            return found
        assert time.monotonic() < deadline, "not within {} s: {}".format(seconds, what)
        time.sleep(1)


def brief(stack):
    """SBX-F-059: a helper whose first microVM doesn't start keeps its brief."""
    stack.sign_in()
    lead_task = stack.request("/api/v1/conversations", {"title": "Lead", "model_route": "local"})["id"]
    stack.request(POST.format(lead_task), {"text": LEAD, "attachments": []})
    waited("the lead's run", lambda: [frame for frame in events(stack, lead_task)
                                      if frame.get("event", {}).get("type") == "tool.start"], 420)
    move_kernel(stack, True)

    def failed():
        helpers = (team(stack, lead_task) or {}).get("helpers", [])
        return [helper for helper in helpers if helper["state"] == "failed"]
    helper = waited("the helper is failed", failed, 300)[0]
    said = stack.request("/api/v1/conversations/{}/team/messages?after=0&limit=200".format(lead_task))["items"]
    told = [item for item in said if item["type"] == "notice" and "couldn't start" in json.dumps(item)]
    assert len(told) == 1, "its lead is told once: {}".format(said)
    print("SBX-F-059: {} is failed, and its lead read: {}".format(helper["name"], json.dumps(told[0])[:400]), flush=True)
    assert not user_turns(events(stack, helper["conversation"])), "no turn of it was kept as said"
    move_kernel(stack, False)
    stack.request(POST.format(helper["conversation"]), {"text": GO_ON, "attachments": []})
    turns = user_turns(until_runs(stack, helper["conversation"], 2, seconds=420))
    assert (turns[0].get("lead_brief") or {}).get("brief", {}).get("objective") == "Write result.md.", turns
    assert [turn["text"] for turn in turns[1:]] == [GO_ON], "the brief once, then the person's words: {}".format(turns)
    reports = waited("its report", lambda: [
        item for item in stack.request("/api/v1/conversations/{}/team/messages?after=0&limit=200".format(lead_task))["items"]
        if item["type"] == "report"], 60)
    assert len(reports) == 1, reports
    print("SBX-F-059: written to, it read its brief first, then the person's words, and reported", flush=True)


def team(stack, task):
    try:
        return stack.request("/api/v1/conversations/{}/team".format(task))
    except OSError:
        return None


def starts_again(stack, task):
    return stack.request("/api/v1/conversations/{}/messages/queued".format(task)).get("starts_again")


def ends_told(stack, task):
    """The turns that told the task of a watcher's end with its environment."""
    return [turn for turn in user_turns(events(stack, task)) if "ended: its sandbox" in turn["text"]]


def watcher(stack):
    """SBX-F-060: what a watcher had to say waits while no microVM starts."""
    stack.sign_in()
    task = stack.request("/api/v1/conversations", {"title": "Chat", "model_route": "local"})["id"]
    stack.request(POST.format(task), {"text": WATCH, "attachments": []})
    until_runs(stack, task, 2, seconds=420)
    move_kernel(stack, True)
    hosts = stack.vm_hosts()
    assert len(hosts) == 1, hosts
    compose.command(["docker", "kill", hosts[0]], stack.env, capture=True)
    began = time.time()
    line = waited("the page is told that it waits", lambda: starts_again(stack, task), GIVES_UP_SECONDS + 180)
    after = time.time() - began
    print("SBX-F-060: after {:.0f} s the page is told: {}".format(after, line), flush=True)
    assert after > GIVES_UP_SECONDS - 60, "the server's own tries were cut short: {:.0f} s".format(after)
    moment = datetime.datetime.fromisoformat
    assert moment(line["since"]) < moment(line["next_at"]), line
    time.sleep(AWAY_SECONDS)
    later = starts_again(stack, task)
    assert later and later["since"] == line["since"] and later["next_at"] > line["next_at"], (line, later)
    assert not ends_told(stack, task), "nothing could be said yet"
    move_kernel(stack, False)
    back = time.time()
    waited("the task hears that its watcher ended", lambda: ends_told(stack, task), 180)
    print("SBX-F-060: told by itself {:.0f} s after a microVM could start again".format(time.time() - back), flush=True)
    waited("nothing waits any more", lambda: starts_again(stack, task) is None, 60)
    time.sleep(45)
    told = ends_told(stack, task)
    assert len(told) == 1 and CHAT in told[0]["text"], "once, with its command: {}; {}".format(
        told, timeline(events(stack, task)))
    print("SBX-F-060: once, and with the watcher's command", flush=True)


def restore(stack):
    """SBX-F-062: a watcher whose microVM was stopped for a restore is told of though its environment is built anew."""
    stack.sign_in()
    view = backend_view(stack)
    stack.request("/api/v1/admin/sandbox-backend", {"default": "firecracker", "version": view["version"]}, method="PUT")
    task = stack.request("/api/v1/conversations", {"title": "Chat", "model_route": "local", "template": "workstation"})
    assert task["backend"] == "firecracker", task
    task = task["id"]
    stack.request(POST.format(task), {"text": WATCH, "attachments": []})
    until_runs(stack, task, 2, seconds=600)
    # As the guide's way back says: the server stopped, then every sandbox; then the earlier release has no file system yet.
    compose.command(stack.configuration + ["stop", "gateway"], stack.env, timeout=120)
    hosts = stack.vm_hosts()
    assert len(hosts) == 1, hosts
    compose.command(["docker", "stop", hosts[0]], stack.env, capture=True, timeout=120)
    images = stack.directory / "storage" / "images"
    compose.command(["docker", "run", "--rm", "--network", "none", "--user", "1000:1000", "--mount",
                     "type=bind,source={0},target={0}".format(images.parent), "busybox:latest", "mv", str(images),
                     str(images) + ".before"], stack.env, timeout=60)
    compose.command(stack.configuration + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "120", "gateway"], stack.env,
                    timeout=240)
    back = time.time()
    waited("the gateway answers", lambda: ready(stack), 60)
    building = [item["name"] for item in stack.request("/api/v1/admin/sandbox-backend")["environments"]
                if item["rootfs"] == "building"]
    assert building, "no environment is built anew: the case shows nothing"
    print("SBX-F-062: the server is back, building {}".format(", ".join(building)), flush=True)
    waited("the task hears that its watcher ended", lambda: ends_told(stack, task), 420)
    print("SBX-F-062: told by itself {:.0f} s after the server was back".format(time.time() - back), flush=True)
    time.sleep(45)
    told = ends_told(stack, task)
    assert len(told) == 1 and CHAT in told[0]["text"], "once, with its command: {}; {}".format(
        told, timeline(events(stack, task)))
    print("SBX-F-062: once, and with the watcher's command; nobody wrote", flush=True)


def without_microvm(stack, task):
    """An administrator stops `task`'s microVM, and from then on none starts."""
    before = set(stack.vm_hosts())
    stack.request("/api/v1/admin/sandboxes/{}/stop".format(task), {})
    waited("its microVM is gone", lambda: before - set(stack.vm_hosts()), 120)
    move_kernel(stack, True)


def goes_again(stack, case, task, wake):
    """`task`'s wake couldn't start a microVM: its page says when the next try comes, and once one can start it goes by itself.
    The turns that carried a `wake`, once there is time for a second one."""
    def woken():
        return [turn for turn in user_turns(events(stack, task)) if turn.get(wake)]
    line = waited("its page is told that the wake is tried again", lambda: starts_again(stack, task), 300)
    assert not woken(), "nothing could be read yet: {}".format(woken())
    print("{}: no microVM started, and the page is told: {}".format(case, line), flush=True)
    move_kernel(stack, False)
    back = time.time()
    waited("it is woken by itself", woken, 180)
    print("{}: woken by itself {:.0f} s after a microVM could start again".format(case, time.time() - back), flush=True)
    waited("nothing waits any more", lambda: starts_again(stack, task) is None, 60)
    time.sleep(60)
    return woken()


def lead(stack):
    """SBX-F-063: a helper's report reaches its lead though no microVM started for the lead at that moment."""
    stack.sign_in()
    task = stack.request("/api/v1/conversations", {"title": "Lead", "model_route": "local"})["id"]
    stack.request(POST.format(task), {"text": WAITS, "attachments": []})
    until_runs(stack, task, 1, seconds=420)
    helper = waited("its helper", lambda: (team(stack, task) or {}).get("helpers"), 60)[0]["conversation"]
    waited("the helper works", lambda: [frame for frame in events(stack, helper)
                                        if frame.get("event", {}).get("type") == "tool.start"], 420)
    assert not reports(stack, task), "the report came before the lead's microVM went: the case shows nothing"
    without_microvm(stack, task)
    waited("the helper reports", lambda: reports(stack, task), 240)
    turns = goes_again(stack, "SBX-F-063", task, "team_wake")
    read = [item for item in tool_results(events(stack, task)) if FOUND in item.get("content", "")]
    assert len(read) == 1, "the report is read once: {}; {}".format(read, timeline(events(stack, task)))
    places = [turn["team_wake"]["after"] for turn in turns]
    assert len(set(places)) == len(places), "no message wakes it twice: {}".format(turns)
    print("SBX-F-063: the lead read the report, once; its wakes: {}".format(places), flush=True)


def reports(stack, task):
    said = stack.request("/api/v1/conversations/{}/team/messages?after=0&limit=200".format(task))["items"]
    return [item for item in said if item["type"] == "report"]


def channel(stack):
    """SBX-F-064: a post reaches the channel's agent though no microVM started for it at that moment."""
    stack.sign_in()
    room = stack.request("/api/v1/channels", {"name": "stock", "rule": "majority", "purpose": "Ask about the stock."})["id"]
    task = stack.request("/api/v1/conversations", {"title": "Stock", "model_route": "local"})["id"]
    stack.request("/api/v1/channels/{}/members/conversation/{}".format(room, task), {"role": "member", "name": COUNTER},
                  method="PUT")
    rescript(stack, channel_script(room))
    stack.request(POST.format(task), {"text": ROOM, "attachments": []})
    until_runs(stack, task, 1, seconds=420)
    without_microvm(stack, task)
    stack.request("/api/v1/channels/{}/messages".format(room),
                  {"body": {"type": "text", "text": "@{} {}".format(COUNTER, ASKED)}})
    turns = goes_again(stack, "SBX-F-064", task, "channel_wake")
    assert len(turns) == 1, "one post, one wake: {}".format(turns)
    read = [item for item in tool_results(events(stack, task)) if ASKED in item.get("content", "")]
    assert len(read) == 1, "the post is read once: {}; {}".format(read, timeline(events(stack, task)))
    log = stack.request("/api/v1/channels/{}/messages?since=0&limit=200".format(room))["messages"]
    answers = [item for item in log if item["author"]["kind"] == "conversation" and item["body"]["type"] == "text"]
    assert [item["body"]["text"] for item in answers] == [ANSWER], answers
    print("SBX-F-064: the agent read the post and answered, once", flush=True)


def rescript(stack, scenario):
    """The scripted model answers by `scenario` from now on."""
    compose.ownership(stack.directory, stack.env)
    # In place: the container's mount follows this file, not its name.
    (stack.directory / "scenario.json").write_text(json.dumps(scenario_for(scenario, stack.gateway_address)))
    compose.ownership(stack.directory, stack.env, "1000:1000")
    compose.command(stack.configuration + ["restart", "fake-model"], stack.env, timeout=120)
    compose.command(stack.configuration + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "120"], stack.env, timeout=180)
    waited("the gateway answers", lambda: ready(stack), 60)


def ready(stack):
    try:
        stack.request("/readyz")
        return True
    except (OSError, ValueError):
        return False


def main():
    case = sys.argv[1] if len(sys.argv) == 2 else ""
    if case == "brief":
        run(case, BRIEF, brief, sandbox_settings="idle_seconds=3600\n", appended="\n[agent_teams]\nenabled = true\n")
    elif case == "watcher":
        run(case, WATCHER, watcher, sandbox_settings="idle_seconds=3600\n")
    elif case == "restore":
        run(case, WATCHER, restore, sandbox_settings="idle_seconds=3600\n", beside=True)
    elif case == "lead":
        run(case, LEADS, lead, sandbox_settings="idle_seconds=3600\n", appended="\n[agent_teams]\nenabled = true\n")
    elif case == "channel":
        run(case, channel_script("00000000-0000-0000-0000-000000000000"), channel, sandbox_settings="idle_seconds=3600\n")
    else:
        raise SystemExit("usage: stack_no_start.py brief|watcher|restore|lead|channel")


if __name__ == "__main__":
    main()
