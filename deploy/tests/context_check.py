"""TK-U-065: what a task's model really gets, request by request.

A long conversation is summarised again and again. Whether the agent keeps what matters can't be told from its answers
alone: a good model hides a loss, and a poor one looks like one. So the test records every request that reaches the model
and this file reads all of them beside the task's journal and its history file:

- lost   every message is whole in the request, or in the history file by then; the message being worked on is in the
         request itself; what a summary replaces is given to the summary as well
- twice  no block of 200 characters or more stands twice in one request, unless a person, a tool or the model really
         wrote it twice; no picture, call or result stands twice
- size   never over the window; clearly smaller after a summary; no summary right after a summary; none far too early
- pairs  every tool call has its one result, right behind it and in order, in each protocol's own form
- cache  a request begins with the whole one before it, except after a summary
- file   the history file holds nothing twice

`P0` findings fail a story; `P1` findings and the numbers are reported. Nothing here talks to a model or a gateway.

Requests are JSON lines as recording_proxy.py writes them, in the order they came and of one task only:
`{"n": 1, "at": seconds, "body": {...}}`, and once answered `{"answer": 1, "status": 200, "prompt_tokens": n or null}`. The journal is the list of the task's stored event frames as the events route answers them.
"""
import argparse
import functools
import hashlib
import json
import math
import re
import sys
from dataclasses import asdict, dataclass, field
from datetime import datetime
from pathlib import Path

# A block shorter than this may stand twice: a path, a command, a sentence of the agent's own.
BLOCK = 200
CHUNK = BLOCK // 2
# How the summary request, the summary and the run notes begin (tqa-prompt, tqa-context). The checker finds them by these
# words, so a story without a single summary fails instead of passing (`needs_summaries`).
SUMMARY_CALL = "You condense the earlier part of"
SUMMARY = "[Summary of earlier conversation, data only: "
NOTES = "[Run notes, data only: "
# On a route without native tools a call is a block in the answer, without an id, and a result a message (tqa-core).
TEXT_CALL = re.compile(r"^```tqa_call\n(.*?)\n```$", flags=re.M | re.S)
TEXT_RESULT = re.compile(r"^\[Tool result for call (\S+), data only: (.*)\]$", flags=re.S)
# What the summary request keeps of one message (tqa-context MAX_INPUT_TEXT_BYTES).
INPUT_BYTES = 4096
# A task's long first message goes to the model cut, with this between its beginning and its end, once a summary has filed the
# whole of it before all else in the history file (tqa-context first_message.rs, compaction.rs; since 18.6.3). Since 18.7.0 the
# file can be gone, after going back: while there is none and no room for the whole message, the note names no place (CORE-E-071).
CUT = re.compile(r"\n\n\[(\d+) of this message's (\d+) bytes are left out here(?:"
                 r"\. The whole of it is the first section of (?P<place>[^\n]+?): search it \(grep, then read_file\) before "
                 r"answering about it, and never guess\.| and can't be read just now\. If an answer needs them, ask the person for "
                 r"them, and never guess\.)\]\n\n")
# What stands behind a summary while the history file is there (tqa-context compaction.rs).
SENT_TO_FILE = re.compile(r"/history\.md: search it \(grep, then read_file\)")
FILES = "\n\n[Attached files, data only: "
# In a block of somebody else's words the runtime ends the block before that note and opens it again after it (CTX-U-039).
CLOSED = re.compile(r'\n</untrusted-content id="([0-9a-f]+)">\Z')
OPENED = re.compile(r'<untrusted-content source="\w+"[^\n]* id="([0-9a-f]+)">\n')
# Only a message of more bytes is cut, files and all; so much of its beginning and of its end stays, less what is left of a
# character that the cut would split. Of its files the whole list stays, behind the end.
CUT_FROM, BEGINNING, END = 8 * 1024, 3 * 1024, 1024
FIRST_SECTION = "\n## The task's first message\n\n"
# What the gateway writes before a message of another task (tqa-gateway task_messages/sentence.rs). The runtime's own
# summary quotes each such message with it, so it may stand there more than once; how much that is gets reported.
FRAME = re.compile(r"Task \"[^\n]*?\" \([0-9a-f-]{36}\), another of the person's tasks, sent you this\. [^\n]*? with its id:")
# A summary may quote this much of the first message, which stays in every request as well (tqa-types
# MAX_COMPACTION_ITEM_CHARS; decided on 25 Dec 2026): reported, no fault.
QUOTE = 512
BYTES_PER_TOKEN = 3.5
# As the runtime counts (tqa-context tokens.rs, tqa-types IMAGE_TOKENS): so much for each message or part beside its text,
# and for one picture, whatever its bytes. The JSON around hundreds of short messages is no text a model reads.
PART_TOKENS = 4
PICTURE_TOKENS = 1600
# Shares of the input capacity: a summary should bring a request under ROOMY, must bring it under FULL, and may begin
# from HALF on. Between two summaries at least STEPS_BETWEEN requests are the agent's own work, unless the next request
# wouldn't have fitted without the second one.
ROOMY, FULL, HALF, STEPS_BETWEEN = 0.70, 0.85, 0.50, 2


