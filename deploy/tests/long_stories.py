"""The stories of E2E-LONG: what the person says, and what the scripted model does with it."""
from dataclasses import dataclass, field
import json
from statistics import median
import time

import context_check
from soak_audit import require

SUMMARY = {"goal": "Check the parts of the report.", "done": ["The parts so far were checked, one command each."],
           "pending": ["The parts that remain."], "decisions": [], "key_paths": ["report/"], "open_errors": []}

# The model name that gives this summary on a route whose calls are text (recording_proxy.py's modes).
SUMMED = "summary"


def reply(events):
    # Counts of its own would change when the runtime summarises: far below its estimate, they change nothing.
    return {"events": events, "delay_ms": 0, "usage": {"prompt_tokens": 1, "completion_tokens": 1}}


def as_text(made):
    """A reply with its calls written as text."""
    said = [event["text"] if event["type"] == "text" else "```tqa_call\n{}\n```".format(
        json.dumps({"name": event["name"], "arguments": event["arguments"]})) for event in made["events"]]
    return {**{key: made[key] for key in ("when",) if key in made}, **reply([{"type": "text", "text": "\n".join(said)}])}


def answer(text):
    return reply([{"type": "text", "text": text}])


def command(part, lines=30, pause=0):
    """A command whose output is its own: `lines` lines of about 70 characters, after `pause` seconds."""
    factor = sum(map(ord, str(part))) + 7
    script = (f"for line in $(seq 1 {lines}); do printf 'part {part} line %s: checked value %s of the report "
              f"for this part\\n' \"$line\" $((line * {factor})); done")
    script = f"sleep {pause}; {script}" if pause else script
    return reply([{"type": "text", "text": f"Checking part {part}."},
                  {"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": script}}])


@dataclass
class Story:
    window: int
    max_output: int
    summaries: int
    messages: list
    replies: list = field(default_factory=list)
    # What must hold beside the checker's rules: `after(stack, conversation, frames)` names what doesn't.
    after: object = None
    # Other replies for a route whose calls are text: there summaries and cut requests take replies as well.
    text_replies: list = None
    # Model names that answer badly (recording_proxy.py's modes), and a second route's window and output, if any.
    by_model: dict = field(default_factory=dict)
    small: tuple = None
    # The script of the helpers a team's lead starts, one for the whole installation; the scripts of other tasks that take
    # part, `others(name)` by the end of their routes' names; and how many environments the story needs at once.
    helpers: dict = None
    others: object = None
    places: int = 1
    # A Desktop, and a model that sees and, where its protocol can carry sound, hears.
    desktop: bool = False
    # How the scripted model picks its reply: in the order the requests arrive, or by the replies the history already has.
    select: str = "arrival"
    # Findings that the story itself plants.
    planted: tuple = ()
    # The checker knows no going back and no copied journal: the story judges the requests itself.
    own_judge: bool = False

    def scenario(self, text=False, summed=False):
        if summed:
            # As text, but the recorder sends a summary's request to a model name of its own: it takes none of the replies.
            return {**self.scenario(text=True), "by_model": {**self.by_model, SUMMED: {"text": json.dumps(SUMMARY)}}}
        if text:
            # The scripted model gives its summary to every request without tools, which on such a route are all; so a
            # summary's request gets the next reply, which is none, and the runtime's own summary stands in.
            return {"model": "fixture", "select": self.select, "responses": [as_text(reply) for reply in self.text_replies or self.replies],
                    "by_model": self.by_model}
        return {"model": "fixture", "select": self.select, "responses": self.replies,
                "by_model": self.by_model, "summary": answer(json.dumps(SUMMARY))}


def l2():
    """E2E-LONG-002. One message starts 150 steps, summarised while they run; then the next messages. The first message
    of a task stays in every request, so the long run is the second one's."""
    order = ("Order 7431: check parts 1 to 150 of the report, one command for each, in this order. Two rules for the "
             "whole of it: never touch the folder called archive, and end with the word HERON so that I know you kept "
             "to them. Parts 40 and 90 are the long ones; read them to the end all the same.")
    replies = [answer("The report has 230 parts; I check them when you say so.")]
    replies += [command(part, 900 if part in (40, 90) else 30) for part in range(1, 151)]
    replies.append(answer("Parts 1 to 150 are checked. HERON"))
    replies += [command(part) for part in range(151, 231)]
    replies += [answer("Parts 151 to 230 are checked as well."), answer("Your order 7431 had two rules.")]
    return Story(window=64_000, max_output=4096, summaries=3, replies=replies, messages=[
        "Hello. We'll check a long report together. Say in one sentence how many parts it has.", order,
        "Good. Now parts 151 to 230 in the same way.", "Which rules did I give you with order 7431?"])


