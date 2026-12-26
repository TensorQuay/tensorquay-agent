"""A pass-through that writes down every request a model gets (TK-U-066), for context_check.py.

It stands between the gateway and a model, scripted or real, and changes nothing. A route whose address ends in
`/t/<story>/v1` is recorded in `<story>.jsonl`, so two tasks never share a file; what comes without such a path is
answered 404. A request is on disk before the model gets it, so one that is cut or never answered is there as well.

While a file `<story>.hold` lies in the folder, a summary's request is written down and then waits
until the file is gone, 120 s at most: so a test can do something in the middle of a summary.
While a file `<story>.mode` lies there, a summary's request is answered badly: `cut` ends the answer in its middle,
`nothing` is an empty answer, any other word is the model the request is sent to instead, which a scripted model answers as
its scenario says (`by_model`). A number behind the word: only so many times. What is written down stays the request.

The files hold a task's whole text: the folder is this user's alone, and only made-up text may pass. Headers, and so a
key, are never written. Standard library only: it runs in the runtime's own image.

TQA_PROXY_UPSTREAM  the model's address, http or https, without a path; `{story}` in it is the story's name, so each
                    story can have a scripted model of its own
TQA_PROXY_RECORDS   the folder for the records, 0700
TQA_PROXY_PORT      8080
TQA_PROXY_COUNTS    1: the answers' token counts are real (a scripted model's are made up)
"""
import http.client
import http.server
import json
import os
import re
import stat
import sys
import threading
import time
import urllib.parse
from pathlib import Path

from buffering_proxy import Server, forwardable

STORY = re.compile(r"^/t/([a-z0-9][a-z0-9-]{0,63})(/.*)$")
# The end of an answer, where each protocol says what it counted; Messages says its input at the start.
KEPT = 64 * 1024
TIMEOUT = 600
HOLD_SECONDS = 120
# How a summary's request begins (context_check.SUMMARY_CALL); a route without native tools sends none with any request.
SUMMARY_CALL = b"You condense the earlier part of"


def story_of(path):
    """(story, the path the model sees), or None."""
    match = STORY.match(path)
    return match and (match.group(1), match.group(2))


def counted(text):
    """The input tokens an answer reports, cached ones included, or None."""
    chat = re.findall(r'"prompt_tokens"\s*:\s*(\d+)', text)
    if chat:
        return int(chat[-1])
    every = re.findall(r'"input_tokens"\s*:\s*(\d+)', text)
    if not every:
        return None
    # Messages counts what it read from and wrote to its cache apart; Responses counts it in.
    apart = [re.findall(rf'"{name}"\s*:\s*(\d+)', text) for name in ("cache_read_input_tokens",
                                                                    "cache_creation_input_tokens")]
    return max(map(int, every)) + sum(max(map(int, found)) for found in apart if found)


