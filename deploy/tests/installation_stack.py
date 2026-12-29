"""E2E-OPS-002 to 006: what an administrator does to an installation by the guides, on a real Docker engine with the
testkit's fake model. The commands, the proxy's settings and the skill are read out of the guides themselves, so a guide
that stops being true fails here.

  password  E2E-OPS-002: a password set from the host by the guide's own lines
  proxy     E2E-OPS-003: a real HTTPS proxy in front: sign-in limits for each person, live events, an upload
  skills    E2E-OPS-004: a skill of the installation used by a task, and what an upgrade makes of it
  disk      E2E-OPS-005: the storage disk full, and room again
  power     E2E-OPS-006: every container ends at one moment, as at a power cut, and the engine starts what it starts again

Usage: TQA_DOCKER_TESTS=1 python3 deploy/tests/installation_stack.py password|proxy|skills|disk|power
E2E-OPS-004 begins on TQA_UPGRADE_FROM_GATEWAY_IMAGE and TQA_UPGRADE_FROM_WEB_IMAGE, if they are set."""
import argparse
import http.client
import http.cookiejar
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

import compose
import robustness
from sandboxes_stack import MEMBER, administrator, browse, ended, member, reply, scripted, shell, wait
import soak_disk

ROOT = Path(__file__).resolve().parents[2]
SKILL = "quarter-report"
CSV = "date,region,amount\\n2026-10-02,North,100.50\\n2026-10-20,North,49.50\\n2026-11-03,South,70\\n2026-13,,x\\n"
STORAGE_MIB = 192

SCENARIO = {"model": "fixture", "select": "prompt", "responses": (
    scripted("Use the skill", [item for _ in range(2) for item in (
        {"events": [{"type": "tool_call", "name": "skill", "split_into": 1, "arguments": {"name": SKILL}}],
         "usage": {"prompt_tokens": 10, "completion_tokens": 10}},
        shell("printf '" + CSV + "' > sales.csv && python3 /skills/install/" + SKILL
              + "/summarise.py sales.csv report/totals.csv && cat report/totals.csv"),
        reply("The totals are in report/totals.csv."))])
    # One answer that takes about 15 s, so that a reader behind the proxy sees its first words long before its last.
    + scripted("Tell it slowly", [dict(reply(""), delay_ms=1000,
                                       events=[{"type": "text", "text": "Part {}. ".format(number)} for number in range(1, 16)])])
    + scripted("Keep notes", [item for number in range(1, 9) for item in (
        shell("echo note {} >> notes.txt; tail -n 1 notes.txt".format(number)), reply("Noted."))])
    + scripted("Work through the cut", [
        shell("echo begun >> work.txt; sleep 300; echo ended >> work.txt"), reply("I went on after the cut."),
        reply("Your second message arrived too.")])
    + scripted("Watch through the cut", [
        shell("tqa-watch sh -c 'echo $$ > /workspace/watching; sleep 3600'"), reply("Watching."), reply("I start it again.")]))}


def between(path, start, language):
    """The first block of `language` after the line that holds `start`, in a guide."""
    text = (ROOT / path).read_text()
    assert text.count(start) == 1, "{} holds {!r} {} times".format(path, start, text.count(start))
    return re.search(r"(?m)^[ >]*```" + language + r"\n(.*?)^[ >]*```$", text[text.index(start):], re.S)[1]


class Stack(robustness.Stack):
    """One installation; `before(stack)` changes its files before its first start."""

    before = None

    def up(self):
        if self.before:
            before, self.before = self.before, None
            compose.ownership(self.directory, self.env)
            before()
            compose.ownership(self.directory, self.env, "1000:1000")
        super().up()

    def edit(self, change):
        """Changes gateway.toml and starts the gateway again, as an administrator does."""
        compose.ownership(self.directory, self.env)
        config = self.directory / "gateway.toml"
        compose.write(config, change(config.read_text()))
        compose.ownership(self.directory, self.env, "1000:1000")
        self.command(self.configuration + ["restart", "gateway"])
        super().up()

    def logs(self, service="gateway"):
        return self.command(self.configuration + ["logs", "--no-color", "--no-log-prefix", service])


