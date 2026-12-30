"""E2E-LONG: long conversations on a real installation, every request of the model read by context_check.py.

Each story is one task per protocol. Its scripted model answers in the order the requests come (a summary shortens the
history, so replies can't go by its length) and is a service of its own; a recording pass-through stands in front of
all of them (recording_proxy.py). What the scripted model can't show is whether an agent *answers* well: that needs a
real model.

Usage (published or built images):
  TQA_DOCKER_TESTS=1 TQA_GATEWAY_IMAGE=... TQA_WEB_IMAGE=... TQA_RUNTIME_IMAGE=... TQA_FAKE_MODEL_IMAGE=... \\
  python3 deploy/tests/long_e2e.py --output DIR [--stories l2] [--protocols chat,responses,messages] [--keep]
  --backend firecracker (a KVM host, TQA_VMM_IMAGE, TQA_FC_KERNEL_DIR; deploy/firecracker): every task in a microVM. Not for
  the stories that reach into the environment (l5, l14), need a Desktop (l10) or change its image (l7).

`--keep` leaves the installation up, with a file KEEP in its folder that says whose it is and how to remove it.
"""
import argparse
import concurrent.futures
from dataclasses import asdict
import json
import os
import secrets
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "deploy" / "tools"))

import compose  # noqa: E402
import context_check  # noqa: E402
import long_back  # noqa: E402
import long_media  # noqa: E402
import long_stories  # noqa: E402
import long_team  # noqa: E402
from soak_audit import require  # noqa: E402
import soak_mix  # noqa: E402
from soak_stack import DEMO_COMPOSE, POOL_SANDBOXES, Stack, cleanup_actions  # noqa: E402

STORIES = {**long_stories.STORIES, **long_team.STORIES, **long_media.STORIES, **long_back.STORIES}
PROTOCOLS = {"chat": "openai_chat", "responses": "openai_responses", "messages": "anthropic_messages",
             # Calls written as text, for a model without tool calls of its own.
             "text": "openai_chat",
             # The same, with the model's own summaries; as `text`, the runtime's own stand in for them.
             "summed": "openai_chat"}
AS_TEXT = ("text", "summed")
RUN_SECONDS = 1800
PAGE = 200
CUT_SECONDS = 75
# A guest's kernel writes what a program wrote after 30 s at the latest (dirty_expire_centisecs), and its journal 5 s later.
WRITTEN_SECONDS = 40
# Stories that reach into the environment through the engine, need a Desktop, or change the environment's image.
DOCKER_ONLY = ("l5", "l7", "l10", "l14")
ENDED = ("run.completed", "run.failed", "run.cancelled")


