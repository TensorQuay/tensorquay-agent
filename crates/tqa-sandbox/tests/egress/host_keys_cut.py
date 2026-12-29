"""SEC-072 and SEC-073 (ADR-0037): what happens to a key while a run calls with it, in Docker and in a microVM.

- SEC-072: the person deletes the key. The run loses it at once, on the connection it holds and on a fresh one, in words;
  the keyed host gets nothing more, and the run goes on to its end.
- SEC-073: the gateway stops and starts again (SEC-055 has it for Docker, with its files). The held connection ends with
  the gateway; a fresh one's call is swapped and answered, and the same sandbox completes the run.

A microVM has no `docker exec`, so the run isn't told what happened: it calls about twice a second until it sees it, and
the test acts once the keyed host has had its first calls.

Run from the repository root (the microVM's as `host_keys_microvm.py`):
    PYTHONPATH=crates/tqa-sandbox/tests TQA_DOCKER_TESTS=1 TQA_GATEWAY_IMAGE=sha256:<gateway image id> \\
    TQA_RUNTIME_TEST_IMAGE=<workstation runtime image> python3 -m egress.host_keys_cut docker|firecracker
"""
import json
import os
import signal
import sys
import tempfile
import time

from .host_keys import NAME, HostKeyStack, finished, interrupted, results
from .host_keys_microvm import MicrovmHostKeyStack, scripted, shell
from .stack import compose

DELETED, RESTARTED = "Call while the key is deleted", "Call while the server restarts"
DEADLINE_SECONDS = 900

# Two calls each round, one on a connection held from the first and one on its own. It ends once the fresh call is refused,
# or answered again after a round without an answer; two minutes at most.
CALLS = r"""python3 - <<'EOF'
import http.client, os, ssl, time, urllib.parse
proxy = urllib.parse.urlsplit(os.environ["HTTPS_PROXY"])
context = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
headers = {"Authorization": "Bearer " + os.environ["KEY"]}
def connect():
    connection = http.client.HTTPSConnection(proxy.hostname, proxy.port, timeout=20, context=context)
    connection.set_tunnel("HOST", 8443)
    return connection
def call(connection):
    try:
        connection.request("GET", "/echo", headers=headers)
        answer = connection.getresponse()
        return answer.status, answer.read(4096).decode(errors="replace")
    except (OSError, http.client.HTTPException) as error:
        return 0, type(error).__name__ + " " + str(error)
held, gone, answered, last = connect(), False, 0, []
deadline = time.monotonic() + 120
while time.monotonic() < deadline:
    for which in ("held", "fresh"):
        if which == "held" and held is None:
            continue
        status, body = call(held if which == "held" else connect())
        answered += status == 200
        if [which, status] not in [one[:2] for one in last]:
            last.append([which, status, body[:300]])
        if which == "held" and status != 200:
            held = None
        if which == "fresh":
            over = status == 403 or (gone and status == 200)
            gone = gone or status == 0
    if over:
        break
    time.sleep(0.4)
for which, status, body in last:
    print(which, status, " ".join(body.split()))
print("answered", answered)
EOF"""


def responses(address):
    host = address[len("https://"):].rsplit(":", 1)[0]
    command = CALLS.replace("HOST", host).replace('"KEY"', '"' + NAME + '"')
    return [item for phrase in (DELETED, RESTARTED) for item in (
        scripted(phrase, shell(command)), scripted(phrase, [{"type": "text", "text": "The calls are over."}]))]


def cut_of(base):
    class CutStack(base):
        def scenario(self):
            super().scenario()
            compose.ownership(self.directory, self.env)
            compose.write(self.directory / "scenario.json", json.dumps({
                "model": "fixture", "select": "prompt", "responses": responses(self.address)}))
    return CutStack


def calling(stack, title, phrase):
    """A task whose run has made its first calls."""
    before = len(stack.received())
    conversation, path, stream = stack.task(title, phrase)
    deadline = time.monotonic() + 180
    while len(stack.received()) < before + 4:
        assert time.monotonic() < deadline, "the run's first calls never reached the keyed host"
        time.sleep(0.3)
    return conversation, path, stream, before