class RootStorage(soak_disk.BoundedStorage):
    """The same small disk where the engine runs as root: then the host's own mounts are the engine's (sudo without a
    password, as a workflow's computer has it)."""

    def mount(self):
        self.run(["sudo", "-n", *soak_disk.mount_command(0, self.path, self.mib)[len(soak_disk._enter(0)):]])
        self.mounted = True

    def unmount(self):
        if self.mounted:
            self.run(["sudo", "-n", "umount", str(self.path)])
            self.mounted = False


def small_disk(stack, path):
    """A disk of its own for the storage, whichever way the engine runs."""
    image = stack.command(["docker", "image", "inspect", "--format", "{{.Id}}", stack.env["TQA_RUNTIME_IMAGE"]])
    if "name=rootless" in stack.command(["docker", "info", "--format", "{{.SecurityOptions}}"]):
        return soak_disk.BoundedStorage(path, STORAGE_MIB, soak_disk.engine_child_pid(os.environ["XDG_RUNTIME_DIR"]), image,
                                        stack.command)
    return RootStorage(path, STORAGE_MIB, 0, image, stack.command)


def login(person, email, password):
    return person.request("/api/v1/auth/login", {"email": email, "password": password})[0]


def password_case(stack):
    """E2E-OPS-002: the guide's lines (docs/admin-guide/settings-people.md) typed into a shell."""
    admin = administrator(stack)
    other = member(stack, admin)
    lines = between("docs/admin-guide/settings-people.md", "For scripts, and for an installation made by hand", "sh").splitlines()
    assert lines[0].startswith("export TQA_INSTALL_DIR="), lines[0]
    # The guide says to change the first line to the installation's folder; the installer's compose.env is written here.
    settings = stack.directory.parent / "installed"
    settings.mkdir(mode=0o700)
    compose.write(settings / "compose.env", "".join("{}={}\n".format(name, value) for name, value in stack.env.items()
                                                    if name.startswith("TQA_") or name == "COMPOSE_PROJECT_NAME"))
    script = "\n".join(["export TQA_INSTALL_DIR=" + str(settings), *lines[1:]])
    assert "ana@example.com" in script

    def typed(email, password):
        # The names an installer's shell has: Compose reads the rest from compose.env.
        env = {name: value for name, value in stack.env.items() if not name.startswith(("TQA_", "COMPOSE_"))}
        done = subprocess.run(["bash", "-c", script.replace("ana@example.com", email)], input=password + "\n", text=True,
                              env=env, cwd=ROOT, capture_output=True, timeout=120)
        return done.returncode, done.stdout + done.stderr
    new = "a-new-synthetic-" + secrets.token_hex(12)
    code, weak = typed(MEMBER, "short")
    print("a weak password: exit {}, {}".format(code, weak.strip()[-300:]), flush=True)
    assert "Traceback" not in weak and other.request("/api/v1/auth/me")[0] == 200, "a refused password changed something"
    unknown_code, unknown = typed("nobody@example.invalid", new)
    print("an unknown person: exit {}, {}".format(unknown_code, unknown.strip()[-300:]), flush=True)
    code, said = typed(MEMBER, new)
    assert MEMBER in said, "the command prints the account: {}".format(said[-500:])
    assert other.request("/api/v1/auth/me")[0] == 401, "the person's session goes on"
    assert login(other, MEMBER, new) in (200, 204), "the new password doesn't sign in"
    assert admin.request("/api/v1/auth/me")[0] == 200, "somebody else's session ended"
    for where, text in (("the command", said), ("the log", stack.logs()), ("the audit", stack.command(
            stack.configuration + ["exec", "-T", "postgres", "psql", "-U", "tqa", "-d", "gateway", "-At", "-c",
                                   "SELECT row_to_json(admin_audit) FROM admin_audit"]))):
        assert new not in text, where + " holds the password"
    print("E2E-OPS-002: the guide's lines set the password; the person's session ended, nobody else's did", flush=True)