class LongStack(Stack):
    """The soak's installation with a recorder, and a scripted model and a route for each story and protocol."""

    def __init__(self, directory, env, output, tasks, backend="docker"):
        super().__init__(directory, env, output, backend)
        self.tasks, self.hold_lock, self.sent = tasks, threading.Lock(), {}
        self.journals, self.since = {}, {}
        self.records = output / "requests"
        self.records.mkdir(mode=0o700)

    def configure(self, rehearsal):
        super().configure(rehearsal)
        overlay, models = self.directory.parent / "soak.json", self.directory / "models.toml"
        services, routes = json.loads(overlay.read_text()), models.read_text()
        for name, (story, protocol) in self.tasks.items():
            source = self.directory / f"{name}.json"
            compose.write(source, json.dumps(story.scenario(text=protocol == "text", summed=protocol == "summed")))
            if protocol == "summed":
                (self.records / f"{name}.mode").write_text(long_stories.SUMMED)
            services["services"][name] = soak_mix.lane_service(str(source), self.images["fake-model"], str(DEMO_COMPOSE))
            routes += (f"[[routes]]\nname='{name}'\nprotocol='{PROTOCOLS[protocol]}'\n"
                       f"base_url='http://recorder:8080/t/{name}/v1'\nmodel='fixture'\nauth={{kind='bearer'}}\n"
                       f"key_ref='secrets/local'\ncontext_window={story.window}\nmax_output={story.max_output}\n"
                       + ("native_tools=false\n" if protocol in AS_TEXT else "")
                       + ("vision=true\n" if story.desktop else "")
                       + ("hearing=true\n" if story.desktop and protocol != "messages" else ""))
            if story.small:
                # The same model behind a second route, with another window.
                routes += (f"[[routes]]\nname='{name}-small'\nprotocol='{PROTOCOLS[protocol]}'\n"
                           f"base_url='http://recorder:8080/t/{name}/v1'\nmodel='fixture'\nauth={{kind='bearer'}}\n"
                           f"key_ref='secrets/local'\ncontext_window={story.small[0]}\nmax_output={story.small[1]}\n"
                           + ("native_tools=false\n" if protocol in AS_TEXT else ""))
            for part, script in (story.others(name) if story.others else {}).items():
                routes += self.beside(services, f"{name}-{part}", script, story)
        led = next((story for story, _ in self.tasks.values() if story.helpers), None)
        if led:
            routes += self.beside(services, "helpers", led.helpers, led)
        tests = Path(__file__).resolve().parent
        services["services"]["recorder"] = {
            "image": self.images["runtime"], "entrypoint": ["python3", "-B", "/proxy/recording_proxy.py"],
            # This user's own id on a rootless engine, so that the records are this user's alone.
            "user": "0:0", "read_only": True, "networks": ["control"], "mem_limit": "256m",
            "environment": {"TQA_PROXY_UPSTREAM": "http://{story}:8080", "TQA_PROXY_RECORDS": "/records"},
            "volumes": [{"type": "bind", "source": str(tests / name), "target": "/proxy/" + name, "read_only": True}
                        for name in ("recording_proxy.py", "buffering_proxy.py")]
            + [{"type": "bind", "source": str(self.records), "target": "/records"}]}
        compose.write(overlay, json.dumps(services))
        compose.write(models, routes)
        # A run of more steps than an installation allows by default (100), with that default's result size.
        gateway = self.directory / "gateway.toml"
        compose.write(gateway, gateway.read_text()
                      + "\n[run_limits]\nmax_steps=400\nwall_clock_secs=1800\ntool_result_bytes=8192\n")
        if led:
            compose.write(gateway, gateway.read_text() + "\n[agent_teams]\nenabled=true\nmember_route='helpers'\n")
        if any(story.desktop for story, _ in self.tasks.values()):
            compose.write(gateway, gateway.read_text() + "\n[desktop]\nmax_sessions=4\n")
        # The watching task's own watcher may wake it as often as it can.
        compose.write(gateway, gateway.read_text().replace("[tasks]\n", "[tasks]\nwatcher_wakes_per_hour=3600\n"))

    def beside(self, services, name, script, story):
        """A scripted model of its own for tasks beside a story's; returns its route."""
        source = self.directory / f"{name}.json"
        compose.write(source, json.dumps(script))
        services["services"][name] = soak_mix.lane_service(str(source), self.images["fake-model"], str(DEMO_COMPOSE))
        return (f"[[routes]]\nname='{name}'\nprotocol='openai_chat'\nbase_url='http://recorder:8080/t/{name}/v1'\n"
                f"model='fixture'\nauth={{kind='bearer'}}\nkey_ref='secrets/local'\ncontext_window={story.window}\n"
                f"max_output={story.max_output}\n")

    def frames(self, conversation):
        """The task's journal; only what is new since the last look is read, in pages that stay under the reader's cap."""
        known = self.journals.setdefault(conversation, [])
        while True:
            after = known[-1]["seq"] if known else 0
            answered = self.request(f"/api/v1/conversations/{conversation}/events?limit={PAGE}&after={after}")
            page = answered if isinstance(answered, list) else answered["items"]
            known += page
            if len(page) < PAGE:
                return list(known)

    def ends(self, conversation):
        return [frame["event"] for frame in self.frames(conversation)
                if (frame.get("event") or {}).get("type") in ENDED]

    def send(self, conversation, text, attachments=()):
        self.sent.setdefault(conversation, []).append(text)
        self.request(f"/api/v1/conversations/{conversation}/messages",
                     {"text": text, **({"attachments": list(attachments)} if attachments else {})})

    def upload(self, conversation, name, data):
        """A file of the person's, as uploads/`name`."""
        request = urllib.request.Request(
            f"{self.origin}/api/v1/conversations/{conversation}/uploads?name={urllib.parse.quote(name)}", data=data,
            headers={"Origin": self.origin, "Content-Type": "application/octet-stream", "Idempotency-Key": secrets.token_hex(16)})
        with self.client.open(request, timeout=60) as response:
            response.read(65536)

    def say(self, conversation, text, seconds=RUN_SECONDS, attachments=()):
        """Sends a message and waits until its run has ended; returns the end."""
        ended = len(self.ends(conversation))
        self.send(conversation, text, attachments)
        return self.wait_end(conversation, ended, seconds)

    def wait_end(self, conversation, ended, seconds=RUN_SECONDS, look=2):
        """The newest run's end, once there are more than `ended`."""
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            time.sleep(look)
            ends = self.ends(conversation)
            if len(ends) > ended:
                return ends[-1]
        raise TimeoutError(f"a run did not end within {seconds} s")

    def workspace_file(self, conversation, path):
        """A file of the task's workspace as it stands, or None."""
        if self.backend == "firecracker":
            return self.image_file(conversation, path)
        boxes = self.sandbox_ids(conversation)
        if not boxes:
            print(f"no environment to read {path} from", flush=True)
            return None
        done = compose.command(["docker", "exec", boxes[0], "sh", "-c",
                                f"cat '/workspace/{path}' 2>/dev/null || true"], self.env, capture=True, timeout=30)
        return done.stdout or None

    def image_file(self, conversation, path):
        """The same from a microVM's disk image, read from outside once its kernel has written what it still held. What the
        guest's journal holds isn't in its place yet, and debugfs reads only the places: a copy's journal is replayed."""
        time.sleep(WRITTEN_SECONDS)
        workspace = self.request(f"/api/v1/conversations/{conversation}")["workspace_id"]
        # The copy of a disk that is being written can be torn; a whole one passes the check.
        script = ("for try in 1 2 3; do cp --sparse=always \"/w/$1.ext4\" /tmp/i && debugfs -w -R jr /tmp/i >/dev/null 2>&1 "
                  "&& e2fsck -fn /tmp/i >/dev/null 2>&1 && break; sleep 5; done; debugfs -R \"cat /$2\" /tmp/i")
        done = compose.command(
            ["docker", "run", "--rm", "--user", "0:0", "--network", "none", "--tmpfs", "/tmp:size=3g", "-v",
             f"{self.directory}/storage/workspaces:/w:ro", "--entrypoint", "sh", self.images["vmm"], "-c", script, "-",
             workspace, path], self.env, capture=True, timeout=180)
        told = [line for line in done.stderr.splitlines() if line and not line.startswith("debugfs ") and "not found" not in line]
        if told:
            print(f"{path} read from the microVM's disk: {told[:3]}", flush=True)
        return done.stdout or None

    def history(self, conversation):
        return self.workspace_file(conversation, f".tqa/{conversation}/history.md")

    def sql(self, statement):
        """A statement in this installation's own database."""
        return self.command(["docker", "exec", self.database, "psql", "-U", "tqa", "-d", "gateway", "-v",
                             "ON_ERROR_STOP=1", "-qAt", "-c", statement], timeout=60)

    def change_model(self, conversation, route):
        self.authorized(lambda: self.call(f"/api/v1/conversations/{conversation}", {"route": route}, method="PATCH"),
                        "/api/v1/conversations")

    def lose_the_start(self, conversation, send):
        """The environment dies after the task's next message is stored and before its run's start is: `send` sends it.
        This installation's database refuses that start until the gateway has cleared the dead environment away, as if
        the kill had come a moment earlier; from then on nothing is refused, and the next environment brings the start
        from its own journal, as always. Nothing of the product is changed."""
        with self.hold_lock:
            self.sql("CREATE TABLE IF NOT EXISTS test_held (task uuid PRIMARY KEY);"
                     "CREATE OR REPLACE FUNCTION test_hold() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN "
                     "IF EXISTS (SELECT 1 FROM test_held WHERE task=NEW.conversation_id) THEN "
                     "RAISE EXCEPTION 'test: the start of the run has not arrived yet'; END IF; RETURN NEW; END $$;"
                     "CREATE OR REPLACE TRIGGER test_hold BEFORE INSERT ON events FOR EACH ROW "
                     "WHEN (NEW.lifecycle='run.started') EXECUTE FUNCTION test_hold();")
        of = f"FROM events WHERE conversation_id='{conversation}'"
        record = f"SELECT started_at FROM sandbox_instances WHERE conversation_id='{conversation}'"
        last, dying = self.sql("SELECT MAX(seq) " + of), self.sql(record)
        self.sql(f"INSERT INTO test_held VALUES ('{conversation}')")
        try:
            send()
            self.until(lambda: self.sql("SELECT MAX(seq) " + of) != last, 25, "the message was not stored")
            require(self.sql(f"SELECT COUNT(*) {of} AND seq>{last}") == "1", "more than the message was stored")
            self.command(["docker", "kill", *self.sandbox_ids(conversation)])
            self.until(lambda: self.sql(record) != dying, 60, "the dead environment was not cleared away")
            require(self.sql(f"SELECT COUNT(*) {of} AND seq>{last}") == "1", "the run's start was stored after all")
        finally:
            self.sql(f"DELETE FROM test_held WHERE task='{conversation}'")

    def last_size(self, name):
        """The tokens of the agent's newest recorded request, as the checker counts them."""
        records = context_check.load_requests((self.records / f"{name}.jsonl").read_text())
        requests = [context_check.read_request(number, record) for number, record in enumerate(records, 1)]
        return [request.tokens for request in requests if request.kind == "step"][-1]

    def refused(self, conversation, text):
        """The status and the words a message is refused with; it counts as never sent."""
        try:
            self.request(f"/api/v1/conversations/{conversation}/messages", {"text": text})
        except urllib.error.HTTPError as error:
            return error.code, error.read(4096).decode(errors="replace")
        return None

    def memory(self, conversation):
        """The bytes the task's environment uses now, without what the kernel only caches."""
        script = "cat /sys/fs/cgroup/memory.current; grep -E '^inactive_file ' /sys/fs/cgroup/memory.stat"
        lines = self.command(["docker", "exec", self.sandbox_ids(conversation)[0], "sh", "-c", script]).split()
        return int(lines[0]) - int(lines[2])

    def summary_calls(self, name):
        path = self.records / f"{name}.jsonl"
        requests = context_check.load_requests(path.read_text()) if path.exists() else []
        return sum(context_check.read_request(1, request).kind == "summary" for request in requests)

    def fault(self, conversation, kind):
        """The gateway is killed and starts again, the environment is killed, or its line is cut for longer than a
        connection survives."""
        if kind == "gateway":
            self.kill_gateway()
        elif kind == "environment":
            self.command(["docker", "kill", *self.sandbox_ids(conversation)])
        else:
            # Whichever environment serves the task now.
            self.runtimes.pop(conversation, None)
            self.cut_link(conversation)
            time.sleep(CUT_SECONDS)
            self.restore_link(conversation)

    def inside(self, conversation, script):
        """A command in the task's environment, as the environment's own user."""
        self.command(["docker", "exec", self.sandbox_ids(conversation)[0], "sh", "-c", script])

    def upgrade(self, conversation, name):
        """This installation on the images of TQA_NEW_*_IMAGE; the task's environment ends, as it does when idle."""
        new = {part: compose.image_id(self.env[f"TQA_NEW_{part}_IMAGE"], self.env)
               for part in ("GATEWAY", "WEB", "RUNTIME", "WORKSTATION")}
        old = {"RUNTIME": self.images["runtime"], "WORKSTATION": compose.image_id(self.env["TQA_WORKSTATION_IMAGE"],
                                                                                 self.env)}
        compose.ownership(self.directory, self.env)
        config = self.directory / "gateway.toml"
        text = config.read_text()
        for part, image in old.items():
            require(image in text, f"gateway.toml names no {part} image to replace")
            text = text.replace(image, new[part])
        compose.write(config, text)
        compose.ownership(self.directory, self.env, "1000:1000")
        self.env.update(TQA_GATEWAY_IMAGE=new["GATEWAY"], TQA_WEB_IMAGE=new["WEB"],
                        TQA_PINNED_IMAGES=",".join(sorted({*self.env["TQA_PINNED_IMAGES"].split(","),
                                                           new["RUNTIME"], new["WORKSTATION"]})))
        self.start_services("120")
        self.gateway = self.service("gateway")
        self.wait_ready()
        dead = self.sandbox_ids(conversation)
        if dead:
            self.command(["docker", "kill", *dead])
        self.judge_from_now(name)

    def judge_from_now(self, name):
        """What came before can't be right on any version, such as a file that nobody could write."""
        self.since[name] = len(context_check.load_requests((self.records / f"{name}.jsonl").read_text())) + 1

    @staticmethod
    def until(holds, seconds, otherwise):
        deadline = time.monotonic() + seconds
        while not holds():
            require(time.monotonic() < deadline, otherwise)
            time.sleep(0.1)