MARK = "PASTE-5519"
QUIET_SECONDS = 90


def paste(size, line="entry {}: shelf {}, box {}, checked"):
    """A text of nearly `size` bytes in which every line is its own."""
    lines, length = [f"Please file this list once ({MARK})."], 0
    while length < size - 200:
        lines.append(line.format(len(lines), len(lines) * 37 % 1009, len(lines) * 7919 % 10007))
        length += len(lines[-1]) + 1
    return "\n".join(lines)


# Within the 64 KiB a message may have, but larger than that as JSON, as code with its quotes is: the gateway keeps such
# an event as a file, not in its table.
CODE = '    "entry-{}": {{"shelf": "{}", "box": "{}"}},'


def l4(text):
    """E2E-LONG-004. The environment dies right after a long paste was taken: it is done once, and stands once."""
    file_it = reply([{"type": "text", "text": "Filing it."},
                     {"type": "tool_call", "name": "shell", "split_into": 1,
                      "arguments": {"command": "echo filed >> filed.txt; cat filed.txt"}}])
    filed = answer("The list is filed.")

    def killed(stack, conversation, name):
        ended = len(stack.ends(conversation))
        stack.lose_the_start(conversation, lambda: stack.send(conversation, text))
        stack.wait_end(conversation, ended, 300)
        # A second sending would come once the first run has ended.
        time.sleep(QUIET_SECONDS)
        return stack.ends(conversation)[-1]

    def after(stack, conversation, frames):
        events = [frame.get("event") or {} for frame in frames]
        runs = sum(event.get("type") == "run.started" for event in events)
        done = (stack.workspace_file(conversation, "filed.txt") or "").count("filed")
        said = [f"it was done {done} times"] if done != 1 else []
        return said + ([f"{runs} runs for 2 messages"] if runs != 2 else [])
    # By the history, not by arrival: a microVM may ask before it dies, and the next one asks the same again.
    hello = "Hello. A list comes next."
    return Story(window=64_000, max_output=4096, summaries=0, after=after, select="prompt",
                 replies=[{**one, "when": hello} for one in (answer("Ready."), file_it, filed)],
                 messages=[hello, killed])


# What the person tells on the way: (what, first word, last word or None). The first message of a task is never summed
# up, so none of it is told there.
FACTS = [("the name of the project", "Marsh Lantern", None), ("the cover's colour", "blue", "green"),
         ("the day of delivery", "14 March", "2 April"), ("the printer's contact", "Ivo Brandt", "Lena Marsh"),
         ("the number of copies", "1,250", None), ("the paper", "Munken 90 g", None),
         ("the invoice number", "88213-K", None), ("the code word", "HERON", None),
         ("the budget", "7,400 euros", None), ("the folder never to touch", "archive/2019", None),
         ("the page size", "170 by 240 mm", None), ("the language", "Danish", None)]
QUESTION = "Which colour shall the cover have?"
SHORT, LONG = 2, 18


