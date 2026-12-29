"""A model server that has bad moments (WEB-E2E-340 to 342). It stands between the gateway and the scripted model, and
passes everything through except where the person's last message holds one of FAULTS' phrases: then the agent's first
requests for it are answered as the list says, and the ones after it as usual. The path says which model is meant:
`/<name>/v1/...`. It is also a decision engine at `/engines/<name>/v1/<point>`, which changes the model at every step.

Of every request of an agent's step it prints one JSON line, which the suite's own check reads (demo_protocols.py): what
was done to it and what it held, never its text. Standard library only: it runs in the runtime's own image."""
import http.client
import http.server
import json
import os
import re
import threading
import time

from buffering_proxy import Server, forwardable

# What the agent's requests get in turn. "cut" ends the connection in the middle of the answer, "slow" sends each piece
# of it after a wait, a number is an error status.
FAULTS = {"Lose the line in the middle of your answer": ["cut"],
          "Lose the line in the middle of a command": ["cut"],
          "Answer slowly": ["slow"],
          "Be overloaded for a moment": [529],
          "Be away for a moment": [503],
          "Stay overloaded": [529, 529, 529]}
ERRORS = {529: ("overloaded_error", "Overloaded"), 503: ("service_unavailable", "The server is being restarted")}
RETRY_AFTER = {503: "2"}
SLOW_SECONDS = 2
# The piece of an answer after which the line is cut: half of the text, or a part of a command.
HALF = re.compile(rb'first half|input_json_delta|function_call_arguments\.delta|"arguments":\s*"[^"]')
THOUGHT = re.compile(r"Thought (\d+)")


def said(body):
    """The last words of the person in a request, over any protocol; what a tool gave isn't the person's. Two messages with
    no answer between them, as after a run that failed, can stand in one item (Messages): the last part is the last message."""
    for item in reversed(body.get("messages") or body.get("input") or []):
        content = item.get("content") if item.get("role") == "user" else None
        parts = [content] if isinstance(content, str) else [
            part.get("text") or "" for part in content or [] if part.get("type") in ("text", "input_text")]
        words = [part for part in parts if part.strip()]
        if words:
            return words[-1]
    return ""


def shape(body):
    """What a request holds, over any protocol: pictures, tool calls, their results, and the thoughts sent back."""
    found = {"images": 0, "calls": [], "results": [], "thoughts": []}
    for item in body.get("messages") or body.get("input") or []:
        found["calls"] += [call["id"] for call in item.get("tool_calls") or []]
        if item.get("role") == "tool":
            found["results"].append(item["tool_call_id"])
        if item.get("type") == "function_call":
            found["calls"].append(item["call_id"])
        if item.get("type") == "function_call_output":
            found["results"].append(item["call_id"])
        for part in item["content"] if isinstance(item.get("content"), list) else []:
            kind = part.get("type")
            found["images"] += kind in ("image", "image_url", "input_image")
            if kind == "tool_use":
                found["calls"].append(part["id"])
            if kind == "tool_result":
                found["results"].append(part["tool_use_id"])
    found["thoughts"] = sorted({int(number) for number in THOUGHT.findall(json.dumps(body))})
    return found


def error_body(status):
    """The error as model servers write it; each protocol's client finds the words in it."""
    kind, words = ERRORS[status]
    return json.dumps({"type": "error", "error": {"type": kind, "code": kind, "message": words}}).encode()


def decision(request):
    """At each step the next of the task's models, all its tools; every call the model asks for runs."""
    if request["point"] == "after_response":
        return {"decision": "select", "call_ids": [call["id"] for call in request.get("response_calls") or []]}
    routes = request["routes"]
    return {"decision": "call_model", "route": routes[(request["step"] - 1) % len(routes)]["name"],
            "tools": [tool["name"] for tool in request["tools"]]}


class Memory:
    """How often each phrase was asked of each model."""

    def __init__(self):
        self.lock, self.seen = threading.Lock(), {}

    def next(self, name, words):
        phrase = next((phrase for phrase in FAULTS if phrase in words), None)
        if phrase is None:
            return None, None
        with self.lock:
            number = self.seen[name, phrase] = self.seen.get((name, phrase), 0) + 1
        faults = FAULTS[phrase]
        return phrase, faults[number - 1] if number <= len(faults) else None


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    upstream, memory = "fake-model:8080", Memory()

    def log_message(self, fmt, *args):
        pass

    def answer(self, status, body, headers=()):
        self.send_response(status)
        for name, value in (("Content-Type", "application/json"), ("Content-Length", str(len(body))), *headers):
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def handle_one(self):
        self.close_connection = True
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path.startswith("/engines/"):
            self.answer(200, json.dumps(decision(json.loads(body))).encode())
            return
        _, name, path = self.path.split("/", 2)
        # A step of the agent offers tools; the check of a model and a task's short name go through.
        step = json.loads(body) if self.command == "POST" else {}
        phrase = fault = None
        if step.get("tools"):
            phrase, fault = self.memory.next(name, said(step))
            print(json.dumps({"model": name, "path": path, "phrase": phrase, "fault": fault, "at": time.time(),
                              **shape(step)}), flush=True)
        if isinstance(fault, int):
            after = RETRY_AFTER.get(fault)
            self.answer(fault, error_body(fault), [("Retry-After", after)] if after else [])
            return
        self.pass_on("/" + path, body, fault)

    def pass_on(self, path, body, fault):
        host, _, port = self.upstream.partition(":")
        upstream = http.client.HTTPConnection(host, int(port or 80), timeout=600)
        try:
            headers = {name: value for name, value in forwardable(dict(self.headers.items())).items()
                       if name.lower() not in ("host", "accept-encoding", "content-length")}
            upstream.request(self.command, path, body=body or None, headers={**headers, "Connection": "close"})
            answer = upstream.getresponse()
            self.send_response(answer.status, answer.reason)
            for name, value in forwardable(dict(answer.getheaders())).items():
                if name.lower() != "content-length":
                    self.send_header(name, value)
            self.send_header("Transfer-Encoding", "chunked")
            self.send_header("Connection", "close")
            self.end_headers()
            for piece in pieces(answer):
                if fault == "slow":
                    time.sleep(SLOW_SECONDS)
                self.wfile.write(b"%x\r\n%s\r\n" % (len(piece), piece))
                self.wfile.flush()
                if fault == "cut" and HALF.search(piece):
                    return  # without the last chunk: the reader sees a line that broke
            self.wfile.write(b"0\r\n\r\n")
        finally:
            upstream.close()

    do_GET = do_POST = handle_one


def pieces(answer):
    """An answer's events one by one, or a plain body whole."""
    held = b""
    while chunk := answer.read1(4096):
        held += chunk
        while b"\n\n" in held:
            event, held = held.split(b"\n\n", 1)
            yield event + b"\n\n"
    if held:
        yield held


if __name__ == "__main__":
    Handler.upstream = os.environ.get("TQA_FAULTY_UPSTREAM") or Handler.upstream
    Server(("0.0.0.0", 8080), Handler).serve_forever()
