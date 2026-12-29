"""The protocols suite without Docker: faulty_model.py against a small model of its own, and how the driver judges what
the models were sent."""

import contextlib
import http.client
import http.server
import io
import json
from pathlib import Path
import threading
import unittest

import demo_protocols as protocols
import faulty_model as faulty
from buffering_proxy import Server

EVENTS = [b'data: {"text": "Here is the first half of the answer, "}\n\n', b'data: {"text": "and the second"}\n\n']
STEP = {"tools": [{"name": "shell"}]}


class Model(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.send_header("Content-Length", str(sum(map(len, EVENTS))))
        self.end_headers()
        for event in EVENTS:
            self.wfile.write(event)


class FaultyModelTests(unittest.TestCase):
    def setUp(self):
        self.model = Server(("127.0.0.1", 0), Model)
        handler = type("Handler", (faulty.Handler,), {
            "upstream": "127.0.0.1:{}".format(self.model.server_address[1]), "memory": faulty.Memory()})
        self.faulty = Server(("127.0.0.1", 0), handler)
        for server in (self.model, self.faulty):
            threading.Thread(target=server.serve_forever, daemon=True).start()
            self.addCleanup(server.server_close)
            self.addCleanup(server.shutdown)

    def ask(self, words, name="bad-chat", tools=True):
        """(status, Retry-After, the answer or None where the line broke, what was printed)."""
        body = json.dumps({**(STEP if tools else {}), "messages": [{"role": "user", "content": words}]})
        connection = http.client.HTTPConnection("127.0.0.1", self.faulty.server_address[1], timeout=10)
        self.addCleanup(connection.close)
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            connection.request("POST", f"/{name}/v1/chat/completions", body=body)
            answer = connection.getresponse()
            try:
                text = answer.read()
            except http.client.IncompleteRead:
                text = None
        return answer.status, answer.getheader("Retry-After"), text, printed.getvalue()

    def test_a_line_is_cut_once_for_each_model_and_then_whole(self):
        words = "Lose the line in the middle of your answer."
        for name in ("bad-chat", "bad-messages"):
            self.assertIsNone(self.ask(words, name)[2])
            self.assertEqual(self.ask(words, name)[2], b"".join(EVENTS))

    def test_a_refusal_carries_its_wait_only_where_the_server_says_one(self):
        self.assertEqual(self.ask("Be away for a moment.")[:2], (503, "2"))
        self.assertEqual(self.ask("Be overloaded for a moment.")[:2], (529, None))
        self.assertEqual([self.ask("Stay overloaded.")[0] for _ in range(4)], [529, 529, 529, 200])

    def test_only_a_step_of_the_agent_is_hit_and_its_text_is_never_printed(self):
        status, _, text, printed = self.ask("Stay overloaded.", tools=False)
        self.assertEqual((status, text, printed), (200, b"".join(EVENTS), ""))
        printed = self.ask("The secret word is heron.")[3]
        self.assertEqual(json.loads(printed)["fault"], None)
        self.assertNotIn("heron", printed)

    def test_a_request_s_shape_is_read_over_every_protocol(self):
        chat = {"messages": [{"role": "user", "content": [{"type": "text", "text": "Hello"}, {"type": "image_url"}]},
                             {"role": "assistant", "tool_calls": [{"id": "a"}]}, {"role": "tool", "tool_call_id": "a"}]}
        messages = {"messages": [{"role": "user", "content": [{"type": "text", "text": "Hello"}, {"type": "image"}]},
                                 {"role": "assistant", "content": [{"type": "thinking", "thinking": "Thought 2"},
                                                                   {"type": "tool_use", "id": "a"}]},
                                 {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a", "content": "1"}]}]}
        responses = {"input": [{"role": "user", "content": [{"type": "input_text", "text": "Hello"}, {"type": "input_image"}]},
                               {"type": "function_call", "call_id": "a"},
                               {"type": "function_call_output", "call_id": "a", "output": "1"}]}
        for body, thoughts in ((chat, []), (messages, [2]), (responses, [])):
            self.assertEqual(faulty.shape(body), {"images": 1, "calls": ["a"], "results": ["a"], "thoughts": thoughts})
            self.assertEqual(faulty.said(body), "Hello")

    def test_the_last_of_two_messages_in_one_item_is_the_last_said(self):
        parts = [{"type": "text", "text": "Stay overloaded."}, {"type": "text", "text": "Please try again."}]
        self.assertEqual(faulty.said({"messages": [{"role": "user", "content": parts}]}), "Please try again.")

    def test_the_engine_goes_round_the_models_and_lets_every_call_run(self):
        routes = [{"name": name} for name in "abc"]
        chosen = [faulty.decision({"point": "before_step", "step": step, "routes": routes, "tools": [{"name": "shell"}]})
                  for step in (1, 2, 3, 4)]
        self.assertEqual([one["route"] for one in chosen], ["a", "b", "c", "a"])
        self.assertEqual(faulty.decision({"point": "after_response", "response_calls": [{"id": "x"}]}),
                         {"decision": "select", "call_ids": ["x"]})


def good():
    """The requests of a run in which everything went as it should."""
    made = []

    def add(model, phrase=None, fault=None, images=0, calls=0, thoughts=(), at=0):
        ids = [f"c{number}" for number in range(calls)]
        made.append({"model": model, "path": protocols.PATHS[model.split("-")[1]], "phrase": phrase, "fault": fault,
                     "at": at, "images": images, "calls": ids, "results": list(ids), "thoughts": list(thoughts)})
    for name in protocols.PROTOCOLS:
        for phrase, faults in faulty.FAULTS.items():
            for number, fault in enumerate(faults):
                add("bad-" + name, phrase, fault, at=number * 3)
            for number in range((faults != ["slow"] and len(faults) == 1) + ("command" in phrase)):
                add("bad-" + name, phrase, at=3 + number)
    for number, name in enumerate(protocols.CHAIN):
        pictures = int(number < protocols.PICTURES)
        add("pair-" + name, images=pictures, calls=number)
        add("pair-" + name, images=pictures, calls=number + 1, thoughts=[number + 1])
    for number, name in enumerate(protocols.PROTOCOLS):
        add("engine-" + name, calls=number)
    return made


class JudgeTests(unittest.TestCase):
    def found(self, change):
        requests = good()
        change(requests)
        return "; ".join(protocols.judge(requests))

    def pair(self, requests, step):
        return [request for request in requests if request["model"].startswith("pair-")][step - 1]

    def test_a_good_run_passes(self):
        self.assertEqual(self.found(lambda requests: None), "")

    def test_each_thing_that_can_go_wrong_is_found(self):
        for change, words in (
                (lambda requests: requests.pop(1), "asked ['cut'], expected ['cut', None]"),
                (lambda requests: next(r for r in requests if r["fault"] == 503).update(at=2), "told to wait 2 s"),
                (lambda requests: self.pair(requests, 3).update(images=0), "step 3: 0 pictures"),
                (lambda requests: self.pair(requests, 4).update(results=[]), "don't pair"),
                (lambda requests: self.pair(requests, 4).update(calls=[], results=[]), "step 4: 0 earlier calls"),
                (lambda requests: self.pair(requests, 4).update(thoughts=[1]), "thoughts [1] of another protocol"),
                (lambda requests: self.pair(requests, 4).update(thoughts=[]), "its own thought of this turn is missing"),
                (lambda requests: self.pair(requests, 4).update(path="v1/responses"), "sent to v1/responses"),
                (lambda requests: requests.pop(), "engine: the steps went over ['chat', 'messages']")):
            self.assertIn(words, self.found(change))

    def test_every_pair_of_protocols_stands_in_the_chain(self):
        pairs = set(zip(protocols.CHAIN, protocols.CHAIN[1:]))
        self.assertEqual(len(pairs), 6)

    def test_every_phrase_is_said_in_the_spec_and_every_script_begins_a_task_there(self):
        spec = (Path(__file__).resolve().parents[2] / "web" / "e2e" / "protocols-stack.spec.ts").read_text()
        scenario = json.loads((protocols.FIXTURES / "protocols.json").read_text())
        for phrase in {*faulty.FAULTS, *(reply["when"] for reply in scenario["responses"])}:
            self.assertIn(phrase, spec)


if __name__ == "__main__":
    unittest.main()