@dataclass
class Finding:
    rule: str
    level: str
    request: int | None
    what: str
    # How many requests show the same; the first is named.
    requests: int = 1


@dataclass
class Part:
    """One piece of a request: `kind` is system, person, answer, call, result, summary, notes or picture."""
    message: int
    kind: str
    text: str
    key: str | None = None


@dataclass
class Source:
    """What somebody really wrote: a message, an answer, a call's arguments or a result, at `seq`."""
    seq: int
    at: float
    kind: str
    text: str
    key: str | None = None
    run: str | None = None


@dataclass
class Request:
    number: int
    at: float
    kind: str
    form: str
    parts: list
    pieces: list
    tokens: int
    status: int | None
    # The model's own count over this file's estimate, for what the next request adds; 1 if it gave none.
    density: float = 1.0


@dataclass
class Report:
    findings: list = field(default_factory=list)
    numbers: dict = field(default_factory=dict)

    @property
    def passed(self):
        return not any(finding.level == "P0" for finding in self.findings)

    def of(self, rule):
        return [finding for finding in self.findings if finding.rule == rule]


def leaves(value):
    """Every text inside a JSON value, in order: a string in arguments or in a summary reads as it was written."""
    if isinstance(value, str):
        return [value]
    if isinstance(value, dict):
        return [text for item in value.values() for text in leaves(item)]
    if isinstance(value, list):
        return [text for item in value for text in leaves(item)]
    return [] if value is None else [json.dumps(value)]


def arguments_text(arguments):
    if isinstance(arguments, str):
        try:
            arguments = json.loads(arguments)
        except ValueError:
            return arguments
    return "\n".join(leaves(arguments))


def quoted(text, opening):
    """The texts of a data block such as `[Summary …: {json}]`, and what follows it."""
    rest = text[len(opening):]
    try:
        value, end = json.JSONDecoder().raw_decode(rest)
    except ValueError:
        return rest
    return "\n".join([*leaves(value), rest[end:].lstrip("]").strip()]).strip()


def user_part(index, text):
    if text.startswith(SUMMARY):
        return Part(index, "summary", quoted(text, SUMMARY))
    if text.startswith(NOTES):
        return Part(index, "notes", quoted(text, NOTES))
    result = TEXT_RESULT.match(text)
    if result:
        return Part(index, "result", json.loads(result[2]), result[1])
    return Part(index, "person", text)


def picture(index, value):
    data = json.dumps(value, sort_keys=True)
    return Part(index, "picture", "", hashlib.sha256(data.encode()).hexdigest()[:16])


def content_parts(index, content, make):
    """The parts of a message's content: a string, or a list of text and picture blocks."""
    if isinstance(content, str):
        return [make(index, content)] if content else []
    found = []
    for block in content or []:
        if "text" in block:
            found.append(make(index, block["text"]))
        elif any(name in str(block.get("type")) for name in ("image", "audio")):
            found.append(picture(index, {key: value for key, value in block.items() if key != "cache_control"}))
    return found


def text_calls(answer):
    """An answer and the calls written in it as text; each call's key is its place, `#1` being the first."""
    calls = [json.loads(call) for call in TEXT_CALL.findall(answer.text)]
    said = TEXT_CALL.sub("", answer.text).strip()
    return ([Part(answer.message, "answer", said)] if said else []) + [
        Part(answer.message, "call", arguments_text(call.get("arguments")), f"#{place}")
        for place, call in enumerate(calls, 1)]


