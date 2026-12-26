"""E2E-LONG-012: a task that leads helpers and gets messages from another task, summed up several times on the way."""
import time

import context_check
from long_stories import Story, answer, long_runs, reply

HELPERS = ("analyst", "fixer")


def call(name, arguments):
    return reply([{"type": "tool_call", "name": name, "split_into": 1, "arguments": arguments}])


def words(tag, size):
    """About `size` letters on one line that stand nowhere else, without a sign that JSON would write otherwise."""
    text, number = "", 0
    while len(text) < size:
        number += 1
        text += f"{tag} item {number} has the value {number * (sum(map(ord, tag)) + 7)}; "
    return text.strip()


BRIEFS = {name: words(f"The brief for the {name}:", 1_500) for name in HELPERS}
REPORTS = {**{name: words(f"The {name} reports:", 3_000) for name in HELPERS},
           "analyst again": words("The analyst reports once more:", 3_000)}
MORE = words("More work for the analyst:", 1_000)
SENT = [words(f"The other task writes, number {number}:", 1_000) for number in range(1, 7)]
READ = call("read_reports", {"wait": 30, "limit": None})


def report(text):
    return call("send_to_lead", {"type": "report", "text": text, "question_seq": None, "files": None})


def helpers():
    """Both helpers' script: each has its own by its name, which its first message begins with."""
    made = []
    for name in HELPERS:
        script = [report(REPORTS[name]), answer("Reported.")]
        if name == "analyst":
            script += [call("wait_for_lead", {"wait": 30, "limit": None}), report(REPORTS["analyst again"]),
                       answer("Reported once more.")]
        made += [{**one, "when": f"You are {name}"} for one in script]
    return {"model": "fixture", "select": "prompt", "responses": made}


def other(name):
    """The task that writes to the lead's, by its title: one message for each of its person's."""
    replies = []
    for text in SENT:
        replies += [call("list_tasks", {"title": name}),
                    call("send_to_task", {"task_id": {"task_of": name}, "text": text, "attachments": []}), answer("Sent.")]
    return {"model": "fixture", "select": "arrival", "responses": replies}


