"""SBX-C-030: a real task finds, loads and uses skills, from the installation's folder and from its person's own.

A skill is a folder on the host (ADR-0029): the installation's (`[skills] root`, bound by deploy/compose/skills.yml) and
one per person under the storage root. The scripted model loads one of each with the `skill` tool, runs the first one's
helper on a file of the workspace, and tries to write beside it. The stack is the owned egress stack, the runtime the
real one; nothing is faked but the model.

Run from the repository root: PYTHONPATH=crates/tqa-sandbox/tests TQA_DOCKER_TESTS=1 python3 -m egress.skills
[--backend firecracker]

The microVM half is red until a microVM gets skills (ADR-0036 slice 3): today it is given none.
"""
import json
import os
import secrets
import signal
import sys
import tempfile
import time
from pathlib import Path

from .stack import ROOT, Stack, compose

DEADLINE_SECONDS = 600
RUN_SECONDS = 240
OVERLAY = ROOT / "deploy/compose/skills.yml"
# Made per run, so that only the skill's own text can hold it.
INSTALL_WORD = "install-" + secrets.token_hex(6)
USER_WORD = "user-" + secrets.token_hex(6)
HELPER = "/skills/install/quarter-report/summarise.py"
SUMMARISE = """import collections, csv, sys
totals = collections.Counter()
for row in csv.DictReader(open(sys.argv[1])):
    totals[row["region"]] += int(row["amount"])
print(" ".join("{}={}".format(region, totals[region]) for region in sorted(totals)))
"""
SALES = "date,region,amount\n2026-10-01,north,3\n2026-10-02,south,5\n2026-11-03,north,4\n"
CALLS = [("skill", {"name": "quarter-report"}),
         ("shell", {"command": "python3 " + HELPER + " /workspace/sales.csv"}),
         ("skill", {"name": "house-style"}),
         ("shell", {"command": "touch /skills/install/mine /skills/user/mine"})]


def skill(folder, name, description, words):
    """One skill's folder, readable by the sandbox's account whatever user owns it."""
    folder = folder / name
    folder.mkdir()
    folder.chmod(0o755)
    manifest = folder / "SKILL.md"
    manifest.write_text("---\nname: {}\ndescription: {}\n---\n{}\n".format(name, description, words))
    manifest.chmod(0o644)
    return folder


class SkillStack(Stack):
    def overlay(self):
        super().overlay()
        # Beside the installation, never inside it: the gateway refuses a folder that overlaps its own.
        self.install = self.directory.parent / "skills"
        self.install.mkdir()
        self.install.chmod(0o755)
        report = skill(self.install, "quarter-report", "Totals per region from a sales CSV.", INSTALL_WORD)
        (report / "summarise.py").write_text(SUMMARISE)
        (report / "summarise.py").chmod(0o644)
        self.env["TQA_SKILLS_ROOT"] = str(self.install)
        self.configuration += ["-f", str(OVERLAY)]

    def scenario(self):
        responses = [{"events": [{"type": "tool_call", "name": name, "arguments": arguments, "split_into": 1}]}
                     for name, arguments in CALLS]
        responses.append({"events": [{"type": "text", "text": "The report is done."}]})
        for response in responses:
            response["usage"] = {"prompt_tokens": 10, "completion_tokens": 10}
        compose.ownership(self.directory, self.env)
        compose.write(self.directory / "scenario.json", json.dumps({"model": "fixture", "responses": responses}))
        config = self.directory / "gateway.toml"
        compose.write(config, config.read_text() + "\n[skills]\nroot = " + json.dumps(str(self.install)) + "\n")

    def start(self):
        password = "synthetic-skills-" + secrets.token_hex(16)
        self.env["TQA_STACK_PASSWORD"] = password
        account = {"email": "skills@example.invalid", "password": password}
        self.request("/api/v1/auth/bootstrap", dict(account, token=self.env["TQA_BOOTSTRAP_TOKEN"]))
        self.request("/api/v1/auth/login", account)
        person = self.request("/api/v1/auth/me")["id"]
        self.conversation = self.request("/api/v1/conversations", {"title": "Quarter", "model_route": "local"})["id"]
        self.path = "/api/v1/conversations/" + self.conversation
        compose.ownership(self.directory, self.env)
        storage = Path(self.env["TQA_STORAGE_ROOT"])
        own = storage / "skills" / "users" / person
        own.mkdir(parents=True, exist_ok=True, mode=0o700)
        skill(own, "house-style", "How this person wants reports.", USER_WORD)
        if self.backend == "docker":
            workspace = storage / "workspaces" / self.conversation
            workspace.mkdir(parents=True, exist_ok=True)
            compose.write(workspace / "sales.csv", SALES)
        compose.ownership(self.directory, self.env, "1000:1000")