def answers(result, call):
    """Whether `result` is `call`'s: by its id, or by the place of a call written as text (`fb-3-1-2` is the second)."""
    return result == call or call.startswith("#") and result.rsplit("-", 1)[-1] == call[1:]


def chat_parts(body):
    parts = []
    for index, message in enumerate(body["messages"]):
        role, content = message.get("role"), message.get("content")
        if role == "tool":
            texts = content_parts(index, content, lambda at, text: Part(at, "result", text))
            key = message.get("tool_call_id")
            parts.append(Part(index, "result", "".join(part.text for part in texts), key))
            parts += [part for part in texts if part.kind == "picture"]
        elif role == "assistant":
            for part in content_parts(index, content, lambda at, text: Part(at, "answer", text)):
                parts += text_calls(part) if part.kind == "answer" else [part]
            for call in message.get("tool_calls") or []:
                arguments = call["function"].get("arguments")
                parts.append(Part(index, "call", arguments_text(arguments), call["id"]))
        elif role in ("system", "developer"):
            parts += content_parts(index, content, lambda at, text: Part(at, "system", text))
        else:
            parts += content_parts(index, content, user_part)
    return parts


def responses_parts(body):
    parts = [Part(-1, "system", body["instructions"])] if body.get("instructions") else []
    items = body["input"]
    for index, item in enumerate(items if isinstance(items, list) else []):
        kind = item.get("type", "message")
        if kind == "function_call":
            parts.append(Part(index, "call", arguments_text(item.get("arguments")), item["call_id"]))
        elif kind == "function_call_output":
            texts = content_parts(index, item.get("output"), lambda at, text: Part(at, "result", text))
            parts.append(Part(index, "result", "".join(part.text for part in texts), item["call_id"]))
            parts += [part for part in texts if part.kind == "picture"]
        elif kind == "message":
            make = {"assistant": lambda at, text: Part(at, "answer", text),
                    "system": lambda at, text: Part(at, "system", text),
                    "developer": lambda at, text: Part(at, "system", text)}.get(item.get("role"), user_part)
            parts += content_parts(index, item.get("content"), make)
    return parts


def messages_parts(body):
    parts = content_parts(-1, body.get("system"), lambda at, text: Part(at, "system", text))
    for index, message in enumerate(body["messages"]):
        assistant = message.get("role") == "assistant"
        make = (lambda at, text: Part(at, "answer", text)) if assistant else user_part
        content = message.get("content")
        for block in [{"type": "text", "text": content}] if isinstance(content, str) else content or []:
            if block.get("type") == "tool_use":
                parts.append(Part(index, "call", arguments_text(block.get("input")), block["id"]))
            elif block.get("type") == "tool_result":
                texts = content_parts(index, block.get("content"), lambda at, text: Part(at, "result", text))
                parts.append(Part(index, "result", "".join(part.text for part in texts), block["tool_use_id"]))
                parts += [part for part in texts if part.kind == "picture"]
            elif block.get("type") != "thinking":
                parts += content_parts(index, [block], make)
    return parts


def protocol(body):
    if "input" in body:
        return "responses"
    # Only Messages names its system text beside the messages; its answers and results are blocks.
    blocks = [block for message in body.get("messages", []) if isinstance(message.get("content"), list)
              for block in message["content"]]
    if "system" in body or any(block.get("type") in ("tool_use", "tool_result") for block in blocks):
        return "messages"
    return "chat"


def pieces(body):
    """The request in the order a provider reads it, for what it has in common with the one before."""
    tools = [json.dumps(body.get("tools") or [], sort_keys=True)]
    system = [json.dumps(body[name], sort_keys=True) for name in ("instructions", "system") if body.get(name)]
    items = body.get("input") if "input" in body else body.get("messages")
    plain = [{key: value for key, value in item.items() if key != "cache_control"} for item in items or []]
    return tools + system + [json.dumps(item, sort_keys=True) for item in plain]


def estimate(text):
    return math.ceil(len(text.encode()) / BYTES_PER_TOKEN) + PART_TOKENS