def proxy_service(stack):
    """Caddy as the guide sets it up for a server with only an address, in front of this installation."""
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    text = between("docs/admin-guide/README.md", "With `tls internal`, Caddy makes a certificate authority", "")
    for shown, here in (("https://192.0.2.20", "https://127.0.0.1:8443"), ("192.0.2.20", "127.0.0.1"),
                        ("localhost:8080", "gateway:8080")):
        assert shown in text, "the guide's Caddyfile has no " + shown
        text = text.replace(shown, here)
    compose.write(stack.directory.parent / "Caddyfile", text)
    (stack.directory.parent / "Caddyfile").chmod(0o644)
    images = (ROOT / "deploy" / "third-party-images.toml").read_text()
    digest = re.search(r'repository = "caddy"\ndigest = "(sha256:[0-9a-f]{64})"', images)[1]
    return port, {"proxy": {"image": "caddy@" + digest, "networks": ["control"], "ports": ["127.0.0.1:{}:8443".format(port)],
                            "volumes": [{"type": "bind", "source": str(stack.directory.parent / "Caddyfile"),
                                         "target": "/etc/caddy/Caddyfile", "read_only": True}]}}


# Somebody at a computer of their own: signs in through the proxy with each word on the standard input, one after another.
GUEST = """
import json, sys, urllib.error, urllib.request, ssl
email, forged, *words = json.load(sys.stdin)
context = ssl.create_default_context(cadata=open("/root.crt").read()); context.check_hostname = False
for word in words:
    # By the proxy's own address, and with the name people type: the guide's proxy answers for that one alone.
    headers = {"Origin": sys.argv[1], "Host": sys.argv[1].split("//")[1], "Content-Type": "application/json"}
    if forged: headers["X-Forwarded-For"] = forged + str(words.index(word) + 1)
    request = urllib.request.Request("https://" + sys.argv[2] + ":8443/api/v1/auth/login", headers=headers,
                                     data=json.dumps({"email": email, "password": word}).encode())
    try: print(urllib.request.urlopen(request, context=context, timeout=20).status)
    except urllib.error.HTTPError as error: print(error.code)
"""


def proxy_case(stack):
    """E2E-OPS-003."""
    root = stack.directory.parent / "root.crt"
    wait(lambda: subprocess.run(stack.configuration + ["exec", "-T", "proxy", "test", "-s", "/data/caddy/pki/authorities/local/root.crt"],
                                env=stack.env, capture_output=True, timeout=30).returncode == 0, 60, "Caddy made its authority")
    compose.write(root, stack.command(stack.configuration + ["exec", "-T", "proxy", "cat",
                                                             "/data/caddy/pki/authorities/local/root.crt"]) + "\n")
    root.chmod(0o644)
    # From now on this program trusts the proxy's authority, as a computer does that was given the certificate.
    os.environ["SSL_CERT_FILE"] = str(root)
    stack.client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    member(stack, administrator(stack))
    password = stack.env["TQA_STACK_PASSWORD"]
    address = stack.command(["docker", "inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
                             stack.command(stack.configuration + ["ps", "-q", "proxy"])])
    network = "{}_control".format(stack.env["COMPOSE_PROJECT_NAME"])

    # Three computers that stay for the whole case: Docker gives a container's address away again once it is gone.
    names = {name: "{}-{}".format(stack.env["COMPOSE_PROJECT_NAME"], name) for name in ("one", "two", "three")}
    stack.guests = list(names.values())
    for name in names.values():
        stack.command(["docker", "run", "-d", "--rm", "--name", name, "--network", network, "-v", str(root) + ":/root.crt:ro",
                       "--entrypoint", "sleep", stack.env["TQA_RUNTIME_IMAGE"], "1800"])

    def guest(computer, email, words, forged=""):
        """The answers to the sign-ins from one computer."""
        done = subprocess.run(["docker", "exec", "-i", names[computer], "python3", "-c", GUEST, stack.origin, address],
                              input=json.dumps([email, forged, *words]), text=True, env=stack.env, capture_output=True, timeout=180)
        assert done.returncode == 0, done.stderr[-600:]
        return [int(line) for line in done.stdout.split()]
    wrong = ["wrong-{}".format(number) for number in range(12)]
    # Before the gateway knows the proxy, everyone behind it shares one limit, and the log says which address to name.
    assert guest("one", "robustness@example.invalid", wrong)[-1] == 429
    shared = guest("two", "robustness@example.invalid", [password])
    line = [line for line in stack.logs().splitlines() if "say that they come from someone else" in line]
    print("before: one person's wrong passwords, then the other's right one: {}; the log names {}".format(shared, address), flush=True)
    assert shared == [429], "the limit wasn't shared: the case shows nothing"
    assert len(line) == 1 and address in line[0], "the log doesn't name the proxy once: {}".format(line)
    stack.edit(lambda text: text + '\n[server]\ntrusted_proxies = ["{}"]\n'.format(address))
    # Now each computer has its own ten tries, and a written header helps nobody past them.
    tries = guest("one", "robustness@example.invalid", wrong)
    assert tries == [401] * 10 + [429] * 2, "ten tries a minute: {}".format(tries)
    forged = guest("two", MEMBER, wrong, forged="198.51.100.")
    assert forged == [401] * 10 + [429] * 2, "a forged header went past the limit: {}".format(forged)
    assert guest("three", "robustness@example.invalid", [password]) == [200], "one person's tries kept another out"
    behind_the_proxy(stack, password)
    print("E2E-OPS-003: behind Caddy each computer has its ten tries, a forged address helps nobody, and live events and "
          "an upload of 20 MiB went through", flush=True)