def once(sent, frames):
    """Each text the person sent stands in the task once: messages that waited may stand together in one turn."""
    turns = [event["text"] for event in (frame.get("event") or {} for frame in frames)
             if event.get("type") == "message.user"]
    for text in dict.fromkeys(sent):
        stands = sum(turn.count(text) for turn in turns)
        if stands != sent.count(text):
            yield f"a message ({context_check.named(text)}) stands {stands} times, sent {sent.count(text)} times"


def play(stack, name, story, output):
    conversation = stack.request("/api/v1/conversations", {"title": name, "model_route": name,
                                                           **({"template": "desktop"} if story.desktop else {})})["id"]
    ends, error = [], None
    try:
        for text in story.messages:
            # A story's own act, such as a kill, or simply a message.
            ends.append(text(stack, conversation, name) if callable(text) else stack.say(conversation, text))
            print(f"{time.strftime('%H:%M:%S')} {name}: message {len(ends)} of {len(story.messages)}: "
                  f"{ends[-1]['type']}", flush=True)
            if ends[-1]["type"] != "run.completed":
                break
    except Exception as failure:  # the story's own fault, reported with what was recorded so far
        error = f"{type(failure).__name__}: {str(failure)[:300]}"
    frames, history = stack.frames(conversation), stack.history(conversation)
    (output / f"{name}-journal.json").write_text(json.dumps(frames))
    if history is not None:
        (output / f"{name}-history.md").write_text(history)
    requests = context_check.load_requests((stack.records / f"{name}.jsonl").read_text())
    report = context_check.check(requests, frames, history, story.window, story.max_output, story.summaries,
                                 stack.since.get(name, 1))
    report.findings = [finding for finding in report.findings if finding.what not in story.planted and not story.own_judge]
    report.findings += [context_check.Finding("story", "P0", None, what)
                        for what in once(stack.sent.get(conversation, []), frames)]
    if os.environ.get("TQA_LONG_PAGE"):
        # A browser's look at the task: the program gets the address and the session on its input.
        subprocess.run(os.environ["TQA_LONG_PAGE"].split(), check=False, timeout=180, text=True, input=json.dumps({
            "origin": stack.origin, "cookies": [{"name": cookie.name, "value": cookie.value} for cookie in stack.jar],
            "path": f"/c/{conversation}", "out": str(output / name)}))
    if story.after is not None:
        try:
            # A story says what is wrong, or a pair: P1 and what is only a number.
            for what in story.after(stack, conversation, frames):
                level, what = what if isinstance(what, tuple) else ("P0", what)
                report.findings.append(context_check.Finding("story", level, None, what))
        except Exception as failure:
            error = error or f"{type(failure).__name__}: {str(failure)[:300]}"
    played = error is None and len(ends) == len(story.messages) and ends[-1]["type"] == "run.completed"
    result = {"task": name, "conversation": conversation, "played": played, "error": error, "ends": ends,
              "passed": played and report.passed, "numbers": report.numbers,
              "findings": [asdict(finding) for finding in report.findings]}
    (output / f"{name}-result.json").write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n")
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description="Long conversations, request by request (E2E-LONG)")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--stories", default="l2")
    parser.add_argument("--protocols", default="chat,responses,messages")
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--backend", choices=("docker", "firecracker"), default="docker")
    options = parser.parse_args(argv)
    require(os.environ.get("TQA_DOCKER_TESTS") == "1", "long conversations need Docker: set TQA_DOCKER_TESTS=1")
    tasks = {f"{story}-{protocol}": (STORIES[story], protocol)
             for story in options.stories.split(",") for protocol in options.protocols.split(",")}
    barred = sorted(set(DOCKER_ONLY) & set(options.stories.split(","))) if options.backend == "firecracker" else []
    require(not barred, f"{', '.join(barred)} can't run on microVMs: see --help")
    compose.teardown_on_signals()
    options.output.mkdir(parents=True, mode=0o700)
    env = os.environ.copy()
    if any(story.desktop for story, _ in tasks.values()):
        # The Desktop is pinned only when a run names its image.
        env.setdefault("TQA_DESKTOP_TEST_IMAGE", env["TQA_DESKTOP_IMAGE"])
    temporary = tempfile.TemporaryDirectory(prefix="tqa-long-", dir=options.output, delete=not options.keep)
    directory = Path(temporary.name).resolve() / "installation"
    directory.mkdir(mode=0o700)
    stack = LongStack(directory, env, options.output.resolve(), tasks, options.backend)
    failure, results = None, []
    try:
        stack.prepare(rehearsal=True, slots=min(max(sum(story.places for story, _ in tasks.values()), 4), POOL_SANDBOXES // 2))
        print(f"up: {stack.origin} project {env['COMPOSE_PROJECT_NAME']} images {json.dumps(stack.images)}", flush=True)
        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
            results = list(pool.map(lambda item: play(stack, item[0], item[1][0], options.output), tasks.items()))
    except BaseException as error:
        failure = error
    finally:
        failure = cleanup_actions([stack.save_logs], failure)
        if options.keep:
            (Path(temporary.name) / "KEEP").write_text(
                f"The long-conversation stories' installation ({time.strftime('%F %T %z')}), project "
                f"{env.get('COMPOSE_PROJECT_NAME')}. Its owner removes it; nobody else.\n")
        else:
            failure = compose.retire(env, failure, configuration=stack.configuration)
            compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)
    for result in results:
        print(json.dumps({key: result[key] for key in ("task", "played", "passed", "error", "numbers")}), flush=True)
        for finding in result["findings"]:
            print("   {level} {rule} request {request} ({requests}): {what}".format(**finding), flush=True)
    if failure is not None:
        raise failure
    return 0 if results and all(result["passed"] for result in results) else 1


if __name__ == "__main__":
    sys.exit(main())
