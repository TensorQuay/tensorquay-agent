"""A model server that refuses a request for what stands in it (WEB-E2E-386 to 388), as a provider's content policy does: with
the word WORD anywhere in what the agent sends, new or old, the answer is 400; without it the scripted model answers. So a task
goes on after a refusal only when the word has really left what the model gets.

While the file STATUS holds a number, every request gets that error instead: the suite's driver takes the provider away and
brings it back. Of every request of an agent's step, and of every one it refuses, it prints one JSON line, which the suite
reads (demo_going_back.py): the answer's status, and which of MARKS it held, never its text. Standard library only: it runs in
the runtime's own image."""
import json
import os
from pathlib import Path

from buffering_proxy import Server
from faulty_model import Handler

WORD = "saltpetre"
# Words of the stories, to see whether the agent sent them.
MARKS = ("door-1 rang", "Sweep the yard")
STATUS = Path("/tmp/status")
AWAY = {503: ("service_unavailable", "The server is being restarted"), 403: ("permission_error", "This key may not use the model")}
REFUSAL = json.dumps({"error": {"type": "invalid_request_error", "code": "content_policy_violation",
                                "message": "This request was refused by our content policy."}}).encode()


def error(status):
    kind, words = AWAY[status]
    return json.dumps({"error": {"type": kind, "code": kind, "message": words}}).encode()


def judged(body, status):
    """The status a request is answered with: the one that is set, 400 for the word, else the model's own answer."""
    if status:
        return int(status)
    return 400 if WORD in json.dumps(body, ensure_ascii=False).lower() else 200


class Strict(Handler):
    def handle_one(self):
        self.close_connection = True
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        asked = json.loads(body) if self.command == "POST" else {}
        text = json.dumps(asked, ensure_ascii=False)
        answer = judged(asked, STATUS.read_text().strip() if STATUS.exists() else "") if asked else 200
        # Every request is judged, also the runtime's second try without the tools' own form, which offers none.
        if asked.get("tools") or answer != 200:
            print(json.dumps({"answer": answer, "marks": [mark for mark in MARKS if mark in text]}), flush=True)
        if answer != 200:
            self.answer(answer, REFUSAL if answer == 400 else error(answer))
            return
        self.pass_on(self.path, body, None)

    do_GET = do_POST = handle_one


if __name__ == "__main__":
    Handler.upstream = os.environ.get("TQA_FAULTY_UPSTREAM") or Handler.upstream
    Server(("0.0.0.0", 8080), Strict).serve_forever()