def behind_the_proxy(stack, password):
    """A person's browser on the proxy's address: live events as they come, a large upload, a whole run."""
    person = robustness.Stack(stack.directory, stack.env)
    person.origin = stack.origin
    person.request("/api/v1/auth/login", {"email": "robustness@example.invalid", "password": password})
    task = person.request("/api/v1/conversations", {"title": "Behind the proxy", "model_route": "local"})["id"]
    path = "/api/v1/conversations/" + task
    data = os.urandom(20 * 1024 * 1024)
    upload = urllib.request.Request(stack.origin + path + "/uploads?name=large.bin", data=data, headers={
        "Origin": stack.origin, "Content-Type": "application/octet-stream", "Idempotency-Key": secrets.token_hex(16)})
    with person.client.open(upload, timeout=60) as answer:
        assert answer.status in (200, 201), answer.status
    stream = person.request(path + "/events?stream=1&protocol=1", after=0)
    try:
        person.request(path + "/messages", {"text": "Tell it slowly.", "attachments": ["uploads/large.bin"]})
        stream.until("text.delta")
        first = time.monotonic()
        stream.until("run.completed")
        waited = time.monotonic() - first
    finally:
        stream.response.close()
    print("the first words came {:.1f} s before the run's end".format(waited), flush=True)
    assert waited > 5, "the proxy held the live events back: {:.1f} s".format(waited)


def skills_case(stack):
    """E2E-OPS-004: the guide's own example (docs/developers/skills.md), set up by deploy/README.md."""
    # The new version's images; the installation may begin on an older one's.
    admin = administrator(stack)
    task = admin.task("Skill", "Use the skill quarter-report on the sales.")
    used(admin, task, 1)
    new = {name: stack.env.get("TQA_UPGRADE_TO_" + name) for name in ("GATEWAY_IMAGE", "WEB_IMAGE")}
    for name, image in new.items():
        if image:
            stack.env["TQA_" + name] = image
    # Without the overlay, as somebody who forgets it: the gateway doesn't start, and its log says what is missing.
    overlay = stack.configuration.index("deploy/compose/skills.yml") - 1
    without = stack.configuration[:overlay] + stack.configuration[overlay + 2:]
    started = subprocess.run(without + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "60"], env=stack.env, cwd=ROOT,
                             capture_output=True, text=True, timeout=180)
    said = [line for line in stack.logs().splitlines() if "skills" in line]
    print("without the overlay: exit {}; the log: {}".format(started.returncode, said[-1:]), flush=True)
    assert started.returncode != 0 and said, "the installation runs without its skills and says nothing"
    robustness.Stack.up(stack)
    wait(lambda: admin.request("/api/v1/auth/me")[0] == 200, 60, "the gateway answers again")
    admin.ok("/api/v1/conversations/{}/messages".format(task), {"text": "Once more, please.", "attachments": []})
    used(admin, task, 2)
    print("E2E-OPS-004: a task loaded the installation's skill and ran its helper, before and after {}; an installation "
          "started without the overlay says so".format("the upgrade" if new["GATEWAY_IMAGE"] else "a new start (no older "
                                                       "images were named: no upgrade was tried)"), flush=True)


