"""TK-U-066: the recording pass-through writes every request down and changes nothing on the way."""
import http.client
import http.server
import json
import tempfile
import threading
import time
import unittest
from pathlib import Path

import context_check
import recording_proxy
from recording_proxy import counted, serve, story_of

KEY = "Bearer made-up-key"


class Model(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def do_POST(self):  # noqa: N802
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.got.append((self.path, self.headers.get("Authorization"), body,
                                sum(1 for path in self.server.records.glob("*.jsonl"))))
        self.close_connection = True
        if self.path.endswith("/refused"):
            self.send_response(400)
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"no")
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        for part in (b"data: one\n\n", b'data: {"usage":{"prompt_tokens":321}}\n\n'):
            self.wfile.write(b"%x\r\n%s\r\n" % (len(part), part))
            self.wfile.flush()
            if self.path.endswith("/cut"):
                return
            if part.startswith(b"data: one"):
                self.server.go.wait(5)
        self.wfile.write(b"0\r\n\r\n")


class Passing(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.records = Path(folder.name)
        self.model = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.got, self.model.go, self.model.records = [], threading.Event(), self.records
        self.model.go.set()
        self.run_server(self.model)
        self.proxy = self.start()

    def run_server(self, server):
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    def start(self, counts=True, upstream=None):
        upstream = upstream or "http://127.0.0.1:{}".format(self.model.server_address[1])
        proxy = serve(upstream, self.records, 0, counts, "127.0.0.1")
        self.run_server(proxy)
        return proxy

    def ask(self, path, body=b'{"messages": []}', proxy=None):
        connection = http.client.HTTPConnection("127.0.0.1", (proxy or self.proxy).server_address[1], timeout=10)
        self.addCleanup(connection.close)
        connection.request("POST", path, body=body, headers={"Authorization": KEY})
        return connection.getresponse()

    def lines(self, story):
        """The records, once the last request has its answer's line."""
        for _ in range(200):
            path = self.records / f"{story}.jsonl"
            lines = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
            if lines and "answer" in lines[-1]:
                return lines
            time.sleep(0.02)
        self.fail("no answer was written down")

    def test_the_bytes_go_through_and_the_record_holds_them_without_the_key(self):
        body = '{"messages": [{"role": "user", "content": "中文 🙂  two  spaces"}]}'.encode()
        answer = self.ask("/t/l2/v1/chat/completions", body)
        self.assertEqual(answer.read(), b'data: one\n\ndata: {"usage":{"prompt_tokens":321}}\n\n')
        self.assertEqual(self.model.got[0][:3], ("/v1/chat/completions", KEY, body))
        self.assertEqual(self.model.got[0][3], 1, "on disk before the model has it")
        asked, answered = self.lines("l2")
        self.assertEqual((asked["n"], asked["body"]), (1, json.loads(body)))
        self.assertEqual(answered, {"answer": 1, "status": 200, "prompt_tokens": 321})
        path = self.records / "l2.jsonl"
        self.assertNotIn("made-up-key", path.read_text())
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertEqual(context_check.load_requests(path.read_text())[0]["status"], 200)

    def test_an_answer_isnt_held_back(self):
        self.model.go.clear()
        answer = self.ask("/t/l2/v1/chat/completions")
        self.assertEqual(answer.read1(100), b"data: one\n\n")
        self.model.go.set()
        self.assertIn(b"321", answer.read())

    def test_stories_apart_and_the_numbers_go_on_after_a_restart(self):
        for path in ("/t/one/v1/x", "/t/two/v1/x", "/t/one/v1/x"):
            self.ask(path).read()
        self.lines("one")
        self.ask("/t/one/v1/x", proxy=self.start(counts=False)).read()
        self.assertEqual([line["n"] for line in self.lines("one") if "n" in line], [1, 2, 3])
        self.assertIsNone(self.lines("one")[-1]["prompt_tokens"], "a scripted model's counts aren't taken")
        self.assertEqual([line["n"] for line in self.lines("two") if "n" in line], [1])

    def test_a_held_story_waits_with_its_summary_only(self):
        hold = self.records / "l6.hold"
        hold.touch()
        self.ask("/t/l6/v1/x").read()
        self.assertEqual(len(self.model.got), 1)
        self.assertEqual(recording_proxy.SUMMARY_CALL.decode(), context_check.SUMMARY_CALL)
        summary = json.dumps({"messages": [{"role": "system", "content": context_check.SUMMARY_CALL + " a task."}]})
        asking = threading.Thread(target=lambda: self.ask("/t/l6/v1/x", summary.encode()).read())
        asking.start()
        time.sleep(0.5)
        self.assertEqual(len(self.model.got), 1, "written down, and not yet passed on")
        self.assertEqual(sum("n" in json.loads(line) for line in (self.records / "l6.jsonl").read_text().splitlines()), 2)
        hold.unlink()
        asking.join(5)
        self.assertEqual(len(self.model.got), 2)

    def test_a_summary_is_answered_badly_as_the_mode_says(self):
        summary = json.dumps({"model": "m", "messages": [{"role": "system", "content": context_check.SUMMARY_CALL}]})
        mode = self.records / "l9.mode"
        mode.write_text("down 1")
        for body in ('{"model": "m"}', summary, summary):
            self.ask("/t/l9/v1/x", body.encode()).read()
        self.assertEqual([json.loads(got[2])["model"] for got in self.model.got], ["m", "down", "m"])
        mode.write_text("nothing")
        self.assertEqual(self.ask("/t/l9/v1/x", summary.encode()).read(), b"")
        mode.write_text("cut")
        with self.assertRaises(http.client.IncompleteRead):
            self.ask("/t/l9/v1/x", summary.encode()).read()
        asked = [line["body"]["model"] for line in self.lines("l9") if "n" in line]
        self.assertEqual(asked, ["m"] * 5, "written down as the runtime sent it")

    def test_refused_cut_and_unreachable(self):
        refused = self.ask("/t/no/v1/refused")
        self.assertEqual((refused.status, refused.read()), (400, b"no"))
        self.assertEqual(self.lines("no")[-1]["status"], 400)
        cut = self.ask("/t/cut/v1/cut")
        with self.assertRaises(http.client.IncompleteRead):
            cut.read()
        self.assertEqual(self.lines("cut")[-1]["status"], 200)
        own = self.start(upstream="http://{story}:%d" % self.model.server_address[1])
        self.assertEqual(self.ask("/t/localhost/v1/refused", proxy=own).status, 400, "a model named after its story")
        gone = self.start(upstream="http://127.0.0.1:9")
        self.assertEqual(self.ask("/t/gone/v1/x", proxy=gone).status, 502)
        self.assertEqual([line.get("n") for line in self.lines("gone")], [1, None])

    def test_a_path_without_a_story_and_an_open_folder_are_refused(self):
        self.assertEqual(self.ask("/v1/chat/completions").status, 404)
        self.assertEqual(self.model.got, [])
        self.assertIsNone(story_of("/t/../v1"))
        self.records.chmod(0o755)
        with self.assertRaises(SystemExit):
            recording_proxy.Records(self.records)


class Counted(unittest.TestCase):
    def test_each_protocols_words(self):
        self.assertEqual(counted('{"usage":{"prompt_tokens":7}} {"usage":{"prompt_tokens": 9}}'), 9)
        self.assertEqual(counted('{"usage":{"input_tokens":50,"input_tokens_details":{"cached_tokens":40}}}'), 50)
        self.assertEqual(counted('{"usage":{"input_tokens":5,"cache_read_input_tokens":40,'
                                 '"cache_creation_input_tokens":3}} {"usage":{"output_tokens":2}}'), 48)
        self.assertIsNone(counted("data: [DONE]"))


if __name__ == "__main__":
    unittest.main()
