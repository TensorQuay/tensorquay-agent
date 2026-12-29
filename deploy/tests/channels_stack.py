"""E2E-CHANNEL-017 and 018: an agent that a channel wakes, in a real sandbox with the testkit's fake model.

  waits   E2E-CHANNEL-017: a post comes while the agent works for its person, and the gateway starts again meanwhile
  budget  E2E-CHANNEL-018: the channel's daily budget is used up in the middle of a woken run, and raised

Usage: TQA_DOCKER_TESTS=1 python3 deploy/tests/channels_stack.py waits|budget"""
import argparse
import json
import os
from pathlib import Path
import tempfile
import time

import compose
import robustness
from sandboxes_stack import administrator, browse, reply, scripted, shell, wait

WORK, ROOM = "Count the stock", "Answer the room"
AGENT = "Counter"
SECONDS = 60
# Long enough for a second wake or run to show itself.
QUIET = 20


def tool(name, **arguments):
    return {"events": [{"type": "tool_call", "name": name, "split_into": 1, "arguments": arguments}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 10}}


def tokens(item, total):
    """The same reply, for `total` tokens."""
    return dict(item, usage={"prompt_tokens": total - 10, "completion_tokens": 10})


def script(channel):
    """What the scripted model answers; an agent names its channel by id."""
    def read():
        return tool("channel_read", channel=channel, since=0)

    def post(text):
        return tool("channel_post", channel=channel, type="text", text=text)
    return {"model": "fixture", "select": "prompt", "responses": (
        scripted(WORK, [
            shell("echo begun >> work.txt; sleep {}; echo ended >> work.txt; cat work.txt".format(SECONDS)),
            reply("The stock is counted."), read(), post("There are 240 pieces."), reply("I answered in the channel.")])
        + scripted(ROOM, [
            # The person's own run: never counted.
            tokens(reply("I am ready for the channel."), 50000),
            # The first woken run, 8,500 of 10,000.
            tokens(read(), 3000), tokens(post("The first answer."), 3000), tokens(reply("Answered."), 2500),
            # The second goes past the budget with its second call.
            tokens(read(), 1000), tokens(shell("echo still at work"), 1000),
            # After it was raised.
            tokens(read(), 1000), tokens(post("The answer after the raise."), 1000), tokens(reply("Answered again."), 1000)]))}


def rescript(stack, scenario):
    compose.ownership(stack.directory, stack.env)
    # In place: the container's mount follows this file, not its name.
    (stack.directory / "scenario.json").write_text(json.dumps(scenario))
    compose.ownership(stack.directory, stack.env, "1000:1000")
    stack.command(stack.configuration + ["restart", "fake-model"])
    stack.up()


def kinds(person, task):
    return [frame["event"]["type"] for frame in person.events(task) if frame.get("event")]


def runs(person, task):
    return [kind for kind in kinds(person, task) if kind.startswith("run.")]


def results(person, task):
    return [frame["event"]["content"] for frame in person.events(task) if (frame.get("event") or {}).get("type") == "tool.result"]


def log(person, channel):
    return person.ok("/api/v1/channels/{}/messages?since=0&limit=200".format(channel))["messages"]


def said_by_agent(person, channel):
    return [item["body"]["text"] for item in log(person, channel)
            if item["author"]["kind"] == "conversation" and item["body"]["type"] == "text"]


def room(stack, first, budget=None):
    """The person, a channel, and a task whose agent is in it under `AGENT`, not yet started."""
    person = administrator(stack)
    channel = person.ok("/api/v1/channels", {"name": "stock", "rule": "majority", "purpose": "Ask about the stock."})["id"]
    if budget:
        person.ok("/api/v1/channels/" + channel, {"wake_budget": budget}, method="PATCH")
    task = person.ok("/api/v1/conversations", {"title": first, "model_route": "local"})["id"]
    person.ok("/api/v1/channels/{}/members/conversation/{}".format(channel, task), {"role": "member", "name": AGENT},
              method="PUT", expect=(200, 201, 204))
    rescript(stack, script(channel))

    def ask(text):
        person.ok("/api/v1/channels/{}/messages".format(channel), {"body": {"type": "text", "text": text}})
    return person, channel, task, ask


def tell(person, task, text):
    person.ok("/api/v1/conversations/{}/messages".format(task), {"text": text, "attachments": []})


def member_of(person, channel):
    return next(item for item in person.ok("/api/v1/channels/{}/members".format(channel))["items"] if item.get("name") == AGENT)