def used(person, task, count):
    wait(lambda: ended(person, task, count), 240, "the run ended")
    events = [frame["event"] for frame in person.events(task)]
    loaded = [event for event in events if event["type"] == "context.loaded"][-1]
    assert SKILL in json.dumps(loaded), "the skill isn't offered: {}".format(loaded)
    results = json.dumps([event for event in events if event["type"] == "tool.result"][-2:])
    assert "Quarter report" in results, "the skill's words didn't reach the agent"
    # 100.50 + 49.50 and 70; line 5 can't be read.
    for wanted in ("grand total: 220.00", "rows not read: 5", "North,2026-10,150.00", "South,2026-11,70.00"):
        assert wanted in json.dumps(events), "the helper didn't say {!r}: {}".format(wanted, results[-900:])


def skills_folder(stack):
    """The folder, its owner, the overlay and the setting, as deploy/README.md has them."""
    folder = stack.directory.parent / "skills"
    skill = folder / SKILL
    skill.mkdir(parents=True)
    folder.chmod(0o755), skill.chmod(0o755)
    for name, language in (("SKILL.md", "markdown"), ("summarise.py", "python")):
        compose.write(skill / name, between("docs/developers/skills.md", "`{}/{}`:\n".format(SKILL, name), language))
        (skill / name).chmod(0o644)
    line = re.search(r"`(docker run --rm --network none --user 0:0 [^`]*chown -R 1000:1000 /skills)`",
                     (ROOT / "deploy" / "README.md").read_text())[1]
    stack.command(line.replace("/srv/tqa-skills", str(folder)).split())
    stack.env["TQA_SKILLS_ROOT"] = str(folder)
    stack.configuration = stack.configuration + ["-f", "deploy/compose/skills.yml"]
    config = stack.directory / "gateway.toml"
    compose.write(config, config.read_text() + "\n[skills]\nroot = {}\n".format(json.dumps(str(folder))))
    return folder


def disk_case(stack):
    """E2E-OPS-005: uploads, copies, new tasks and running ones while the storage disk is full, and after."""
    admin = administrator(stack)
    task = admin.task("Notes", "Keep notes, please.")
    wait(lambda: ended(admin, task), 180, "the first run ended")
    path = "/api/v1/conversations/" + task
    workspace = admin.ok(path)["workspace_id"]

    def upload():
        request = urllib.request.Request(stack.origin + path + "/uploads?name=paper{}.bin".format(secrets.token_hex(3)),
                                         data=os.urandom(1024 * 1024), headers={
            "Origin": stack.origin, "Content-Type": "application/octet-stream", "Idempotency-Key": secrets.token_hex(16)})
        try:
            with admin.client.open(request, timeout=60) as answer:
                return answer.status, None
        except urllib.error.HTTPError as error:
            return error.code, json.loads(error.read(65536) or b"null")
    asks = {"an upload": upload,
            "a copy of the workspace": lambda: admin.request("/api/v1/workspaces/{}/fork".format(workspace), {"name": "A copy"}),
            "a new task": lambda: admin.request("/api/v1/conversations", {"title": "Another", "model_route": "local"}),
            "a message": lambda: admin.request(path + "/messages", {"text": "Go on.", "attachments": []})}
    assert upload()[0] in (200, 201), "the control: an upload while there is room"
    seen = len(admin.events(task))

    def copy_state():
        """What the list says of the copy, if there is one."""
        return [(item["state"], item.get("size_bytes")) for item in admin.ok("/api/v1/workspaces")["items"]
                if item.get("name") == "A copy"]
    stack.storage.fill()
    try:
        answers = {what: ask() for what, ask in asks.items()}
        for what, (status, body) in answers.items():
            error = (body or {}).get("error") or {}
            print("full disk, {}: {} {} {}".format(what, status, error.get("code"), error.get("message")), flush=True)
        assert answers["an upload"][0] >= 400, "an upload was taken on a full disk"
        time.sleep(20)
        since = [frame["event"] for frame in admin.events(task)][seen:]
        print("full disk, the task after 20 s: {}".format([(event["type"], event.get("code") or event.get("reason"))
                                                           for event in since]), flush=True)
        status, ready = admin.request("/readyz?detail=1")
        print("full disk, the copy: {}; Status: {} {}".format(copy_state(), status, json.dumps(ready)[:900]), flush=True)
        copies = copy_state()
        assert admin.request("/api/v1/conversations")[0] == 200, "the page's own reads fail"
    finally:
        stack.storage.free()
    before = [frame["event"]["type"] for frame in admin.events(task)].count("run.completed")
    freed = time.monotonic()
    admin.ok(path + "/messages", {"text": "There is room again.", "attachments": []})
    wait(lambda: [frame["event"]["type"] for frame in admin.events(task)].count("run.completed") > before, 180,
         "the task went on after there was room")
    print("the task went on {:.0f} s after there was room".format(time.monotonic() - freed), flush=True)
    assert upload()[0] in (200, 201), "an upload after there is room"
    assert "ready" not in [state for state, _ in copies], "a copy made on a full disk counts as whole: {}".format(copies)
    again = admin.request("/api/v1/workspaces/{}/fork".format(workspace), {"name": "A second copy"})
    assert again[0] == 202, "a copy after there is room: {}".format(again)
    wait(lambda: any(item.get("name") == "A second copy" and item["state"] == "ready"
                     for item in admin.ok("/api/v1/workspaces")["items"]), 60, "the second copy is ready")
    print("E2E-OPS-005: on a full disk an upload was refused and no copy counted as whole; the task, an upload and a "
          "copy went on once there was room", flush=True)