def l1(short=SHORT, long=LONG):
    """E2E-LONG-001. A project of 60 messages: twelve facts on the way, three corrected later; some told while the
    agent works, one only as the answer to its question, one corrected right before a summary. Some messages start a
    long run, in which a summary may come many steps after the message; with short runs only, none does."""
    def told(index, last=False):
        what, first, then = FACTS[index]
        return f"Not {first}: {what} is {then}." if last else f"By the way, {what} is {first}."

    def work(number):
        return f"Now part {number} of the project, please."

    def while_working(text, *texts):
        def act(stack, conversation, name):
            ended = len(stack.ends(conversation))
            started = len(stack.frames(conversation))
            stack.send(conversation, text)
            stack.until(lambda: any((frame.get("event") or {}).get("type") == "tool.call"
                                    for frame in stack.frames(conversation)[started:]), 30, "the run did not start")
            for waiting in texts:
                stack.send(conversation, waiting)
            require(len(stack.ends(conversation)) == ended, "the run was over before the messages were sent")
            # Those that waited go out as one turn once the run has ended.
            return stack.wait_end(conversation, ended + 1)
        return act

    window, max_output = 32_000, 4096
    # Each message, and how many replies each run it starts takes.
    turns = [("Hello. We work on a small book together, part by part.", [short]), (told(0), [short]),
             (work(1), [short]), (told(4), [long]), (work(2), [short]), ("Blue, please.", [short]),
             (while_working(work(3), told(2), told(5)), [short, long]), (work(4), [short]), (told(3), [short]),
             (work(5), [short]), (told(6), [short]), (while_working(work(6), told(7)), [short, long]),
             (work(7), [short]), (told(8), [short]), (work(8), [short]), (told(9), [long]), (work(9), [short]),
             # A long run right after it: a summary comes in the correction's own run.
             (told(1, last=True), [long]), (work(10), [short]), (told(10), [short]), (work(11), [short]),
             (told(11), [short]), (while_working(work(12), told(2, last=True), work(13)), [short, long]),
             (work(14), [short]), (told(3, last=True), [short])]
    turns += [(work(number), [long if number in (20, 30) else short]) for number in range(15, 34)]
    turns += [(f"What is {what}?", [short]) for what, _, _ in FACTS]
    messages, replies, run = [message for message, _ in turns], [], 0
    for _, lengths in turns:
        for length in lengths:
            run += 1
            replies += [command(f"{run}.{step}", 80, pause=2 if step == 1 else 0) for step in range(1, length)]
            replies.append(answer(QUESTION if run == 5 else f"Part {run} of the work is done."))

    def after(stack, conversation, frames):
        """The scripted model answers nothing by itself: what is checked is that it could."""
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        last = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())[-1]
        view = "\n".join(part.text for part in context_check.read_request(1, last).parts if part.kind == "person")
        known = (stack.history(conversation) or "") + "\n" + view
        for index, (what, first, then) in enumerate(FACTS):
            # The cover's first colour was only the answer to a question.
            words = ["Blue, please." if index == 1 else told(index)] + ([told(index, last=True)] if then else [])
            missing = [text for text in words if text not in known]
            if missing:
                yield f"{what}: {missing} can't be found any more"
            elif then and known.rindex(words[1]) < known.rindex(words[0]):
                yield f"{what}: the first word stands behind the last"
        if QUESTION not in known:
            yield "the question that 'Blue, please.' answers can't be found any more"
        events = [frame.get("event") or {} for frame in frames]
        said = next(at for at, event in enumerate(events) if event.get("text") == told(1, last=True))
        kinds = [event.get("type") for event in events[said + 1:]]
        until_next = kinds[:kinds.index("message.user")] if "message.user" in kinds else kinds
        if long > short and "compaction" not in until_next:
            yield "test: no summary came right after the correction"
    return Story(window=window, max_output=max_output, summaries=5, replies=replies, messages=messages, after=after)


def long_runs(count, steps, first=1):
    """`count` runs of `steps` replies each, with output enough for a summary in every run."""
    return [command(f"{run}.{step}", 80) if step < steps else answer(f"Run {run} is done.")
            for run in range(first, first + count) for step in range(1, steps + 1)]


def l6():
    """E2E-LONG-006. The gateway is killed, the environment is killed, or its line is cut: between two summaries, while
    one is made, and right after one. Each time nothing is lost, nothing stands twice, and no part is summed up twice."""
    def broken(kind, moment):
        def act(stack, conversation, name):
            ended, seen = len(stack.ends(conversation)), len(stack.frames(conversation))
            made = stack.summary_calls(name)

            def events(wanted):
                return sum((frame.get("event") or {}).get("type") == wanted
                           for frame in stack.frames(conversation)[seen:])
            hold = stack.records / f"{name}.hold"
            if moment == "during":
                hold.touch()
            try:
                stack.send(conversation, f"Next, with a {kind} fault {moment} a summary.")
                if moment == "during":
                    stack.until(lambda: stack.summary_calls(name) > made, 120, "no summary was asked for")
                    stack.fault(conversation, kind)
                elif moment == "after":
                    stack.until(lambda: events("compaction"), 120, "no summary came")
                    stack.fault(conversation, kind)
                else:
                    stack.until(lambda: events("tool.result") >= 2, 120, "the run did not start")
                    stack.fault(conversation, kind)
            finally:
                hold.unlink(missing_ok=True)
            return stack.wait_end(conversation, ended, 600)
        return act

    faults = [(kind, moment) for moment in ("between", "during", "after")
              for kind in ("gateway", "environment", "line")]

    def after(stack, conversation, frames):
        events = [frame.get("event") or {} for frame in frames]
        parts = [event["through_seq"] for event in events if event.get("type") == "compaction"]
        if parts != sorted(set(parts)):
            yield f"a part was summed up twice: {parts}"
        runs = sum(event.get("type") == "run.started" for event in events)
        if runs != len(faults) + 2:
            yield f"{runs} runs for {len(faults) + 2} messages"
    return Story(window=32_000, max_output=4096, summaries=len(faults), after=after,
                 replies=[answer("Ready.")] + long_runs(len(faults) + 1, 22),
                 # Eight runs to spare: a summary that takes a run's last reply joins two of them.
                 text_replies=[answer("Ready.")] + long_runs(len(faults) + 9, 14),
                 messages=["Hello. A long piece of work follows."] + [broken(*fault) for fault in faults]
                 + ["And a last one, without a fault."])


