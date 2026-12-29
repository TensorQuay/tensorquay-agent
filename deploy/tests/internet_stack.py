"""E2E-NET-001 to 003 and 005: what a task reaches outside, on a real installation with the testkit's fake model.

  packages  E2E-NET-001: pip, npm, go and git with nothing but the two ready-made lists (needs the internet, no key)
  internal  E2E-NET-002: a server of the person's own network, by its name
  silence   E2E-NET-003: a service that thinks longer than the proxy waits, and the setting that lets it (six minutes)
  many      E2E-NET-005: one task holds as many connections as all tasks together may have, and another asks for one

Usage: TQA_DOCKER_TESTS=1 python3 deploy/tests/internet_stack.py packages|internal|silence|many
The tools are the Workstation's own, the environment a new installation starts tasks in."""

import argparse
import http.server
import json
import os
import socket
import tempfile
import threading
import time

import compose
import demo_ux
import installation_stack
import robustness
from sandboxes_stack import administrator, ended, reply, scripted, shell, wait

NAME = "reports.office.example"
# The proxy's own wait is 300 s; the service thinks a little longer. With the setting it may.
THINKS, WAITS = 312, 330

FETCH = r"""cd /workspace && rm -rf fetch && mkdir fetch && cd fetch
one() { n=$1; shift; if timeout 90 "$@" > "$n.out" 2>&1; then echo "$n ok"; else echo "$n FAILED: $(tail -n 2 "$n.out" | tr '\n' ' ' | cut -c1-300)"; fi; }
one pip python3 -m pip download --no-input --disable-pip-version-check --retries 0 -d wheels idna
export npm_config_cache=$PWD/npm; one npm npm pack --no-audit --no-fund is-odd@3.0.1
export GOPATH=$PWD/go GOCACHE=$PWD/gocache GOFLAGS=-modcacherw GOTOOLCHAIN=local
mkdir m && cd m && printf 'module probe\n\ngo 1.21\n' > go.mod; one go go mod download -x golang.org/x/text@v0.14.0; cd ..
one git git clone --depth 1 https://github.com/octocat/Hello-World.git
ls wheels *.tgz Hello-World 2>/dev/null | tr '\n' ' '"""

# All that the tasks of an installation may hold together, and how long one task keeps them.
CONNECTIONS, HELD_SECONDS = 256, 40
HOLD = """import os, socket, time, urllib.parse
proxy = urllib.parse.urlsplit(os.environ["http_proxy"]); held = []
for _ in range({}):
    one = socket.create_connection((proxy.hostname, proxy.port), 20); one.settimeout(20)
    one.sendall(b"CONNECT {}:PORT HTTP/1.1\\r\\nHost: {}:PORT\\r\\n\\r\\n")
    answer = one.recv(200)
    assert b" 200" in answer.split(b"\\r\\n")[0], (len(held), answer)
    held.append(one)
print("holding", len(held), flush=True)
time.sleep({})""".format(CONNECTIONS, NAME, NAME, HELD_SECONDS)

SCENARIO = {"model": "fixture", "select": "prompt", "responses": (
    scripted("Fetch the packages", [shell(FETCH), reply("Fetched."), shell(FETCH), reply("Fetched again.")])
    + scripted("Read the report", [item for _ in range(2) for item in (
        shell("curl -sS --max-time 400 -w ' status %{http_code} after %{time_total} s' http://" + NAME + ":PORT/report 2>&1; echo \" exit $?\""),
        reply("Read."))])
    + scripted("Hold them all", [shell("cat > hold.py <<'EOF'\n" + HOLD + "\nEOF\npython3 hold.py"), reply("Let go.")]))}


class Office(http.server.BaseHTTPRequestHandler):
    """A server of the person's own network: it answers `seconds` after it was asked."""
    seconds, asked = 0, []

    def do_GET(self):
        type(self).asked.append(self.path)
        time.sleep(self.seconds)
        body = b"The report is ready."
        try:
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except OSError:
            pass  # the asker had gone

    def log_message(self, *arguments):
        pass


def results(person, task):
    return [str(frame["event"]["content"]) for frame in person.events(task) if frame["event"]["type"] == "tool.result"]


def run(person, title, words, count=1, task=None, seconds=420):
    """The result of the task's `count`th run, in which it runs one command; and the task."""
    if task is None:
        task = person.task(title, words)
    else:
        person.ok("/api/v1/conversations/{}/messages".format(task), {"text": words, "attachments": []})
    wait(lambda: ended(person, task, count), seconds, "the run ended")
    return results(person, task)[-1], task


def packages_case(stack):
    """E2E-NET-001. The lists are typed into the gateway by hand; the sites behind them change without asking."""
    admin = administrator(stack)
    before, task = run(admin, "Packages", "Fetch the packages, please.")
    print("with no list:\n" + before[:900], flush=True)
    assert " ok" not in before, "something was fetched with an empty list"
    for preset in ("package_registries", "code_hosting"):
        admin.ok("/api/v1/admin/egress/presets/" + preset, {})
    after, task = run(admin, "", "Now again, please.", 2, task)
    print("with the two ready-made lists:\n" + after[:900], flush=True)
    refused = [(item.get("host"), item.get("port")) for item in admin.ok("/api/v1/admin/egress/refusals")["items"]]
    print("refused by the proxy, both runs together: {}".format(refused), flush=True)
    for tool in ("pip", "npm", "go", "git"):
        assert tool + " ok" in after, "{} didn't get its package with the ready-made lists alone".format(tool)
    print("E2E-NET-001: pip, npm, go and git each fetched a package with the two ready-made lists alone, and nothing "
          "without them", flush=True)