class MicrovmSkillStack(SkillStack):
    backend = "firecracker"

    def scenario(self):
        super().scenario()
        # A microVM's workspace is an image, not a folder this test can write: the agent writes the file itself.
        scenario = json.loads((self.directory / "scenario.json").read_text())
        write = {"command": "printf '%s' " + "'" + SALES + "' > /workspace/sales.csv"}
        scenario["responses"].insert(0, {"events": [{"type": "tool_call", "name": "shell", "arguments": write,
                                                     "split_into": 1}],
                                         "usage": {"prompt_tokens": 10, "completion_tokens": 10}})
        compose.write(self.directory / "scenario.json", json.dumps(scenario))


def run(stack):
    """The task's stored events, once its one message is answered."""
    stream = stack.request(stack.path + "/events?stream=1&protocol=1", after=0)
    try:
        stack.request(stack.path + "/messages", {"text": "Total the sales per region.", "attachments": []})
        deadline = time.monotonic() + RUN_SECONDS
        while time.monotonic() < deadline:
            event = stream.next().get("event", {})
            assert event.get("type") != "run.failed", "The scripted run failed: " + json.dumps(event)[:400]
            if event.get("type") == "run.completed":
                break
        else:
            raise AssertionError("The run did not complete")
    finally:
        stream.response.close()
    frames = stack.request(stack.path + "/events?after=0&limit=1000")["items"]
    return [frame["event"] for frame in frames if frame.get("type") == "event"]


def check(stack):
    events = run(stack)
    loaded = [event for event in events if event["type"] == "context.loaded"]
    assert len(loaded) == 1, "The run says once what it loaded: {}".format(len(loaded))
    offered = [(item["name"], item["tier"]) for item in loaded[0]["skills"]]
    assert offered == [("house-style", "user"), ("quarter-report", "install")], \
        "The task was offered other skills than its two: {}; left out: {}".format(offered, loaded[0]["skipped"])
    results = [event for event in events if event["type"] == "tool.result"][-len(CALLS):]
    manual, helper, own, write = results
    assert manual["status"] == "ok" and INSTALL_WORD in manual["content"], manual
    assert HELPER in manual["content"], "The skill names its helper: " + manual["content"]
    assert helper["status"] == "ok" and "north=7 south=5" in helper["content"], helper
    assert own["status"] == "ok" and USER_WORD in own["content"], own
    assert write["content"].count("Read-only file system") == 2, "A skill's folder can be written: " + write["content"]
    assert sorted(entry.name for entry in stack.install.iterdir()) == ["quarter-report"], "The host's folder changed"
    print("SBX-C-030 ({}): the task was offered both skills, loaded each, ran the helper, and could change neither "
          "folder".format(stack.backend), flush=True)


def interrupted(_number, _frame):
    raise InterruptedError("The skills fixture was interrupted or exceeded its deadline")


def main():
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-skills-")
    directory = compose.installation(temporary)
    microvm = sys.argv[1:] == ["--backend", "firecracker"]
    assert microvm or not sys.argv[1:], "Only --backend firecracker is known"
    stack, failure = (MicrovmSkillStack if microvm else SkillStack)(directory, env), None
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(number, interrupted)
    # A microVM's first run may build the runtime's root filesystem before the stack starts.
    signal.alarm(DEADLINE_SECONDS * 2 if microvm else DEADLINE_SECONDS)
    try:
        stack.prepare("skills")
        stack.start()
        check(stack)
    except BaseException as error:
        failure = error
        print("Skills contract failed: " + compose.redact(str(error), stack.env), flush=True)
        stack.diagnostics()
    finally:
        signal.alarm(0)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