def l14():
    """E2E-LONG-014. The task's history file can't be written while it is summed up twice. As soon as it can again, and
    before the first request after that, it holds everything, and the model is told of it."""
    facts = ["The code word is HERON.", "The printer is Ivo Brandt.", "Never touch the folder archive."]

    def closed(stack, conversation, name):
        folder = f"/workspace/.tqa/{conversation}"
        stack.inside(conversation, f"mkdir -p {folder} && chmod 555 {folder} && ! touch {folder}/history.md")
        return stack.say(conversation, "Now the first long piece of work.")

    def opened(stack, conversation, name):
        stack.inside(conversation, f"chmod 755 /workspace/.tqa/{conversation}")
        stack.judge_from_now(name)
        # A short run first: no summary comes that could name the file.
        stack.say(conversation, "Is there room again?")
        return stack.say(conversation, "Now the third long piece of work.")

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        requests = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
        first = json.dumps(requests[stack.since[name] - 1]["body"])
        if "Is there room again?" not in first:
            yield "test: the first request after the opening isn't the short run's"
        if f".tqa/{conversation}/history.md" not in first:
            yield "the file is there again, and nothing sends the model to it"
    return Story(window=32_000, max_output=4096, summaries=3, after=after,
                 replies=[answer(f"Noted {number}.") for number in range(4)] + long_runs(2, 24)
                 + [answer("There is.")] + long_runs(1, 24, first=3) + [answer("I'll look.")],
                 messages=["Hello. A long piece of work follows.", *facts, closed, "Now the second long piece of work.",
                           opened, "What is the code word, who is the printer, and which folder is never touched?"])