def office(stack, seconds):
    server = http.server.ThreadingHTTPServer((stack.lan, stack.office_port), Office)
    Office.seconds, Office.asked = seconds, []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def rule(admin, internal, version=None):
    port = int(admin.stack.office_port)
    admin.ok("/api/v1/admin/egress/" + NAME, {"ports": [port], "internal": internal, **({"version": version} if version else {})},
             method="PUT")


def internal_case(stack):
    """E2E-NET-002: refused by a plain rule, reached once the administrator marks it as an internal server."""
    admin, server = administrator(stack), office(stack, 0)
    try:
        rule(admin, False)
        plain, task = run(admin, "Report", "Read the report, please.")
        print("a plain rule: " + plain[:400], flush=True)
        assert "The report is ready." not in plain and not Office.asked, "a plain rule reached a private address"
        version = next(item["version"] for item in admin.ok("/api/v1/admin/egress")["items"] if item["host"] == NAME)
        rule(admin, True, version)
        marked, task = run(admin, "", "And now?", 2, task)
        print("marked as an internal server: " + marked[:400], flush=True)
        assert "The report is ready. status 200" in marked and Office.asked == ["/report"], (marked, Office.asked)
    finally:
        server.shutdown()
    print("E2E-NET-002: a server of the person's own network was refused by name under a plain rule and reached under an "
          "internal one", flush=True)


def silence_case(stack):
    """E2E-NET-003: what the program says when the proxy ends a connection on which nothing moved, and with the setting."""
    admin, server = administrator(stack), office(stack, THINKS)
    try:
        rule(admin, True)
        cut, task = run(admin, "Report", "Read the report, please.", seconds=600)
        print("the default wait: " + cut[:400], flush=True)
        assert "The report is ready." not in cut, "nothing moved for {} s and the connection lived".format(THINKS)
        stack.edit(lambda text: text.replace("[egress]\n", "[egress]\nidle_seconds={}\n".format(WAITS + 60), 1))
        wait(lambda: admin.request("/api/v1/auth/me")[0] == 200, 60, "the gateway answers again")
        kept, task = run(admin, "", "Once more, please.", 2, task, seconds=600)
        print("with idle_seconds: " + kept[:400], flush=True)
        assert "The report is ready. status 200" in kept, kept
    finally:
        server.shutdown()
    print("E2E-NET-003: a service that thinks {} s is cut by the default wait and answers with idle_seconds".format(THINKS),
          flush=True)


def many_case(stack):
    """E2E-NET-005: the one past them all isn't refused: it waits, without a word, and goes once one is let go."""
    admin, server = administrator(stack), office(stack, 0)
    try:
        rule(admin, True)
        holder = admin.task("Holder", "Hold them all")
        wait(lambda: "tool.call" in [frame["event"]["type"] for frame in admin.events(holder) if frame.get("event")], 180, "it begins")
        # Opening them takes a moment; the holder's own output at its end says that it had them all.
        time.sleep(8)
        began = time.monotonic()
        said, _ = run(admin, "Report", "Read the report, please.", seconds=240)
        waited = time.monotonic() - began
        print("the one past {}: {} (asked, started and answered in {:.0f} s)".format(CONNECTIONS, said[:300], waited), flush=True)
        assert "The report is ready. status 200" in said, said[:600]
        took = float(said.split(" after ")[1].split(" s")[0])
        assert took > 5, "it didn't wait: {} s".format(took)
        wait(lambda: ended(admin, holder), 120, "the holder let go")
        assert "holding {}".format(CONNECTIONS) in results(admin, holder)[0], results(admin, holder)[0][:900]
    finally:
        server.shutdown()
    print("E2E-NET-005: past {} connections the next one waited {:.0f} s and then went".format(CONNECTIONS, took), flush=True)


CASES = {"many": many_case, "packages": packages_case, "internal": internal_case, "silence": silence_case}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("case", choices=sorted(CASES))
    args = parser.parse_args()
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.teardown_on_signals()
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-internet-")
    directory = compose.installation(temporary)
    stack, failure, services = installation_stack.Stack(directory, env), None, None
    # An address this computer has on its own network stands for another computer there: `internal_never`, where an
    # administrator names this computer's own addresses, names a different one.
    stack.lan = demo_ux.lan_host(env)
    with socket.socket() as reservation:
        reservation.bind((stack.lan, 0))
        stack.office_port = reservation.getsockname()[1]
    if args.case != "packages":
        services = {"gateway": {"extra_hosts": ["{}:{}".format(NAME, stack.lan)]}}

    def before():
        config = directory / "gateway.toml"
        compose.write(config, config.read_text() + "\n[egress]\nlisten=\"0.0.0.0:3128\"\ninternal_never=[\"192.0.2.20\"]\n")
    stack.before = before
    scenario = json.loads(json.dumps(SCENARIO).replace(":PORT", ":{}".format(stack.office_port)))
    if args.case == "silence":
        # A command may take ten minutes when its caller says so.
        for response in scenario["responses"]:
            for event in response["events"]:
                if event["type"] == "tool_call":
                    event["arguments"]["timeout_ms"] = 600_000
    elif args.case == "packages":
        for response in scenario["responses"]:
            for event in response["events"]:
                if event["type"] == "tool_call":
                    event["arguments"]["timeout_ms"] = 400_000
    try:
        stack.prepare(args.case, scenario=scenario, services=services)
        CASES[args.case](stack)
    except BaseException as error:
        failure = error
        print("Internet contract failed: {}: {}".format(type(error).__name__, compose.redact(str(error), env)), flush=True)
    finally:
        robustness.keep_logs(env, failure, stack.configuration)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