# How much later than the gateway the database is there: an engine starts them in no order, and a database cut off reads
# its own log first.
DATABASE_LATER = 12


def power_case(stack):
    """E2E-OPS-006: a power cut while one task works, a message waits, a watcher runs and another task sleeps."""
    admin = administrator(stack)
    quiet, busy, watching = (admin.task(text, text) for text in ("Keep notes", "Work through the cut", "Watch through the cut"))

    def kinds(task):
        return [frame["event"]["type"] for frame in admin.events(task) if frame.get("event")]
    wait(lambda: ended(admin, quiet) and ended(admin, watching), 240, "the note is written and the watcher runs")
    wait(lambda: "tool.call" in kinds(busy), 180, "the long command runs")
    admin.ok("/api/v1/conversations/{}/messages".format(busy), {"text": "And this one waits.", "attachments": []})
    time.sleep(3)
    services = stack.command(stack.configuration + ["ps", "-q"]).split()
    sandboxes = stack.command(["docker", "ps", "-q", "--no-trunc", "--filter", "label=tqa.instance=" + stack.env["TQA_SANDBOX_NETWORK"]]).split()
    assert len(sandboxes) == 3, sandboxes
    stack.command(["docker", "kill", *services, *sandboxes])
    policies = {}
    for line in stack.command(["docker", "inspect", "--format", "{{.Id}} {{.HostConfig.RestartPolicy.Name}} "
                               "{{index .Config.Labels \"com.docker.compose.service\"}} {{.State.Running}}", *services, *sandboxes]).replace("<no value>", "").splitlines():
        identity, policy, service, running = (line.split(" ") + ["", ""])[:4]
        policies[service or identity[:12]] = (identity, policy, running)
    print("E2E-OPS-006: cut off: {}".format({name: value[1:] for name, value in policies.items()}), flush=True)
    for name in ("postgres", "gateway", "web"):
        assert policies[name][1] == "unless-stopped", "{} wouldn't come back by itself: {}".format(name, policies[name])
    # What the engine starts by itself after a restart, and the scripted model, which stands for a server elsewhere.
    back = [name for name, value in policies.items() if value[1] in ("always", "unless-stopped") or name == "fake-model"]
    began = time.monotonic()
    stack.command(["docker", "start", *(policies[name][0] for name in back if name != "postgres")])
    time.sleep(DATABASE_LATER)
    stack.command(["docker", "start", policies["postgres"][0]])

    def answers():
        try:
            return admin.request("/api/v1/auth/me")[0] == 200
        except (OSError, http.client.HTTPException):
            return False
    wait(answers, 180, "the installation answers again, and the person is still signed in")
    count = stack.command(["docker", "inspect", "--format", "{{.RestartCount}}", policies["gateway"][0]])
    print("E2E-OPS-006: back {:.0f} s after the start, the gateway started again {} times meanwhile".format(
        time.monotonic() - began, count), flush=True)
    wait(lambda: kinds(busy).count("run.completed") == 2, 300, "the work went on and the waiting message was answered")
    runs = [kind for kind in kinds(busy) if kind.startswith("run.")]
    print("E2E-OPS-006: the task that worked: {}".format(runs), flush=True)
    assert "run.failed" not in runs and runs.count("run.started") == 2, runs
    wait(lambda: ended(admin, watching, 2), 300, "the task with the watcher was told")
    admin.ok("/api/v1/conversations/{}/messages".format(quiet), {"text": "And another.", "attachments": []})
    wait(lambda: ended(admin, quiet, 2), 240, "the task that slept")
    results = [frame["event"]["content"] for frame in admin.events(quiet) if frame.get("event", {}).get("type") == "tool.result"]
    assert "note 2" in results[-1], results
    out = Path(os.environ.get("TQA_WEB_EVIDENCE_DIR") or tempfile.mkdtemp(prefix="e2e-ops-006-"))
    out.mkdir(parents=True, exist_ok=True)
    for name, task, words in (("busy", busy, "I went on after the cut."), ("watching", watching, "I start it again.")):
        for width, text in browse(admin, out, "read", path="/c/" + task, name=name)["texts"].items():
            print("--- {} at {}:\n{}".format(name, width, text[-900:]), flush=True)
            assert words in text, text[-900:]

    def left():
        return [identity for identity in sandboxes if stack.command(["docker", "ps", "-aq", "--no-trunc", "--filter", "id=" + identity])]
    wait(lambda: not left(), 330, "the ended environments are cleared away", every=5)
    print("E2E-OPS-006: all came back without a hand, the work went on, both messages were answered, the watcher's task was told",
          flush=True)