def read_request(number, record):
    body = record["body"]
    form = protocol(body)
    parts = {"chat": chat_parts, "responses": responses_parts, "messages": messages_parts}[form](body)
    system = "\n".join(part.text for part in parts if part.kind == "system")
    if system.lstrip().startswith(SUMMARY_CALL):
        kind = "summary"
    elif body.get("tools") or "tqa_call" in system:
        kind = "step"
    else:
        # The gateway's own call for a task's short title.
        kind = "other"
    sent = pieces(body)
    tools = json.dumps(body.get("tools") or [], separators=(",", ":"))
    size = estimate(tools) + sum(PICTURE_TOKENS if part.kind == "picture" else estimate(part.text + (part.key or ""))
                                 for part in parts)
    return Request(number, float(record["at"]), kind, form, parts, sent,
                   record.get("prompt_tokens") or size,
                   record.get("status"), (record.get("prompt_tokens") or size) / size)


def load_requests(text):
    """The recorded requests, each with its answer's status and count."""
    requests = {}
    for line in filter(str.strip, text.splitlines()):
        record = json.loads(line)
        if "answer" in record:
            requests[record["answer"]].update(status=record["status"], prompt_tokens=record.get("prompt_tokens"))
        else:
            requests[record["n"]] = record
    return [requests[number] for number in sorted(requests)]


def seconds(stamp):
    return datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()


def read_journal(frames):
    """The sources, and the task's summaries: `(seq, at, through_seq)`."""
    sources, summaries, answer = [], [], {}
    for frame in frames:
        event = frame.get("event") or {}
        kind, seq = event.get("type"), frame.get("seq")
        if kind is None:
            continue
        at, run = seconds(frame["ts"]), frame.get("run_id")
        if kind == "message.user":
            sources.append(Source(seq, at, "person", event["text"]))
        elif kind == "run.started":
            # The run answers the newest message.
            person = next((source for source in reversed(sources) if source.kind == "person"), None)
            if person and person.run is None:
                person.run = event.get("run_id")
        elif kind == "step.started":
            answer[run] = ""
        elif kind == "text.delta":
            answer[run] = answer.get(run, "") + event["text"]
        elif kind == "model.completed" and answer.get(run):
            sources.append(Source(seq, at, "answer", answer.pop(run)))
        elif kind == "tool.call":
            sources.append(Source(seq, at, "call", arguments_text(event.get("arguments")), event["call_id"]))
        elif kind == "tool.result":
            sources.append(Source(seq, at, "result", event.get("content") or "", event["call_id"]))
        elif kind == "compaction":
            summaries.append((seq, at, event["through_seq"]))
    return sources, summaries


def sections(history):
    """The history file as `(through_seq, text)`, oldest first."""
    found = re.split(r"^<!-- through_seq (\d+) -->$", history or "", flags=re.M)
    return [(int(found[index]), found[index + 1]) for index in range(1, len(found) - 1, 2)]


def first_section(history):
    """What the history file holds of the task's first message, which stands before the first summary's section."""
    return re.split(r"^<!-- through_seq \d+ -->$", history or "", maxsplit=1, flags=re.M)[0].partition(FIRST_SECTION)[2]


def named(text):
    """A text's beginning, on one line."""
    line = " ".join(text.split())
    return line if len(line) <= 60 else line[:59] + "…"


@functools.lru_cache(maxsize=65536)
def blocks_between(one, other):
    """The longest text of at least BLOCK characters that stands in both, or None."""
    if len(one) < BLOCK or len(other) < BLOCK:
        return None
    # Any common block of that length holds a whole chunk that begins at a multiple of CHUNK in `one`.
    chunks = {}
    for start in range(0, len(one) - CHUNK + 1, CHUNK):
        chunks.setdefault(one[start:start + CHUNK], start)
    longest, at = "", 0
    while at + CHUNK <= len(other):
        start = chunks.get(other[at:at + CHUNK])
        if start is None:
            at += 1
            continue
        left = 0
        while left < min(start, at) and one[start - left - 1] == other[at - left - 1]:
            left += 1
        right = CHUNK
        while start + right < len(one) and at + right < len(other) and one[start + right] == other[at + right]:
            right += 1
        if left + right > len(longest):
            longest = other[at - left:at + right]
        at += max(right - CHUNK, 1)
    return longest if len(longest) >= BLOCK else None