def told(stored):
    """The run's own report: what each connection first said for each status, and how many calls were answered."""
    output = results(stored)[-1]["content"]
    said = {}
    for line in output.splitlines():
        which, status, words = (line.split(" ", 2) + ["", ""])[:3]
        if which in ("held", "fresh"):
            said[which, int(status)] = words
        elif which == "answered":
            said["answered"] = int(status)
    return said, output


def sec_072(stack):
    _, path, stream, before = calling(stack, "The key goes", DELETED)
    stack.request("/api/v1/host-keys/{}?version={}".format(stack.key["id"], stack.key["version"]), method="DELETE")
    deleted = len(stack.received())
    said, output = told(finished(stack, path, stream))
    print("SEC-072, the run's report: " + stack.redact(output)[:900], flush=True)
    received = stack.received()
    assert ("fresh", 403) in said, "a fresh call after the delete wasn't refused: " + output
    assert ("held", 403) in said or ("held", 0) in said, "the held connection went on: " + output
    assert said["answered"] == len(received) - before, "answers and the host's own count differ: " + output
    # A call that was on its way when the person deleted the key may still arrive; the next one doesn't.
    assert len(received) - deleted <= 1, "{} calls reached the host after the delete".format(len(received) - deleted)
    assert stack.value not in output, "the task saw the value"
    print("SEC-072 ({}): the key deleted while a run called with it: refused at once in words on the held and a fresh "
          "connection, {} calls answered before, nothing after, and the run went on to its end".format(
              stack.backend, said["answered"]), flush=True)


def sec_073(stack):
    stack.add_key()
    conversation, path, stream, before = calling(stack, "The server restarts", RESTARTED)
    boxes = lambda: stack.command(["docker", "ps", "-q", "--filter", "label=tqa.conversation=" + conversation]).split()  # noqa: E731
    sandbox = boxes()
    stack.command(stack.configuration + ["stop", "--timeout", "10", "gateway"])
    stream.notice("restarting")
    stack.up()
    replay = stack.request(path + "/events?stream=1&protocol=1", after=stream.last)
    said, output = told(finished(stack, path, replay))
    print("SEC-073, the run's report: " + stack.redact(output)[:900], flush=True)
    assert ("held", 0) in said, "the held connection didn't end with the gateway: " + output
    assert ("fresh", 0) in said and "Bearer tqa_ph_" in said["fresh", 200], "no fresh answer, or an unscrubbed one: " + output
    assert ("fresh", 403) not in said, "the key was refused after the restart: " + output
    assert boxes() == sandbox, "another sandbox went on after the restart"
    assert said["answered"] == len(stack.received()) - before, "answers and the host's own count differ: " + output
    print("SEC-073 ({}): across a gateway restart the held connection ended, fresh calls were answered again, and the same "
          "sandbox completed the run; the host got each of the {} answered calls once".format(
              stack.backend, said["answered"]), flush=True)


def main():
    if os.environ.get("TQA_DOCKER_TESTS") != "1" or sys.argv[1:] not in (["docker"], ["firecracker"]):
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1, and docker or firecracker as the one argument")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-host-keys-cut-")
    directory = compose.installation(temporary)
    base = MicrovmHostKeyStack if sys.argv[1] == "firecracker" else HostKeyStack
    stack, failure = cut_of(base)(directory, env), None
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
        signal.signal(number, interrupted)
    signal.alarm(DEADLINE_SECONDS)
    try:
        stack.prepare("host-keys")
        stack.start()
        sec_072(stack)
        sec_073(stack)
    except BaseException as error:
        failure = error
        print("Host-keys cut contract failed: " + stack.redact(str(error)), flush=True)
        stack.diagnostics()
    finally:
        signal.alarm(0)
        for stream in stack.streams:
            stream.response.close()
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


if __name__ == "__main__":
    main()