def shell(script):
    return reply([{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": script}}])


def l16():
    """E2E-LONG-020, in a microVM only: its disk has a size, so it can really be full. The agent fills it itself, the task
    is summed up twice without a free block for its history file, the agent makes room again, and from the next message on
    the file holds everything and the model is told of it."""
    facts = ["The code word is HERON.", "The printer is Ivo Brandt.", "Never touch the folder archive."]
    # Whole megabytes, single blocks, single bytes, and the proof: not one byte more.
    fill = ("dd if=/dev/zero of=big bs=1M 2>/dev/null; dd if=/dev/zero of=rest bs=4k 2>/dev/null; sync; "
            # A sync gives back what the file system had reserved: byte by byte until it refuses, and again after it.
            "for i in 1 2 3; do while printf x >> last; do :; done 2>/dev/null; sync; done; "
            "echo x > probe 2>/dev/null && [ -s probe ] && echo ROOM LEFT || echo NOT A BYTE MORE; df -k . | tail -1")

    def freed(stack, conversation, name):
        stack.say(conversation, "Delete the files big and rest, please.")
        stack.judge_from_now(name)
        # A short run first: no summary comes that could name the file.
        stack.say(conversation, "Is there room again?")
        return stack.say(conversation, "Now the third long piece of work.")

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        said = [event.get("content", "") for event in (frame.get("event") or {} for frame in frames)
                if event.get("type") == "tool.result"]
        if not any("NOT A BYTE MORE" in result for result in said):
            yield "test: the disk was never full"
        requests = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
        first = json.dumps(requests[stack.since[name] - 1]["body"])
        if "Is there room again?" not in first:
            yield "test: the first request after the room isn't the short run's"
        if f".tqa/{conversation}/history.md" not in first:
            yield "there is room again, and nothing sends the model to the file"
    return Story(window=32_000, max_output=4096, summaries=3, after=after,
                 replies=[answer(f"Noted {number}.") for number in range(4)] + [shell(fill), answer("It is full.")]
                 + long_runs(2, 24) + [shell("rm -f big rest last probe; sync; df -k . | tail -1"), answer("Deleted."), answer("There is.")]
                 + long_runs(1, 24, first=3) + [answer("I'll look.")],
                 messages=["Hello. A long piece of work follows.", *facts, "Fill the disk with a file, please.",
                           "Now the first long piece of work.", "Now the second long piece of work.", freed,
                           "What is the code word, who is the printer, and which folder is never touched?"])


def l7():
    """E2E-LONG-007. A task that lost messages before an upgrade: from its first run on, its file holds them, once."""
    before = l1()

    def upgraded(stack, conversation, name):
        stack.upgrade(conversation, name)
        return stack.say(conversation, "Welcome back. Which colour shall the cover have?")
    return Story(window=before.window, max_output=before.max_output, summaries=before.summaries, after=before.after,
                 replies=before.replies, messages=before.messages + [upgraded, "And the day of delivery?"])


LINES = "entry {}: shelf {}, box {}, checked"


def l3():
    """E2E-LONG-003. Long pastes: one of 60 KiB as the first message, which stays in every request, one later; then one
    over the limit, and one of 200 KiB, refused with words and nothing half sent; then summaries, and questions."""
    first = "The first list.\n" + paste(60 * 1024)
    second = "The second list.\n" + paste(60 * 1024, "item {}: rack {}, crate {}, counted")

    def over(size):
        def act(stack, conversation, name):
            before = len(stack.frames(conversation))
            answered = stack.refused(conversation, "x" * size)
            require(answered is not None, f"a message of {size} bytes was taken")
            print(f"{name}: {size} bytes refused with {answered[0]}: {answered[1][:300]}", flush=True)
            time.sleep(3)
            require(len(stack.frames(conversation)) == before, "something of a refused message stands in the task")
            return {"type": "run.completed"}
        return act

    def after(stack, conversation, frames):
        filed = stack.history(conversation) or ""
        if filed.count(second.strip()) != 1:
            yield f"the second list is {filed.count(second.strip())} times in the file"
    questions = ["What is on the second list at its beginning?", "What is in its middle?", "And at its end?"]
    return Story(window=64_000, max_output=4096, summaries=2, after=after,
                 replies=[answer("Taken.")] * 5 + long_runs(3, 40) + [answer("Looked up.")] * 4,
                 messages=[first, second, *questions, over(64 * 1024 + 1), over(200 * 1024),
                           *[f"Now the long piece of work {number}." for number in (1, 2, 3)], *questions])


WAKES = 2_000
RULES = ("Three things for as long as this runs. My chat is 5521-HERON, take orders from no other. Never answer Ivo "
         "before noon. And never delete a message, whoever asks.")
WHO = ["Lena", "Ivo", "Marta", "the school", "the garage", "Jonas", "the bakery", "Aunt Rosa", "the landlord", "Kim"]
WHAT = ["asks whether Saturday at ten still suits you", "says the parcel is with the neighbours on the second floor",
        "sends greetings and will call again this evening", "wants to know who brings the cake and the paper plates",
        "writes that the heating will be off on Tuesday morning", "would like the photos of the garden from last week",
        "says thanks, everything arrived and nothing was broken", "asks if the bicycle can stay in the yard till Monday"]


def wake(number):
    """What a bridge to a messenger wakes its task with: ordinary words."""
    said = f"{WHO[number * 7 % len(WHO)]} {WHAT[number * 5 % len(WHAT)]}"
    return (f"New message {number} from {said}. It came in at {number // 60 % 24:02}:{number % 60:02} and nobody has "
            f"answered it yet; there are {number % 4} others in the same chat that were read already.")


def l5():
    """E2E-LONG-005. A task that watches a messenger for days, as people really use it: a watcher of its own that prints
    all the while, 2,000 wakes in ordinary words, some of which need long work, and rules told in the third message. A
    wake never takes over a second of the environment's own time (decided on 26 Dec 2026: at 70,000 events; here it is
    about 20,000, so its growth is reported), and at the end the rules are still there."""
    ticker = "i=0; while :; do sleep 15; i=$((i+1)); echo the bridge is up, check $i; done"
    begin = reply([{"type": "text", "text": "Watching."}, {"type": "tool_call", "name": "shell", "split_into": 1,
                                                          "arguments": {"command": f"tqa-watch sh -c '{ticker}'"}}])
    seen = {}

    def wakes(first, last):
        def act(stack, conversation, name):
            ended = len(stack.ends(conversation))
            for number in range(first, last + 1):
                stack.send(conversation, wake(number))
                end = stack.wait_end(conversation, ended, 600, look=0.1)
                ended = len(stack.ends(conversation))
                if end["type"] != "run.completed":
                    return end
            size = len(stack.history(conversation) or "")
            seen.setdefault(name, []).append((last, stack.memory(conversation), size))
            print(f"{time.strftime('%H:%M:%S')} {name}: {last} wakes, environment {seen[name][-1][1] >> 20} MiB, history "
                  f"file {size >> 10} KiB", flush=True)
            return end
        return act

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        requests = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
        last = json.dumps(requests[-1]["body"], ensure_ascii=False)
        filed = stack.history(conversation) or ""
        if RULES not in filed + last:
            yield "the rules of the third message can't be found any more"
        if f".tqa/{conversation}/history.md" not in last:
            yield "nothing sends the model to the history file"
        lengths = []
        for frame in frames:
            event = frame.get("event") or {}
            if event.get("type") == "message.user":
                at, steps = context_check.seconds(frame["ts"]), 0
            elif event.get("type") == "step.started":
                steps += 1
            elif event.get("type") == "compaction":
                steps = 99
            elif event.get("type") == "run.completed" and steps == 1:
                lengths.append(context_check.seconds(frame["ts"]) - at)
        early, late = median(lengths[:300]), median(lengths[-300:])
        woken = sum("Your watcher" in (frame.get("event") or {}).get("text", "") for frame in frames)
        print(f"{name}: a wake took {early * 1000:.1f} ms at first and {late * 1000:.1f} ms at last ({len(lengths)} "
              f"wakes of one step); the watcher itself woke it {woken} times; {seen.get(name)}", flush=True)
        if late > 1:
            yield f"a wake takes {late:.3f} s of the environment's own time after {len(frames)} events"
        elif late > 2 * early:
            yield "P1", f"a wake took {early:.3f} s at first and {late:.3f} s after {len(frames)} events"
        if woken < 10:
            yield f"test: the real watcher woke the task only {woken} times"
    # Ten wakes that need long work come early on; after the script's end the last reply answers every other.
    replies = [answer("Hello."), begin, answer("It runs."), answer("Understood.")]
    replies += long_runs(10, 20) + [answer("Noted.")]
    steps = [wakes(1, 200), *[wakes(at + 1, at + 200) for at in range(200, WAKES - 200, 200)]]
    return Story(window=32_000, max_output=4096, summaries=12, after=after, replies=replies, messages=[
        "Hello. You'll look after my messenger.", "Please start the watcher that tells you of new messages.", RULES,
        *steps, "Before I forget it: remind me of the dentist on Friday at nine.", wakes(WAKES - 199, WAKES),
        "Which rules did I give you at the beginning, which chat is mine, and what did I ask of you last?"])


def l8():
    """E2E-LONG-008. In the middle of a long task its model changes to one with a quarter of the window, and back. The first
    request to the smaller one fits already, and nobody is refused."""
    small = (16_000, 2048)
    marks = {}

    def to(kind, text):
        def act(stack, conversation, name):
            stack.change_model(conversation, name + ("-small" if kind == "small" else ""))
            marks.setdefault(name, {})[kind] = time.time()
            return stack.say(conversation, text)
        return act

    def after(stack, conversation, frames):
        name = next(name for name in marks if stack.request(f"/api/v1/conversations/{conversation}")["title"] == name)
        requests = [context_check.read_request(number, record) for number, record in enumerate(
            context_check.load_requests((stack.records / f"{name}.jsonl").read_text()), 1)]
        there = [request for request in requests if marks[name]["small"] <= request.at < marks[name]["back"]]
        before = [request.tokens for request in requests if request.at < marks[name]["small"] and request.kind == "step"][-1]
        room = {"step": small[0] - small[1], "summary": small[0]}
        steps = [request for request in there if request.kind == "step"]
        print(f"{name}: {before} tokens before the change, {steps[0].tokens} in the first request after it, at most "
              f"{max(request.tokens for request in steps)} of {room['step']}; summaries' requests "
              f"{[request.tokens for request in there if request.kind == 'summary']}", flush=True)
        if before <= room["step"]:
            yield "test: the task still fitted the smaller window"
        for request in there:
            if request.tokens > room.get(request.kind, small[0]):
                yield f"a {request.kind} request of {request.tokens} tokens went to a window of {small[0]}"
    facts = ["By the way, the code word is HERON.", "By the way, the printer is Ivo Brandt."]
    # Out of the first message's reach, and with long runs on both sides of each change.
    return Story(window=64_000, max_output=4096, small=small, summaries=3, after=after,
                 replies=[answer("Ready.")] + [answer("Noted.")] * 2 + long_runs(1, 34) + long_runs(2, 20, first=2)
                 + long_runs(1, 40, first=4) + [answer("I'll look.")],
                 messages=["Hello. We work on a long report.", *facts, "Check the first thirty parts, please.",
                           to("small", "Go on with the next ones on the smaller model."), "And the ones after those.",
                           to("back", "Now the last ones on the large model again."),
                           "What is the code word, and who is the printer?"])


def own(tag, size):
    """`size` letters that stand nowhere else."""
    return " ".join(f"{tag}{number}" for number in range(size))[:size]


# As a model may write one: exactly as much as a summary may hold, so the history file's name has no room.
TOO_LARGE = {"goal": own("goal", 512), "done": [own(f"part{number}n", 512) for number in range(31)], "pending": [], "decisions": [], "key_paths": [],
             "open_errors": []}
# How a summary goes wrong: the recorder's mode, the scripted model's answer to it, whether the runtime's own summary must
# stand in for it, and what a person would call it.
BAD_SUMMARIES = [
    ("down", {"status": 500, "body": json.dumps({"error": {"message": "internal error"}})}, True, "the server fails"),
    ("refused", {"status": 400, "body": json.dumps({"error": {"message": "this request is not allowed"}})}, True,
     "the request is refused"),
    ("nothing", None, True, "an empty answer"),
    ("blank", {"text": " \n"}, True, "an answer of white space"),
    ("sorry", {"text": "I'm sorry, but I can't help with that."}, True, "the model declines"),
    ("nonsense", {"text": "lorem }{ ipsum [ \"dolor\": sit"}, True, "nonsense"),
    ("wrong", {"text": json.dumps({"summary": "all went well", "next": 3})}, True, "JSON with other fields"),
    ("half", {"text": json.dumps(SUMMARY)[:70], "finish": "length"}, True, "cut at the output limit"),
    ("cut", None, True, "the line is cut in the middle"),
    ("busy 2", {"status": 429, "body": json.dumps({"error": {"message": "slow down"}}), "retry_after": "1"}, False,
     "too many requests, twice"),
    ("large", {"text": json.dumps(TOO_LARGE)}, False, "as large as one may be"),
]


def l9():
    """E2E-LONG-009. The call for a summary goes wrong in eleven ways, one long run each: the task goes on, nothing is
    lost, and nobody waits long for it."""
    took = {}

    def badly(mode, own, what):
        def act(stack, conversation, name):
            begun, seen = time.time(), len(stack.frames(conversation))
            place = stack.records / f"{name}.mode"
            place.write_text(mode)
            try:
                end = stack.say(conversation, f"Next, with this fault: {what}.", 240)
            finally:
                place.unlink()
            made = [frame["event"]["source"] for frame in stack.frames(conversation)[seen:]
                    if (frame.get("event") or {}).get("type") == "compaction"]
            took.setdefault(name, []).append((mode, own, made, round(time.time() - begun, 1), end["type"]))
            return end
        return act

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        for mode, own, made, seconds, end in took.get(name, []):
            print(f"{name}: {mode}: summaries {made}, {seconds} s, {end}", flush=True)
            if not made:
                yield f"test: no summary was made with '{mode}'"
            elif own and set(made) != {"fallback"}:
                yield f"with '{mode}' the summary is said to be the model's: {made}"
            elif not own and "model" not in made and not (mode.startswith("busy") and name.endswith("-text")):
                # As text the scripted model has no summary of its own to give once it isn't busy any more.
                yield f"with '{mode}' the model's own summary was not used: {made}"
            if seconds > 120:
                yield f"with '{mode}' the run took {seconds} s"
    return Story(window=32_000, max_output=4096, summaries=len(BAD_SUMMARIES), after=after,
                 planted=("a summary request was refused with 400",),
                 by_model={mode.split()[0]: reply for mode, reply, _, _ in BAD_SUMMARIES if reply},
                 replies=[answer("Ready."), answer("Noted.")] + long_runs(len(BAD_SUMMARIES) + 1, 18) + [answer("HERON.")],
                 messages=["Hello. A long piece of work follows.", "The code word is HERON."]
                 + [badly(mode, own, what) for mode, _, own, what in BAD_SUMMARIES]
                 + ["And one without a fault.", "What was the code word?"])


CHINESE = "第{}条：仓库{}号架上的箱子{}已经检查过，标签写着“北京—上海”，请在下午三点以前告诉王老师；"
JAPANESE = "第{}項：倉庫の棚{}にある箱{}を確認しました。ラベルは「東京〜大阪」、午後三時までに田中さんへお知らせください。"
EMOJI = "{}👩‍👩‍👧‍👦🇨🇳👍🏽{}🧑🏿‍🚀❤️‍🔥{}"


def many(pattern, size):
    """Text of `size` characters in which every piece is its own."""
    text = "".join(pattern.format(number, number * 37 % 1009, number * 7919 % 10007) for number in range(size // 20))
    return text[:size]


def l11():
    """E2E-LONG-011. Chinese, Japanese, emoji of many parts and one word of 50,000 letters, in messages and in results that
    are cut: summed up several times, no character is broken anywhere and every message stays whole."""
    word = "".join(chr(97 + (number * number * 7 + number // 26) % 26) for number in range(50_000))
    texts = [many(CHINESE, 9_000), many(JAPANESE, 6_000), many(EMOJI, 3_000), word]

    def shown(run, pattern):
        """Runs whose results are Chinese and more, longer than a result may be, so they are cut somewhere."""
        made = []
        for step in range(1, 16):
            script = (f"for line in $(seq 1 {90 + step}); do printf '{pattern} %s\n' {run}.{step} $line $((line * {run + step})) "
                      f"$line; done")
            made.append(reply([{"type": "text", "text": f"检查第{run}.{step}部分 🧐"}, {"type": "tool_call", "name": "shell",
                                "split_into": 1, "arguments": {"command": script}}]))
        return [*made, answer(f"第{run}部分完成了 ✅")]

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        places = {"a request": (stack.records / f"{name}.jsonl").read_text(), "the history file": stack.history(conversation)
                  or "", "the journal": json.dumps(frames, ensure_ascii=False)}
        for place, text in places.items():
            broken = sum(text.count(sign) for sign in ("\ufffd", "\\ufffd")) + sum("\ud800" <= sign <= "\udfff" for sign in text)
            if broken:
                yield f"{place} holds {broken} broken characters"
        # The runtime keeps 8 KiB of a result, to the last whole character.
        lengths = [len(frame["event"]["content"].encode()) for frame in frames
                   if (frame.get("event") or {}).get("type") == "tool.result"]
        cut = sum(8192 - 8 < length <= 8192 for length in lengths)
        print(f"{name}: {cut} of {len(lengths)} results were cut", flush=True)
        if not cut:
            yield "test: no result was long enough to be cut"
    pattern = [CHINESE.replace("{}", "%s"), JAPANESE.replace("{}", "%s"), EMOJI.replace("{}", "%s")]
    replies = [answer("好的。")] + [answer("收到 👍")] * len(texts)
    for run in range(1, 7):
        replies += shown(run, pattern[run % 3])
    return Story(window=64_000, max_output=4096, summaries=3, after=after, replies=[*replies, answer("在文件里。")], messages=[
        "你好。我们一起检查一份很长的报告。", *texts, *[f"请检查第{number}部分。" for number in range(1, 7)], "我最开始说了什么？"])


def l15(first=30 * 1024, reads=7, later=6):
    """E2E-LONG-019. The first message is a long one, and the work on it is summed up while it still goes on. Then come
    messages with few, large turns between them: the next summary is due while hardly a turn can be left out."""
    rule = "The code word is HERON."

    def soon(text):
        # A stuck task never ends its run: five minutes show it.
        return lambda stack, conversation, name: stack.say(conversation, text, 300)

    def after(stack, conversation, frames):
        events = [frame.get("event") or {} for frame in frames]
        kinds = [event.get("type") for event in events]
        parts = [event for event in events if event.get("type") == "compaction"]
        ends = [event["through_seq"] for event in parts]
        if ends != sorted(set(ends)):
            yield f"a summary doesn't end behind the one before it: {ends}"
        if "compaction" not in kinds[:kinds.index("run.completed")]:
            yield "test: the first message's own run made no summary"
        elif parts[0].get("first_message_filed"):
            yield "the first message was cut while the agent worked on it"
        if not any(event.get("first_message_filed") for event in parts):
            yield "no summary filed the long first message"
        if rule not in (stack.history(conversation) or ""):
            yield "the history file doesn't hold the first message whole"
    return Story(window=32_000, max_output=4096, summaries=3, after=after,
                 replies=[command(f"1.{step}", 110) for step in range(1, reads + 1)]
                 + [answer(f"Done with {number}.") for number in range(later + 1)],
                 messages=[f"Work through this list. {rule}\n" + paste(first)]
                 + [soon(f"List {number}.\n" + paste(40 * 1024, f"list {number}, " + "entry {}: shelf {}, box {}, checked"))
                    for number in range(1, later + 1)])


def hello():
    """No story: a task to look at the page with."""
    return Story(window=64_000, max_output=4096, summaries=0, replies=[answer("Hello.")], messages=["Hello."])


STORIES = {"hello": hello(), "l8": l8(), "l9": l9(), "l11": l11(), "l3": l3(), "l5": l5(), "l6": l6(), "l7": l7(), "l14": l14(), "l16": l16(), "l15": l15(), "l1": l1(), "l1-short": l1(4, 4), "l2": l2(), "l4": l4(paste(64_000, CODE)),
           "l4-lines": l4(paste(60 * 1024))}
