"""WEB-E2E-378: a site refused to a command while nobody has the task open is told to whoever opens it later.

Reuses the egress fixture (an upstream on the sandbox network and the policy proxy). The driver takes the seeded rule
away, starts a task whose command asks for the upstream, and waits for its end with no page open. Then the browser part
opens the task, reloads it and opens it a second time, allows the site from Recently refused, and lets the task try
again. The driver checks the stored results: the first command was refused, the second reached the upstream.
Run from the repository root: PYTHONPATH=crates/tqa-sandbox/tests TQA_DOCKER_TESTS=1 python3 -m egress.web_refused_stays
"""
import json
import os
import signal
import subprocess
import tempfile
import time

from .stack import ROOT, compose
from .web_admin import (
    BROWSER_TIMEOUT_SECONDS,
    DEADLINE_SECONDS,
    EMAIL,
    OUTPUT_TAIL_CHARACTERS,
    UPSTREAM_PORT,
    WebAdminStack,
    interrupted,
)

# A run of one command and one answer, its sandbox's start included.
RUN_SECONDS = 120
# A key of the upstream's JSON answer (upstream.py), never in a refusal.
UPSTREAM_ANSWER = '"proxy_authorization"'


class RefusedStaysStack(WebAdminStack):
    def scenario(self):
        """Two runs of one command each. The answers say nothing about the site: the page has to."""
        self.url = "http://{}:{}/allowed".format(self.upstream, UPSTREAM_PORT)
        command = "curl --silent --show-error --fail --connect-timeout 3 --max-time 5 " + self.url
        responses = []
        for answer in ("The command ended.", "The command ended again."):
            responses.append({"events": [{"type": "tool_call", "name": "shell", "arguments": {"command": command},
                                          "split_into": 1}]})
            responses.append({"events": [{"type": "text", "text": answer}]})
        for response in responses:
            response["usage"] = {"prompt_tokens": 10, "completion_tokens": 10}
        compose.write(self.directory / "scenario.json", json.dumps({"model": "fixture", "responses": responses}))

    def refused_unseen(self):
        """A task whose command is refused the site, from its message to its run's end with no page and no stream open."""
        account = {"email": EMAIL, "password": self.env["TQA_STACK_PASSWORD"]}
        self.request("/api/v1/auth/bootstrap", dict(account, token=self.env["TQA_BOOTSTRAP_TOKEN"]))
        self.request("/api/v1/auth/login", account)
        rule = next(item for item in self.request("/api/v1/admin/egress")["items"] if item["host"] == self.upstream)
        self.request("/api/v1/admin/egress/{}?version={}".format(self.upstream, rule["version"]), method="DELETE")
        task = self.request("/api/v1/conversations", {"title": "One site", "model_route": "local"})["id"]
        self.request("/api/v1/conversations/{}/messages".format(task), {"text": "Read the site.", "attachments": []})
        deadline = time.monotonic() + RUN_SECONDS
        while time.monotonic() < deadline:
            if any(event.get("type") == "run.completed" for event in self.events(task)):
                return task
            time.sleep(0.5)
        raise AssertionError("The refused run did not end in {} s".format(RUN_SECONDS))

    def events(self, task):
        stored = self.request("/api/v1/conversations/{}/events?after=0&limit=1000".format(task))["items"]
        return [frame.get("event", {}) for frame in stored]

    def results(self, task):
        return [event for event in self.events(task) if event.get("type") == "tool.result"]

    def browser(self, task):
        env = dict(self.env, TQA_STACK_URL=self.origin, TQA_STACK_SUITE="refused-stays", TQA_REFUSED_TASK=task,
                   TQA_REFUSED_EMAIL=EMAIL, TQA_REFUSED_SITE="{}:{}".format(self.upstream, UPSTREAM_PORT))
        args = ["corepack", "pnpm", "exec", "playwright", "test", "--config", "playwright.stack.config.ts"]
        done = subprocess.run(args, env=env, cwd=ROOT / "web", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True, timeout=BROWSER_TIMEOUT_SECONDS)
        print(compose.redact(done.stdout, self.env)[-OUTPUT_TAIL_CHARACTERS:], flush=True)
        assert done.returncode == 0, "The browser part of WEB-E2E-378 failed"


def check(stack):
    task = stack.refused_unseen()
    first = stack.results(task)
    # Judged before the browser: a command that got through would make its missing sentence look like the fault.
    assert len(first) == 1 and first[0]["status"] == "error", json.dumps(first)[:1000]
    assert UPSTREAM_ANSWER not in first[0]["content"], "The command wasn't refused: " + json.dumps(first)[:1000]
    print("WEB-E2E-378: with no page open the command was refused: " + json.dumps(first[0]["content"])[:300], flush=True)
    stack.browser(task)
    again = stack.results(task)
    assert len(again) == 2 and UPSTREAM_ANSWER in again[1]["content"], json.dumps(again)[:1000]
    print("WEB-E2E-378: the page told the refused site after the fact, after a reload and in a second tab; allowed from "
          "Recently refused, the next command reached it and the old line stayed", flush=True)


def main():
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-web-refused-")
    directory = compose.installation(temporary)
    env["TQA_STACK_PASSWORD"] = "synthetic-web-refused-" + os.urandom(16).hex()
    stack, failure = RefusedStaysStack(directory, env), None
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(number, interrupted)
    signal.alarm(DEADLINE_SECONDS)
    try:
        stack.prepare("refused-stays")
        stack.start()
        check(stack)
    except BaseException as error:
        failure = error
        print("Refused site contract failed: " + compose.redact(str(error), env), flush=True)
        stack.diagnostics()
    finally:
        signal.alarm(0)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
