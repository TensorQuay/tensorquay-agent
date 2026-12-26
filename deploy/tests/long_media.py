"""E2E-LONG-010: a Desktop task with many screenshots, photos, a voice message and a PDF, summed up several times."""
import json
import math
import struct
import zlib

import context_check
from long_stories import Story, answer, command, reply

# The most screenshots, or pictures read, that a request carries (tqa-core SENT_SCREENSHOTS, SENT_PICTURES, SENT_PAGES).
SENT = 3
GONE = "[This screenshot is no longer shown."
# How a screenshot's result begins, and how the text of a whole PDF ends.
SHOT = "Screenshot "
PDF_READ = "[end of document: "
PAGES_GONE = "[These pages are no longer shown as pictures."
SHOTS_IN_A_RUN = 16
RUNS = 3


def photo(red, green, blue, side=320):
    """A PNG of one colour with a white bar whose place is its own."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + (b"\xff\xff\xff" if row // 20 == red % 16 else bytes((red, green, blue))) * side
                    for row in range(side))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def voice(seconds=4, rate=16_000):
    """A WAV file with a tone."""
    data = b"".join(struct.pack("<h", int(9_000 * math.sin(at * 440 * 2 * math.pi / rate))) for at in range(seconds * rate))
    return (b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, 2 * rate, 2, 16)
            + b"data" + struct.pack("<I", len(data)) + data)


def pdf(pages):
    """A PDF with a line of text on each page."""
    kids = " ".join(f"{4 + 2 * number} 0 R" for number in range(len(pages)))
    objects = ["<< /Type /Catalog /Pages 2 0 R >>", f"<< /Type /Pages /Kids [{kids}] /Count {len(pages)} >>",
               "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    for number, text in enumerate(pages):
        stream = f"BT /F1 18 Tf 60 700 Td ({text}) Tj ET"
        objects += [f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> "
                    f"/Contents {5 + 2 * number} 0 R >>", f"<< /Length {len(stream)} >>\nstream\n{stream}\nendstream"]
    out, places = "%PDF-1.4\n", []
    for number, body in enumerate(objects, 1):
        places.append(len(out))
        out += f"{number} 0 obj\n{body}\nendobj\n"
    table = "".join(f"{place:010} 00000 n \n" for place in places)
    return (f"{out}xref\n0 {len(objects) + 1}\n0000000000 65535 f \n{table}trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\n"
            f"startxref\n{len(out)}\n%%EOF\n").encode()


FILES = {"red.png": photo(200, 30, 30), "green.png": photo(33, 160, 60), "blue.png": photo(20, 60, 200), "voice.wav": voice(),
         "leaflet.pdf": pdf([f"Leaflet page {number}: the word of this page is LEAF-{number * 911}." for number in range(1, 6)])}
# What the agent says of what it saw and heard: the only trace that stays once the files are out of the requests.
SEEN = {"the photos": "The first photo is red and shows bar 8, the second is green: I call them PHOTO-RED-4471 and PHOTO-GREEN-9023.",
        "the voice message": "You say that the leaflet must be ready on Thursday; I note it as VOICE-THURSDAY-1180.",
        "the later photo": "The third photo is blue: PHOTO-BLUE-6614."}


def computer(action, **arguments):
    fields = {name: None for name in ("ref", "text", "keys", "ms", "direction", "amount")}
    return {"type": "tool_call", "name": "computer", "split_into": 1, "arguments": {"action": action, **fields, **arguments}}


def noted(run, shot):
    return f"Screenshot {run}.{shot} shows line {run * 100 + shot} on the screen (SCREEN-{run}-{shot}-{run * 7919 + shot * 104729})."


def desk_run(run):
    """Text typed on the screen, a look at it, words about the look, and a command whose output fills the window."""
    made = []
    for shot in range(1, SHOTS_IN_A_RUN + 1):
        made += [reply([computer("type", text=f" line {run * 100 + shot}")]), reply([computer("screenshot")]),
                 reply([{"type": "text", "text": noted(run, shot)}, *command(f"{run}.{shot}", 60)["events"][1:]])]
    return [*made, answer(f"Desktop run {run} is done.")]


def shots_wrong(request):
    """What is wrong with the pictures of one request, and how many screenshots and PDF pages it shows. A result is known
    by its own words: the ids of calls written as text come again in each run. In two protocols the pictures stand behind
    the results, in a message of their own, so they are counted against what the results say."""
    results = [part for part in request.parts if part.kind == "result"]
    shots = [part for part in results if part.text.startswith(SHOT)]
    shown = [part for part in shots if GONE not in part.text]
    pages = sum(PAGES_GONE not in part.text for part in results if PDF_READ in part.text) * SENT
    pictures = sum(part.kind == "picture" for part in request.parts)
    person = [part.text for part in request.parts if part.kind == "person" and part.text.strip()]
    wrong = []
    if len(shown) > SENT:
        wrong.append(f"{len(shown)} screenshots are shown, not {SENT} at most")
    if shown != shots[len(shots) - len(shown):]:
        wrong.append("an older screenshot is shown and a newer one isn't")
    if shots and results[-1] is shots[-1] and not shown:
        wrong.append("the request right after a screenshot doesn't show it")
    # The files of the message being worked on come on top.
    if shots and "[Attached files" not in "".join(person[-1:]) and pictures != len(shown) + pages:
        wrong.append(f"{pictures} pictures stand in a request whose results speak of {len(shown) + pages}")
    return wrong, len(shown), pages


def l10():
    """Old pictures go first and no picture stands twice; the newest screenshot is always there; what the agent said about
    a picture, a sound or a page stays, and so does the file's name."""
    def with_files(text, *names):
        def act(stack, conversation, name):
            for file in names:
                stack.upload(conversation, file, FILES[file])
            return stack.say(conversation, text, attachments=[f"uploads/{file}" for file in names])
        return act

    def after(stack, conversation, frames):
        name = stack.request(f"/api/v1/conversations/{conversation}")["title"]
        records = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
        steps = [(request, record) for number, record in enumerate(records, 1)
                 if (request := context_check.read_request(number, record)).kind == "step"]
        events = [frame.get("event") or {} for frame in frames]
        looks = [event for event in events if event.get("type") == "tool.call" and event.get("name") == "computer"
                 and "screenshot" in context_check.arguments_text(event.get("arguments")).split("\n")]
        faults, sizes, counts = {}, [], set()
        for request, record in steps:
            sizes.append(len(json.dumps(record["body"])))
            wrong, shown, pages = shots_wrong(request)
            counts.add((shown, pages))
            for what in wrong:
                faults[what] = faults.get(what, 0) + 1
        print(f"{name}: {len(looks)} screenshots; (screenshots, PDF pages) shown in a request: {sorted(counts)}; largest request "
              f"{max(sizes) >> 10} KiB", flush=True)
        if len(looks) < RUNS * SHOTS_IN_A_RUN:
            yield f"test: only {len(looks)} screenshots were taken"
        if not any(shown for shown, _ in counts):
            yield "no screenshot ever reached the model"
        for what, times in faults.items():
            yield f"{what} (in {times} requests)"
        last = "\n".join(part.text for part in steps[-1][0].parts)
        filed = stack.history(conversation) or ""
        kept = {**SEEN, "the PDF": "LEAF-2733", **{f"the file {file}": f"uploads/{file}" for file in FILES},
                **{f"screenshot {run}.{shot}": noted(run, shot) for run in range(1, RUNS + 1)
                   for shot in range(1, SHOTS_IN_A_RUN + 1)}}
        for what, text in kept.items():
            if text not in last + filed:
                yield f"what was said of {what} can't be found any more"
            if filed.count(text) > 1 and text.startswith("Screenshot"):
                yield f"what was said of {what} stands {filed.count(text)} times in the history file"
        # The request that a message with files begins shows them; no later run's does.
        for words, wanted in (("Here are two photos", 2), ("One more photo", 1)):
            shown = [sum(part.kind == "picture" for part in request.parts) for request, _ in steps
                     if [part.text for part in request.parts if part.kind == "person"][-1].startswith(words)]
            if not shown or min(shown) != wanted:
                yield f"the message '{words}' went out with {shown} pictures, not {wanted}"
        heard = [number for number, (_, record) in enumerate(steps, 1) if "input_audio" in json.dumps(record["body"])]
        print(f"{name}: the voice message is in requests {heard} of {len(steps)}", flush=True)
        if not name.endswith("-messages") and len(heard) != 1:
            yield f"the voice message went out with {len(heard)} requests"
    read = reply([{"type": "tool_call", "name": "read_file", "split_into": 1,
                   "arguments": {"path": "uploads/leaflet.pdf", "start_line": None, "end_line": None, "cursor": None}}])
    page = ("<!doctype html><title>Leaflet</title><textarea autofocus style='width:100%;height:90vh;font-size:28px'></textarea>")
    opened = [reply([{"type": "tool_call", "name": "shell", "split_into": 1,
                      "arguments": {"command": f"printf '%s' \"{page}\" > /workspace/page.html"}}]),
              reply([computer("key", keys="ctrl+l")]), reply([computer("type", text="file:///workspace/page.html")]),
              reply([computer("key", keys="Return")]), reply([computer("wait", ms=3000)]), answer("The page is open.")]
    replies = [answer("Ready."), answer(SEEN["the photos"]), answer(SEEN["the voice message"]), read,
               answer("Page 3 of the leaflet has the word LEAF-2733."), *opened, *desk_run(1), answer(SEEN["the later photo"])]
    replies += [one for run in range(2, RUNS + 1) for one in desk_run(run)] + [answer("I'll look.")]
    return Story(window=32_000, max_output=4096, summaries=3, after=after, replies=replies, desktop=True, messages=[
        "Hello. We'll make a leaflet together, on the screen.",
        with_files("Here are two photos for it. What do they show?", "red.png", "green.png"),
        with_files("And a voice message.", "voice.wav"), with_files("This is last year's leaflet; read it.", "leaflet.pdf"),
        "Open the page.", "Now write the lines and look after each.",
        with_files("One more photo. What does it show?", "blue.png"),
        *[f"And the lines of part {run}." for run in range(2, RUNS + 1)],
        "What did the photos show, what did I say, and what stood on the screen at first?"])


STORIES = {"l10": l10()}
