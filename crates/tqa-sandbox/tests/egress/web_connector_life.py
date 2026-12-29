"""WEB-E2E-330 to WEB-E2E-335: a connector while tasks use it, on the real stack: a call longer than a minute, Stop and a
server restart in the middle of a call, and a connector changed, turned off and deleted under a task that is at work.

web_connector.py's stack with a second connector, the desk (mcp_fixture.py): what it files stays filed, whether or not
anybody waits for its answer, so a call done twice stands there twice. The browser half (connector-life-stack.spec.ts) asks
for the desk's list and for restarts through marker files. Run from the repository root:
PYTHONPATH=crates/tqa-sandbox/tests TQA_DOCKER_TESTS=1 python3 -m egress.web_connector_life <evidence folder>
"""
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

from . import web_connector
from .stack import ROOT, compose
from .web_connector import ConnectorStack, settled

import demo_agents

DESK = "desk"
# Longer than a call may take by default (60 s), shorter than what the desk is given here.
LONG_SECONDS = 75
DESK_TIMEOUT_SECONDS = 600
# Held long enough for a person to change the connector in the settings while the task works.
HELD_MS = 45000
# Each task's first message names its script; the script's turns go to all of the task's messages, in order.
TASKS = {
    "long": ("When the desk takes long", [("file_slowly", {"title": "Long", "seconds": LONG_SECONDS}), "It is filed."]),
    "stopped": ("File it and I will stop you", [("file_slowly", {"title": "Stopped", "seconds": 240}),
                                                "I look at the desk first."]),
    "restarted": ("File it over a restart", [("file_quietly", {"title": "Restarted", "seconds": 90}),
                                             "It may be filed: I look at the desk first."]),
    "fewer": ("File it with the slow tool", [("file_slowly", {"title": "Fewer", "seconds": 1}),
                                             ("file", {"title": "Fewer, at once"}), "Filed with the tool I have."]),
    "off": ("File two things", [("file", {"title": "Before"}), HELD_MS, ("file", {"title": "While off"}),
                                "The second one was refused.", ("file", {"title": "On again"}), "Now both are filed."]),
    "deleted": ("File two more", [("file", {"title": "Before the end"}), HELD_MS, ("file", {"title": "After the end"}),
                                  "The desk is gone."]),
}
# What the desk must hold at the end, in this order, each once: nothing twice, nothing that was refused. A silent call
# doesn't notice when its caller has gone.
FILED = [("Long", "answered"), ("Stopped", "left"), ("Restarted", None), ("Fewer, at once", "answered"),
         ("Before", "answered"), ("On again", "answered"), ("Before the end", "answered")]
# The result the agent read of each call that wasn't simply done.
READ = {"stopped": ("may have been done",), "restarted": ("connector_answer_lost: ", "may have been done")}
BROWSER_TIMEOUT_SECONDS = 1500
DEADLINE_SECONDS = 2100


def responses():
    """The scripted answers; a number holds the next one so many milliseconds."""
    out = []
    for phrase, turns in TASKS.values():
        wait = None
        for turn in turns:
            if isinstance(turn, int):
                wait = turn
                continue
            events = ([{"type": "text", "text": turn}] if isinstance(turn, str) else
                      [{"type": "tool_call", "name": "mcp__{}__{}".format(DESK, turn[0]), "arguments": turn[1],
                        "split_into": 1}])
            reply = {"when": phrase, "events": events, "usage": {"prompt_tokens": 10, "completion_tokens": 10}}
            if wait:
                reply["wait_ms"] = wait
                wait = None
            out.append(reply)
    return out