def l12():
    """The brief and each report stand once, whatever was summed up; helpers and the other task's messages can still be
    found; every helper has its brief in each request."""
    others = {}

    def written(stack, conversation, name):
        """The other task sends its next message: a turn of the lead's own."""
        if name not in others:
            others[name] = stack.request("/api/v1/conversations", {"title": f"{name}-other",
                                                                   "model_route": f"{name}-other"})["id"]
        ended = len(stack.ends(conversation))
        stack.say(others[name], "Send the next one, please.", 300)
        return stack.wait_end(conversation, ended, 300)

    def reminded(stack, conversation, name):
        """The gateway reminds a lead twice that its team still runs: each time it reads that and goes on."""
        # The first may have come while the message before was waited for.
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            said = [(frame.get("event") or {}) for frame in stack.frames(conversation)]
            last = max(at for at, event in enumerate(said) if event.get("text") in stack.sent[conversation])
            woken = [at for at, event in enumerate(said) if at > last and "from your helpers since" in str(event.get("text"))]
            if len(woken) == 2 and any(event.get("type") == "run.completed" for event in said[woken[1]:]):
                return stack.ends(conversation)[-1]
            time.sleep(1)
        raise TimeoutError("the lead was not reminded twice")

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        steps = [request for number, record in enumerate(context_check.load_requests(
            (stack.records / f"{name}.jsonl").read_text()), 1)
            if (request := context_check.read_request(number, record)).kind == "step"]
        texts = ["\n".join(part.text for part in request.parts) for request in steps]
        filed = stack.history(conversation) or ""
        events = [frame.get("event") or {} for frame in frames]
        results = [event.get("content") or "" for event in events if event.get("type") == "tool.result"]
        kinds = {**{f"the brief for the {helper}": text for helper, text in BRIEFS.items()},
                 **{f"the report of the {helper}": text for helper, text in REPORTS.items()}, "the further work": MORE}
        for what, text in kinds.items():
            most, last = max(request.count(text) for request in texts), texts[-1].count(text)
            print(f"{name}: {what}: at most {most} times in a request, {last} in the last, {filed.count(text)} in the "
                  "history file", flush=True)
            if not most:
                yield f"test: {what} never reached the lead"
            elif not last and text not in filed:
                yield f"{what} can't be found any more"
            if most > 1 or filed.count(text) > 1:
                yield f"{what} stands {max(most, filed.count(text))} times"
        for helper, text in REPORTS.items():
            read = sum(result.count(text) for result in results)
            if read != 1:
                yield f"the report of the {helper} was read {read} times"
        turns = [event["text"] for event in events if event.get("type") == "message.user"]
        for number, text in enumerate(SENT, 1):
            stands = sum(turn.count(text) for turn in turns)
            if stands != 1:
                yield f"message {number} of the other task stands {stands} times"
        framed = [turn for turn in turns if any(text in turn for text in SENT)]
        if not all(others[name] in turn for turn in framed):
            yield "a message of the other task doesn't say which task to answer"
        # Whether a lead knows its helpers right after a summary without a look at the file: a number, since the scripted
        # summary names none.
        summed = [event["through_seq"] for event in events if event.get("type") == "compaction"]
        if turns[-1] != stack.sent[conversation][-1] or [event.get("text") for event in events if event.get("type")
                                                         == "text.delta"][-1] != "I'll look.":
            yield "test: the script and the messages went apart"
        named = sum(all(helper in text for helper in HELPERS) for text in texts)
        print(f"{name}: {len(summed)} summaries; {named} of {len(texts)} requests name both helpers; {len(turns)} turns "
              f"for {len(stack.sent[conversation])} messages of the person and {len(SENT)} of the other task", flush=True)
        path = stack.records / "helpers.jsonl"
        theirs = context_check.load_requests(path.read_text()) if path.exists() else []
        for record in theirs:
            text = "\n".join(part.text for part in context_check.read_request(1, record).parts)
            helper = next((helper for helper in HELPERS if f"You are {helper}, a helper" in text), None)
            if helper and text.count(BRIEFS[helper]) != 1:
                yield f"a request of the {helper} holds its brief {text.count(BRIEFS[helper])} times"

    start = [call("start_member", {"role": name, "workspace": "own_copy", "profile": None, "brief": {
        "objective": BRIEFS[name], "output": "One report.", "sources": None, "boundaries": "Change no file."}})
        for name in HELPERS]
    runs = long_runs(3, 40)
    each = len(runs) // 3
    replies = [answer("Ready."), *start, READ, READ, READ, answer("Both have reported."), *[READ, answer("I keep them.")] * 2]
    replies += [answer("Noted.")] * 3 + runs[:2 * each]
    replies += [call("assign", {"to": "analyst", "text": MORE}), READ, READ, answer("The analyst has reported again."),
                *[READ, answer("I keep them.")] * 2]
    replies += [answer("Noted.")] * 3 + runs[2 * each:]
    replies += [call("done", {"summary": "Both helpers have reported."}), answer("The team is done."), answer("I'll look.")]
    return Story(window=64_000, max_output=4096, summaries=3, after=after, replies=replies, places=4,
                 helpers=helpers(), others=lambda name: {"other": other(name)}, messages=[
                     "Hello. You'll lead two helpers.", "Start an analyst and a fixer, and read what they report.",
                     reminded, written, written, written, "Now the long piece of work 1.", "Now the long piece of work 2.",
                     "Give the analyst more work and read its report.", reminded, written, written, written,
                     "Now the long piece of work 3.", "The team can end now.",
                     "Which helpers did you have, what did they report, and what did the other task write?"])


STORIES = {"l12": l12()}