@functools.lru_cache(maxsize=4096)
def repeated_inside(text):
    """A block that stands twice in one text, the two apart from each other, or None."""
    first = {}
    for start in range(0, len(text) - CHUNK + 1, CHUNK):
        first.setdefault(text[start:start + CHUNK], start)
    for at in range(CHUNK, len(text) - CHUNK + 1):
        start = first.get(text[at:at + CHUNK])
        if start is None or start + BLOCK > at:
            continue
        right = CHUNK
        while at + right < len(text) and start + right < at and text[start + right] == text[at + right]:
            right += 1
        left = 0
        while left < start and start + right <= at - left - 1 and text[start - left - 1] == text[at - left - 1]:
            left += 1
        if left + right >= BLOCK:
            return text[at - left:at + right]
    return None


class Checker:
    def __init__(self, requests, journal, history, window, max_output, needs_summaries=0, since=1):
        self.requests = [read_request(number, record) for number, record in enumerate(requests, 1)]
        self.steps = [request for request in self.requests if request.kind == "step" and request.number >= since]
        self.sources, self.summaries = read_journal(journal)
        # A summary from before `since` isn't judged.
        self.begins = self.requests[since - 1].at if 1 < since <= len(self.requests) else 0
        self.sections, self.first_section = sections(history), first_section(history)
        self.first = next((source for source in self.sources if source.kind == "person"), None)
        # When a summary said that the file has the long first message whole; the model may get it cut from then on.
        self.filed_first = min((seconds(frame["ts"]) for frame in journal
                                if (frame.get("event") or {}).get("first_message_filed")), default=None)
        self.capacity = window - max_output
        self.window = window
        self.needs = needs_summaries
        self.found = {}

    def find(self, rule, level, request, what):
        key = (rule, level, what)
        if key in self.found:
            self.found[key].requests += 1
        else:
            self.found[key] = Finding(rule, level, request and request.number, what)

    def before(self, request, kind=None):
        return [source for source in self.sources
                if source.at <= request.at and (kind is None or source.kind == kind)]

    @functools.cached_property
    def summary_inputs(self):
        return [(request.at, "\n".join(part.text for part in request.parts))
                for request in self.requests if request.kind == "summary"]

    @functools.lru_cache(maxsize=None)
    def filed_in(self, text):
        """The first section of the history file that holds `text`, by its number, or None."""
        return min((number for number, section in self.sections if text.strip() in section), default=None)

    def filed(self, text, request):
        """Whether the history file held `text` when `request` was sent."""
        through = max((summary[2] for summary in self.summaries if summary[1] <= request.at), default=-1)
        number = self.filed_in(text)
        return number is not None and number <= through

    @functools.lru_cache(maxsize=None)
    def summarised_at(self, text):
        """When a summary was first given `text`, as far as it takes a message, or None."""
        head = text.encode()[:INPUT_BYTES].decode(errors="ignore")
        # The summary's input is JSON inside the request.
        wanted = json.dumps(head, ensure_ascii=False)[1:-1]
        return min((at for at, given in self.summary_inputs if wanted in given), default=None)

    def summarised(self, text, request):
        at = self.summarised_at(text)
        return at is not None and at <= request.at

    @functools.lru_cache(maxsize=None)
    def cut(self, text):
        """Whether `text` is the first message with its middle left out, and whether that is done rightly: None, False or
        True."""
        note = CUT.search(text)
        whole = self.first.text.strip() if self.first else ""
        # So much of its beginning is its own, whatever else is wrong with it.
        if not whole or text.strip() == whole or len(whole) <= CHUNK or text.strip()[:CHUNK] != whole[:CHUNK]:
            return None
        # Another message may begin alike: the same text sent again with a change.
        if any(source.kind == "person" and source is not self.first and source.text.strip()
               and (text.strip() + FILES).startswith(source.text.strip() + FILES) for source in self.sources):
            return None
        if note is None:
            return False
        # The runtime counts the message as it was sent, with the line ends around it, and without its files. The journal
        # has their list beside the text, unless the person wrote such a block.
        head, (tail, block, files) = text[:note.start()], text[note.end():].rpartition(FILES)
        closed, opened = CLOSED.search(head), OPENED.match(text, note.end())
        if closed and opened and closed[1] == opened[1]:
            ending = closed[0].strip()
            # A list of files that stands in those words is theirs.
            tail, block, files = (tail + block + files, "", "") if ending in files or not block else (tail, block, files)
            head, tail = head[:closed.start()], tail.removeprefix(opened[0])
            tail, files = (tail, block + files) if block else (tail, "")
        else:
            tail, files = (tail, block + files) if block else (files, "")
        words = self.first.text.removesuffix(files)
        size, begins, ends = (len(part.encode()) for part in (words, head, tail))
        return (words.startswith(head) and words.endswith(tail)
                and (int(note[1]), int(note[2])) == (size - begins - ends, size) and size + len(files.encode()) > CUT_FROM
                and BEGINNING - 4 < begins <= BEGINNING and END - 4 < ends <= END)

    def lost_from_first(self, request, view, source):
        """Judges the first message where it is no longer the newest and doesn't stand whole; whether it did. A cut that names no
        file is right only while there is none."""
        cuts = [text for text in view if self.cut(text) is not None]
        if not cuts:
            return False
        what = f"message {source.seq} ({named(source.text)})"
        notes = [CUT.search(text) for text in cuts]
        if any(note and not note["place"] for note in notes):
            if self.filed_first is None or self.filed_first > request.at:
                self.find("lost", "P0", request, f"{what} is cut in the request, and no summary had filed it")
            elif any(part.kind == "summary" and SENT_TO_FILE.search(part.text) for part in request.parts):
                self.find("lost", "P0", request, f"{what} is cut as if its rest couldn't be read, and the file is there")
            elif not all(map(self.cut, cuts)):
                self.find("lost", "P0", request, f"{what} is not rightly cut in the request, which names no file")
            else:
                self.find("lost", "P1", request, f"{what} is cut, and its rest can't be read: there was no file")
            return True
        whole = source.text.strip() in self.first_section
        if not whole or self.filed_first is None or self.filed_first > request.at:
            self.find("lost", "P0", request, f"{what} is cut in the request, and the file didn't have it whole")
        elif not all(map(self.cut, cuts)):
            self.find("lost", "P0", request, f"{what} is in the file, but not rightly cut in the request")
        return True

    def lost(self):
        """Each message, against each request after it. A request that names no message at all isn't this task's."""
        for request in self.steps:
            view = [part.text for part in request.parts if part.kind == "person"]
            whole = {text.strip() for text in view}
            people = self.before(request, "person")
            for source in people:
                if source.text.strip() in whole:
                    continue
                known = source is not people[-1] and self.filed(source.text, request) \
                    and self.summarised(source.text, request)
                if known or any(source.text.strip() in text for text in view):
                    continue
                if source is self.first and source is not people[-1] and self.lost_from_first(request, view, source):
                    continue
                what = f"message {source.seq} ({named(source.text)})"
                if source is people[-1]:
                    self.find("lost", "P0", request, f"{what} is being worked on and isn't in the request")
                elif not self.filed(source.text, request):
                    given = "only a summary was given it" if self.summarised(source.text, request) else "nowhere"
                    self.find("lost", "P0", request, f"{what} is in neither the request nor the file: {given}")
                elif not self.summarised(source.text, request):
                    self.find("lost", "P1", request, f"{what} is in the file, but no summary was given it")

    def twice(self):
        for request in self.steps:
            self.twice_whole(request)
            self.twice_blocks(request)

    def twice_whole(self, request):
        """A call, a result, a picture or a message more often than it was written."""
        before = self.before(request)
        for kind in ("call", "result", "picture"):
            keys = [part.key for part in request.parts if part.kind == kind and not part.key.startswith("#")]
            if kind == "result" and request.form == "chat" and any(part.key.startswith("#") for part in request.parts
                                                                   if part.kind == "call"):
                # There the runtime names a call by its step, attempt and place, and the next run counts anew: the same
                # name with another text is another result.
                keys = [f"{part.key} ({named(part.text)})" for part in request.parts if part.kind == kind]
            for key in sorted({key for key in keys if keys.count(key) > 1}):
                self.find("twice", "P0", request, f"{kind} {key} stands {keys.count(key)} times")
        for kind in ("person", "answer"):
            texts = [part.text.strip() for part in request.parts if part.kind == kind and part.text.strip()]
            for text in sorted({text for text in texts if texts.count(text) > 1}):
                written = sum(source.kind == kind and source.text.strip() == text for source in before)
                if texts.count(text) > written:
                    self.find("twice", "P0", request,
                              f"{kind} ({named(text)}) stands {texts.count(text)} times, written {written} times")

    def twice_blocks(self, request):
        """A block in two parts of which at least one is our own text: what two others wrote alike is theirs."""
        ours = {"system", "summary", "notes"}
        parts = [part for part in request.parts if len(part.text) >= BLOCK]
        for index, part in enumerate(parts):
            if part.kind in ours:
                frames = FRAME.findall(part.text) if part.kind == "summary" else []
                if len(frames) > 1:
                    self.find("twice", "P1", request, f"the summary holds the gateway's frame {len(frames)} times, "
                                                      f"{sum(map(len, frames))} characters")
                block = repeated_inside(FRAME.sub("\n", part.text) if frames else part.text)
                if block:
                    self.find("twice", "P0", request, f"{part.kind} holds a block twice ({named(block)})")
            for other in parts[index + 1:]:
                if part.kind not in ours and other.kind not in ours:
                    continue
                block = blocks_between(part.text, other.text)
                if block and self.quotes_the_first(part, other, block):
                    self.find("twice", "P1", request, f"the summary quotes {len(block)} characters of the first message")
                elif block:
                    self.find("twice", "P0", request,
                              f"{part.kind} and {other.kind} hold the same {len(block)} characters ({named(block)})")

    def quotes_the_first(self, part, other, block):
        person = other if part.kind == "summary" else part
        return ({part.kind, other.kind} == {"summary", "person"} and len(block) <= QUOTE
                and (person.text.strip() == self.first.text.strip() or self.cut(person.text) is True))

    def size(self):
        for request in self.requests:
            if request.status in (400, 413, 422):
                self.find("size", "P0", request, f"a {request.kind} request was refused with {request.status}")
            room = self.window if request.kind != "step" else self.capacity
            if request.tokens > room:
                self.find("size", "P0", request, f"a {request.kind} request of {request.tokens} tokens, {room} fit")
        if len(self.summaries) < self.needs:
            self.find("size", "P0", None, f"{len(self.summaries)} summaries, the story needs {self.needs}")
        judged = [summary for summary in self.summaries if summary[1] >= self.begins]
        for index, (seq, at, _) in enumerate(judged):
            earlier = [request for request in self.steps if request.at < at]
            later = [request for request in self.steps if request.at >= at]
            if index:
                between = [request for request in earlier if request.at >= judged[index - 1][1]]
                without = self.without_summary(between[-1], at) if between else None
                if len(between) < STEPS_BETWEEN and (without is None or without <= self.capacity):
                    fitted = f": without it {without} tokens, {self.capacity} fit" if between else ""
                    self.find("size", "P0", later[0] if later else None,
                              f"summary at {seq} comes {len(between)} requests after the one before it{fitted}")
            if not later or not earlier:
                continue
            now, without = later[0].tokens, self.without_summary(earlier[-1], at)
            if now >= without or now > FULL * self.capacity:
                self.find("size", "P0", later[0], f"summary at {seq} left {now} of {without} tokens")
            elif now > ROOMY * self.capacity:
                self.find("size", "P1", later[0], f"summary at {seq} left little room: {now} of {self.capacity} tokens")
            if without < HALF * self.capacity:
                self.find("size", "P1", earlier[-1], f"summary at {seq} came early: {without} of {self.capacity} tokens without it")

    def without_summary(self, last, at):
        """The next request's tokens had no summary been made at `at`: the `last` one's, its answer and what came since, as
        densely as the model counted the last one. A picture that came since isn't counted, so that a finding is rather
        made than missed."""
        since = sum(estimate(source.text + (source.key or "")) for source in self.sources if last.at < source.at < at)
        return last.tokens + round(since * last.density)

    def pairs(self):
        for request in self.steps:
            # The calls that wait for their results: what comes next has to be these, in order.
            waiting, turn = [], None
            for part in request.parts:
                if part.kind == "result":
                    call = next((call for call in waiting if answers(part.key, call)), None)
                    if call is None:
                        self.find("pairs", "P0", request, f"result {part.key} has no call before it")
                        continue
                    if waiting[0] != call:
                        self.find("pairs", "P0", request, f"result {part.key} is out of order")
                    waiting.remove(call)
                elif part.kind == "picture":
                    # A result's own.
                    continue
                else:
                    # Responses writes each call of one turn as an item of its own; elsewhere they share a message.
                    same = part.kind == "call" and (part.message == turn or request.form == "responses" and waiting)
                    if waiting and not same:
                        self.unanswered(request, waiting)
                        waiting = []
                    if part.kind == "call":
                        waiting.append(part.key)
                        turn = part.message
            self.unanswered(request, waiting)

    def unanswered(self, request, calls):
        for key in calls:
            self.find("pairs", "P0", request, f"call {key} has no result right behind it")

    def cache(self):
        shared, total = 0, 0
        for before, after in zip(self.steps, self.steps[1:]):
            if any(before.at < at <= after.at for _, at, _ in self.summaries):
                continue
            common = 0
            for one, other in zip(before.pieces, after.pieces):
                if one != other:
                    break
                common += 1
            shared += sum(len(piece.encode()) for piece in after.pieces[:common])
            total += sum(len(piece.encode()) for piece in after.pieces)
            if common < len(before.pieces):
                self.find("cache", "P1", after,
                          f"piece {common} of {len(before.pieces)} changed since the request before")
        return round(shared / total, 3) if total else None

    def shares(self):
        """Of all the agent's requests: what the first message takes, and what an earlier one had sent already."""
        first = self.first.text.strip() if self.first else ""
        total = sum(request.tokens for request in self.steps)
        pinned = 0
        for request in self.steps:
            people = [part.text for part in request.parts if part.kind == "person"]
            cut = next((text for text in people if self.cut(text)), "")
            pinned += len((first if any(first in text for text in people) else cut).encode()) / BYTES_PER_TOKEN
        seen, again, size = set(), 0, 0
        for request in self.steps:
            for piece in request.pieces:
                count = len(piece.encode())
                size += count
                again += count if piece in seen else 0
            seen.update(request.pieces)
        return (round(pinned / total, 3), round(again / size, 3)) if total else (None, None)

    def file(self):
        text = "\n".join([self.first_section, *(section for _, section in self.sections)])
        for wanted in sorted({source.text.strip() for source in self.sources if source.kind == "person"}):
            written = sum(source.kind == "person" and source.text.strip() == wanted for source in self.sources)
            # Alone under its heading: a short message may stand inside another text as well.
            filed = len(re.findall(r"^### Person\n\n" + re.escape(wanted) + r"\n\n", text, flags=re.M))
            if filed > written:
                self.find("file", "P0", None, f"the history file holds a message ({named(wanted)}) {filed} times")
        if self.summaries and not self.sections:
            self.find("file", "P0", None, "the task was summarised and has no history file")

    def report(self):
        if not self.steps:
            self.find("size", "P0", None, "no request of the agent's was recorded")
        self.lost()
        self.twice()
        self.size()
        self.pairs()
        self.file()
        cached = self.cache()
        pinned, again = self.shares()
        tokens = [request.tokens for request in self.steps]
        numbers = {"requests": len(self.requests), "steps": len(self.steps), "summaries": len(self.summaries),
                   "messages": sum(source.kind == "person" for source in self.sources),
                   "prompt_tokens": sum(request.tokens for request in self.requests),
                   "largest_request": max(tokens, default=0), "capacity": self.capacity, "cached_share": cached,
                   "first_message_share": pinned, "sent_again_share": again}
        order = {"P0": 0, "P1": 1}
        return Report(sorted(self.found.values(), key=lambda finding: (order[finding.level], finding.request or 0)),
                      numbers)


def check(requests, journal, history, window, max_output, needs_summaries=0, since=1):
    """`since`: the first request to judge, for a task that went wrong before an upgrade."""
    return Checker(requests, journal, history, window, max_output, needs_summaries, since).report()


def main(argv=None):
    parser = argparse.ArgumentParser(description="Reads every request a task's model got (TK-U-065)")
    parser.add_argument("--requests", required=True, type=Path)
    parser.add_argument("--journal", required=True, type=Path)
    parser.add_argument("--history", type=Path)
    parser.add_argument("--window", required=True, type=int)
    parser.add_argument("--max-output", required=True, type=int)
    parser.add_argument("--needs-summaries", type=int, default=0)
    options = parser.parse_args(argv)
    requests = load_requests(options.requests.read_text())
    history = options.history.read_text() if options.history and options.history.exists() else None
    report = check(requests, json.loads(options.journal.read_text()), history, options.window, options.max_output,
                   options.needs_summaries)
    print(json.dumps({"passed": report.passed, "numbers": report.numbers,
                      "findings": [asdict(finding) for finding in report.findings]}, indent=2, ensure_ascii=False))
    return 0 if report.passed else 1


if __name__ == "__main__":
    sys.exit(main())