class LifeStack(ConnectorStack):
    suite = "connector-life"

    def scenario(self):
        super().scenario()
        compose.ownership(self.directory, self.env)
        compose.write(self.directory / "scenario.json",
                      json.dumps({"model": "fixture", "responses": responses(), "select": "prompt"}))
        ca = json.dumps(str(Path(self.env["TQA_STORAGE_ROOT"]) / "fixture-ca.pem"))
        config = self.directory / "gateway.toml"
        compose.write(config, config.read_text() + (
            "\n[[connectors]]\nname = {}\nurl = {}\nenabled_by_default = true\nca_file = {}\n"
            "call_timeout_seconds = {}\n").format(json.dumps(DESK), json.dumps(
                "https://{}:8443/mcp-desk".format(self.upstream)), ca, DESK_TIMEOUT_SECONDS))
        settled(config.read_text())

    def start(self):
        self.command(self.configuration + ["up", "-d", "--no-build", "--no-deps", "--wait", "--wait-timeout",
                                           str(web_connector.WEB_WAIT_SECONDS), "web"])
        account = {"email": web_connector.EMAIL, "password": self.env["TQA_STACK_PASSWORD"]}
        self.request("/api/v1/auth/bootstrap", dict(account, token=self.env["TQA_BOOTSTRAP_TOKEN"]))
        self.request("/api/v1/auth/login", account)
        self.tasks = {}
        for name in TASKS:
            made = self.request("/api/v1/conversations", {"title": "Desk: " + name, "model_route": "local"})["id"]
            self.request_method("PATCH", "/api/v1/conversations/" + made, {"connectors": [DESK]})
            self.tasks[name] = made
        self.conversation = self.tasks["long"]
        self.path = "/api/v1/conversations/" + self.conversation

    def events(self, name):
        return [frame["event"] for frame in self.request(
            "/api/v1/conversations/{}/events?after=0&limit=1000".format(self.tasks[name]))["items"] if "event" in frame]

    def lister(self, markers, stop):
        """Writes the desk's list for the browser half, which can't reach the fixture's side."""
        while not stop.wait(0.5):
            try:
                demo_agents.write_marker(markers, "filed", json.dumps(self.upstream_get("/record")["filed"]))
            except Exception:  # The next look comes in half a second; the browser half's own wait is the bound.
                pass

    def play(self, output):
        markers = self.directory.parent / "markers"
        restarter = demo_agents.Restarter(markers, self.configuration, self.env).start()
        stop = threading.Event()
        lister = threading.Thread(target=self.lister, args=(markers, stop), daemon=True)
        lister.start()
        env = dict(self.env, TQA_STACK_URL=self.origin, TQA_STACK_SUITE=self.suite, TQA_LIFE_DIR=str(output),
                   TQA_LIFE_TASKS=json.dumps(self.tasks), TQA_LIFE_MARKERS=str(markers),
                   TQA_STACK_RESULT=str(self.directory.parent / "life-result.json"))
        args = ["corepack", "pnpm", "exec", "playwright", "test", "--config", "playwright.stack.config.ts"]
        try:
            done = subprocess.run(args, env=env, cwd=ROOT / "web", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  text=True, timeout=BROWSER_TIMEOUT_SECONDS)
        finally:
            stop.set()
            lister.join(timeout=10)
            outcome = restarter.finish()
        print(self.redact(done.stdout)[-web_connector.OUTPUT_TAIL_CHARACTERS:], flush=True)
        assert done.returncode == 0, "The browser part of the connector's life failed"
        assert outcome == "restarted", "The restart: {}".format(outcome)

    def check(self):
        record = self.upstream_get("/record")
        filed = [(item["title"], item["state"] if (item["title"], None) not in FILED else None) for item in record["filed"]]
        assert filed == FILED, "The desk holds something else: " + json.dumps(record["filed"])
        for name, words in READ.items():
            results = [str(event.get("content", "")) for event in self.events(name) if event.get("type") == "tool.result"]
            assert len(results) == 1 and all(word in results[0] for word in words), \
                "What the agent of {} read of its call: {}".format(name, json.dumps(results))
        print("The desk holds {} things, each once; a call that Stop or a restart cut off is called one that may have been "
              "done; the desk was told of {} cancelled calls".format(len(filed), len(record["cancelled"])), flush=True)


def interrupted(_number, _frame):
    raise InterruptedError("The connector life fixture was interrupted or exceeded its deadline")


def main():
    if os.environ.get("TQA_DOCKER_TESTS") != "1" or len(sys.argv) != 2:
        raise SystemExit("needs TQA_DOCKER_TESTS=1 and an evidence folder")
    output = Path(sys.argv[1]).resolve()
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-connector-life-")
    directory = compose.installation(temporary)
    env["TQA_STACK_PASSWORD"] = "synthetic-connector-life-" + os.urandom(16).hex()
    stack, failure = LifeStack(directory, env), None
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(number, interrupted)
    signal.alarm(DEADLINE_SECONDS)
    try:
        stack.prepare("push")
        stack.start()
        stack.play(output)
        stack.check()
    except BaseException as error:
        failure = error
        print("Connector life failed: " + stack.redact(str(error)), flush=True)
        stack.diagnostics()
    finally:
        signal.alarm(0)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