def waits_case(stack):
    """E2E-CHANNEL-017."""
    person, channel, task, ask = room(stack, WORK)
    tell(person, task, WORK)
    wait(lambda: "tool.call" in kinds(person, task), 180, "the agent works")
    ask("@{} how many pieces are there?".format(AGENT))
    ask("@{} and are they all counted?".format(AGENT))
    time.sleep(5)
    print("E2E-CHANNEL-017: while it works, Members has: {}".format(json.dumps(member_of(person, channel))), flush=True)
    assert runs(person, task) == ["run.started"], runs(person, task)
    stack.command(stack.configuration + ["restart", "gateway"])
    stack.up()
    assert not results(person, task), "the command still ran when the gateway was back"
    wait(lambda: runs(person, task).count("run.completed") >= 2, SECONDS + 180, "its own run and the woken one ended")
    time.sleep(QUIET)
    print("E2E-CHANNEL-017: its runs: {}".format(runs(person, task)), flush=True)
    assert [kind for kind in runs(person, task) if kind != "run.resumed"] == ["run.started", "run.completed"] * 2, runs(person, task)
    assert "begun\nended" in results(person, task)[0] and results(person, task)[0].count("begun") == 1, results(person, task)[0]
    assert said_by_agent(person, channel) == ["There are 240 pieces."], said_by_agent(person, channel)
    assert "are they all counted?" in results(person, task)[1], "the woken run read both posts"
    print("E2E-CHANNEL-017: two posts waited behind the run and through the gateway's restart, and woke the agent once",
          flush=True)


def pages(stack, person, channel, task, name):
    out = Path(os.environ.get("TQA_WEB_EVIDENCE_DIR") or tempfile.mkdtemp(prefix="e2e-channel-018-"))
    out.mkdir(parents=True, exist_ok=True)
    return {where: browse(person, out, "read", path=path, name=name + "-" + where)["texts"]
            for where, path in (("channel", "/channels/" + channel), ("task", "/c/" + task))}


def budget_case(stack):
    """E2E-CHANNEL-018."""
    person, channel, task, ask = room(stack, ROOM, budget=10000)

    def spent():
        return person.ok("/api/v1/channels/" + channel)["spent_tokens"]

    def notices():
        return [item["body"].get("kind") for item in log(person, channel) if item["body"].get("kind")]
    tell(person, task, ROOM)
    wait(lambda: "run.completed" in runs(person, task), 180, "its person's own run")
    assert spent() == 0, "a run its person starts is never counted: {}".format(spent())
    ask("@{} what is there?".format(AGENT))
    wait(lambda: runs(person, task).count("run.completed") == 2, 180, "the first woken run")
    wait(lambda: spent() == 8500, 30, "8,500 tokens counted")
    assert "wake_budget_80" in notices(), notices()
    ask("@{} and what else?".format(AGENT))
    wait(lambda: len([kind for kind in runs(person, task) if kind in ("run.completed", "run.failed", "run.cancelled")]) == 3, 180,
         "the second woken run ended")
    last = [frame["event"] for frame in person.events(task) if (frame.get("event") or {}).get("type", "").startswith("run.")][-1]
    print("E2E-CHANNEL-018: at {} of 10,000 the run ended: {}; notices {}".format(spent(), json.dumps(last), notices()), flush=True)
    assert last["type"] != "run.completed", last
    assert "wake_budget_spent" in notices(), notices()
    ask("@{} are you there?".format(AGENT))
    time.sleep(QUIET)
    assert len([kind for kind in runs(person, task) if kind == "run.started"]) == 3, "a post woke it past the budget"
    assert member_of(person, channel)["state"] == "held", member_of(person, channel)
    print("E2E-CHANNEL-018: Members has: {}".format(json.dumps(member_of(person, channel))), flush=True)
    for where, texts in pages(stack, person, channel, task, "1-used-up").items():
        for width, text in texts.items():
            print("--- {} at {}:\n{}".format(where, width, text[-1800:]), flush=True)
            assert "budget" in text, "the {} at {} says nothing of the budget".format(where, width)
            if where == "task":
                assert "The channel's budget for waking agents is used up" in text, text[-1500:]
            else:
                assert "Budget used up today" in text and "Raise the budget" in text, text[-1500:]
    person.ok("/api/v1/channels/" + channel, {"wake_budget": 100000}, method="PATCH")
    wait(lambda: "The answer after the raise." in said_by_agent(person, channel), 180, "woken by the raise, without a new post")
    wait(lambda: runs(person, task)[-1] == "run.completed", 60, "that run ended")
    time.sleep(QUIET)
    assert [kind for kind in runs(person, task) if kind != "run.resumed"][-3:] == ["run.failed", "run.started", "run.completed"], (
        "one run for all that waited: {}".format(runs(person, task)))
    print("E2E-CHANNEL-018: the budget stopped the run and held the next post; raised, the agent answered without a new one ({})".format(
        runs(person, task)), flush=True)
    pages(stack, person, channel, task, "2-raised")


CASES = {"waits": waits_case, "budget": budget_case}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("case", choices=sorted(CASES))
    args = parser.parse_args()
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.teardown_on_signals()
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-channels-")
    directory = compose.installation(temporary)
    stack, failure = robustness.Stack(directory, env), None
    try:
        stack.prepare(args.case, scenario=script("not-made-yet"))
        CASES[args.case](stack)
    except BaseException as error:
        failure = error
        print("Channel contract failed: {}: {}".format(type(error).__name__, compose.redact(str(error), env)), flush=True)
    finally:
        robustness.keep_logs(env, failure, stack.configuration)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