CASES = {"password": password_case, "proxy": proxy_case, "skills": skills_case, "disk": disk_case, "power": power_case}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("case", choices=sorted(CASES))
    args = parser.parse_args()
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    if args.case == "skills" and env.get("TQA_UPGRADE_FROM_GATEWAY_IMAGE"):
        for name in ("GATEWAY_IMAGE", "WEB_IMAGE"):
            env["TQA_UPGRADE_TO_" + name], env["TQA_" + name] = env["TQA_" + name], env["TQA_UPGRADE_FROM_" + name]
    compose.teardown_on_signals()
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-installation-")
    directory = compose.installation(temporary)
    stack, failure, services, folder = Stack(directory, env), None, None, None
    try:
        if args.case == "proxy":
            port, services = proxy_service(stack)

            def before():
                config, stack.origin = directory / "gateway.toml", "https://127.0.0.1:{}".format(port)
                compose.write(config, re.sub(r"(?m)^public_origin=.*$", "public_origin='{}'".format(stack.origin), config.read_text()))
            stack.before = before
        elif args.case == "skills":
            stack.before = lambda: skills_folder(stack)
            folder = directory.parent / "skills"
        elif args.case == "disk":
            def before():
                stack.storage = small_disk(stack, directory / "storage")
                stack.storage.mount()
            stack.before = before
        stack.prepare(args.case, scenario=SCENARIO, services=services)
        CASES[args.case](stack)
    except BaseException as error:
        failure = error
        print("Installation contract failed: {}: {}".format(type(error).__name__, compose.redact(str(error), env)), flush=True)
    finally:
        robustness.keep_logs(env, failure, stack.configuration)
        for name in getattr(stack, "guests", []):
            subprocess.run(["docker", "rm", "-f", name], env=env, capture_output=True, timeout=60)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        if folder is not None and folder.exists():
            compose.ownership(folder, env)
        if getattr(stack, "storage", None):
            failure = robustness_down(stack, failure)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


def robustness_down(stack, failure):
    """The services let go of the storage before its small disk is taken away."""
    try:
        stack.command(stack.configuration + ["down", "--timeout", "10"])
        stack.storage.unmount()
    except Exception as error:
        return failure or error
    return failure


if __name__ == "__main__":
    main()