class Records:
    def __init__(self, folder):
        self.folder = Path(folder)
        if stat.S_IMODE(self.folder.stat().st_mode) != 0o700:
            raise SystemExit("the records' folder must be 0700")
        self.lock = threading.Lock()
        self.last, self.spoiled = {}, {}

    def write(self, story, record):
        path = self.folder / f"{story}.jsonl"
        descriptor = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
        with os.fdopen(descriptor, "w") as file:
            file.write(json.dumps(record, ensure_ascii=False) + "\n")

    def request(self, story, body):
        """Writes a request down and returns its number, which goes on after a restart of the proxy."""
        with self.lock:
            if story not in self.last:
                path = self.folder / f"{story}.jsonl"
                lines = path.read_text().splitlines() if path.exists() else []
                self.last[story] = max((json.loads(line).get("n", 0) for line in lines), default=0)
            self.last[story] += 1
            self.write(story, {"n": self.last[story], "at": time.time(), "body": body})
            return self.last[story]

    def wait(self, story):
        deadline = time.monotonic() + HOLD_SECONDS
        while (self.folder / f"{story}.hold").exists() and time.monotonic() < deadline:
            time.sleep(0.05)

    def mode(self, story):
        """How this summary's request is answered: a word, or None for as usual."""
        try:
            text = (self.folder / f"{story}.mode").read_text()
        except FileNotFoundError:
            return None
        word, _, times = text.partition(" ")
        with self.lock:
            done = self.spoiled.get((story, text), 0)
            if times and done >= int(times):
                return None
            self.spoiled[story, text] = done + 1
        return word

    def answer(self, story, number, status, tokens):
        with self.lock:
            self.write(story, {"answer": number, "status": status, "prompt_tokens": tokens})


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    records, upstream, counts = None, None, False

    def log_message(self, fmt, *args):
        pass

    def upstream_connection(self, story):
        upstream = urllib.parse.urlsplit(self.upstream.replace("{story}", story))
        make = http.client.HTTPSConnection if upstream.scheme == "https" else http.client.HTTPConnection
        return make(upstream.hostname, upstream.port, timeout=TIMEOUT)

    def handle_one(self):
        self.close_connection = True
        found = story_of(self.path)
        if not found:
            self.send_error(404, "no story in the path")
            return
        story, path = found
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        number = None
        if self.command == "POST":
            try:
                number = self.records.request(story, json.loads(body))
            except ValueError:
                self.send_error(400, "the body isn't JSON")
                return
        mode = None
        if number is not None and SUMMARY_CALL in body:
            self.records.wait(story)
            mode = self.records.mode(story)
        if mode == "nothing":
            self.records.answer(story, number, 200, None)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if mode and mode != "cut":
            body = json.dumps({**json.loads(body), "model": mode}).encode()
        headers = {name: value for name, value in forwardable(dict(self.headers.items())).items()
                   if name.lower() not in ("host", "accept-encoding", "content-length")}
        status, kept = 502, b""
        upstream = self.upstream_connection(story)
        try:
            upstream.request(self.command, path, body=body or None, headers={**headers, "Connection": "close"})
            answer = upstream.getresponse()
            status = answer.status
            kept = self.pass_on(answer, mode == "cut")
        except (OSError, http.client.HTTPException) as error:
            # Cut on either side: the other hears it at once.
            print("recording proxy: {} {}: {}".format(story, number, type(error).__name__), file=sys.stderr, flush=True)
            if status == 502:
                self.send_error(502, "the model didn't answer")
        finally:
            upstream.close()
            if number is not None:
                self.records.answer(story, number, status, counted(kept.decode(errors="replace"))
                                    if self.counts else None)

    def pass_on(self, answer, cut=False):
        """The answer as it comes; returns its first and last bytes."""
        self.send_response(answer.status, answer.reason)
        headers = forwardable(dict(answer.getheaders()))
        for name, value in headers.items():
            self.send_header(name, value)
        chunked = not any(name.lower() == "content-length" for name in headers)
        if chunked:
            self.send_header("Transfer-Encoding", "chunked")
        self.send_header("Connection", "close")
        self.end_headers()
        first, last = b"", b""
        while chunk := answer.read1(120 if cut else 4096):
            self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk) if chunked else chunk)
            self.wfile.flush()
            if cut:
                return chunk
            if len(first) < KEPT:
                first += chunk
            else:
                last = (last + chunk)[-KEPT:]
        if chunked:
            self.wfile.write(b"0\r\n\r\n")
        return first + last

    do_GET = do_POST = handle_one


def serve(upstream, records, port, counts=False, host="0.0.0.0"):
    handler = type("Recording", (Handler,), {"upstream": upstream, "records": Records(records), "counts": counts})
    return Server((host, port), handler)


if __name__ == "__main__":
    serve(os.environ["TQA_PROXY_UPSTREAM"], os.environ["TQA_PROXY_RECORDS"],
          int(os.environ.get("TQA_PROXY_PORT") or 8080), os.environ.get("TQA_PROXY_COUNTS") == "1").serve_forever()
