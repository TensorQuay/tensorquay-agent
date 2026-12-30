"""WEB-E2E-386 to 390: going back, and Try again, on the real stack (ADR-0048), on Docker and in microVMs. The gateway speaks to its model
through strict_model.py, which refuses whatever holds one word; the scripted model behind it is fixtures/going-back.json. So the
page's story is only told to its end when the word has really left what the agent sends, and is really back afterwards."""

import json
from pathlib import Path
import tempfile

import compose
from demo_tasks import Hands

FIXTURES = Path(__file__).resolve().parent / "fixtures"
# What the stories bring about at least, by the answer's status. A story without a refusal would prove nothing.
WANTED = {400: 5, 503: 1, 403: 2, 200: 12}

_hands = None


class Provider(Hands):
    """Takes the provider away and brings it back, and says what it was asked, on the spec's request."""

    def can(self):
        return {"provider": self.provider, "asked": self.asked}

    def provider(self, wanted):
        """Every request gets this status from now on; null: it answers again."""
        status = wanted["status"]
        if status not in (None, 503, 403):
            raise ValueError("not a status of this suite: {!r}".format(status))
        script = "rm -f /tmp/status" if status is None else "echo {} > /tmp/status".format(status)
        compose.command(self.configuration + ["exec", "-T", "strict", "sh", "-c", script], self.env, timeout=30)
        return status

    def asked(self, _):
        """How many requests came until now, and what the last one held."""
        requests = said(self.configuration, self.env)
        return {"count": len(requests), "marks": requests[-1]["marks"] if requests else []}


def said(configuration, env):
    text = compose.command(configuration + ["logs", "--no-log-prefix", "--no-color", "strict"], env, capture=True).stdout
    return [json.loads(line) for line in text.splitlines() if line.startswith("{")]


def start(configuration, env):
    """Starts the driver's hands and tells the browser run where their markers are (`TQA_GOING_BACK_MARKERS`)."""
    global _hands
    markers = Path(tempfile.mkdtemp(prefix="tqa-going-back-")) / "markers"
    env["TQA_GOING_BACK_MARKERS"] = str(markers)
    _hands = Provider(markers, configuration, env).start()


def configure(directory, env):
    """The local route goes to the strict server."""
    compose.ownership(directory, env)
    models = directory / "models.toml"
    text = models.read_text()
    if text.count("http://fake-model:8080/v1") != 1:
        raise ValueError("The stack's models file has no single local address")
    compose.write(models, text.replace("http://fake-model:8080/v1", "http://strict:8080/v1"))
    compose.ownership(directory, env, "1000:1000")


def verify_overlay(env, configuration):
    """The scripted model and the server before it read only what is declared, and can't change it."""
    services = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)["services"]
    mounts = services["fake-model"].get("volumes", []) + services["strict"].get("volumes", [])
    assert sorted(mount["target"] for mount in mounts) == [
        "/scenarios/going-back.json", "/strict/buffering_proxy.py", "/strict/faulty_model.py",
        "/strict/strict_model.py"], "Unexpected mounts"
    assert all(mount["type"] == "bind" and mount.get("read_only") is True for mount in mounts), "A mount can be written to"


def record(configuration, env):
    """Keeps what the strict server was asked, while the stack is up."""
    env["TQA_GOING_BACK_REQUESTS"] = json.dumps(said(configuration, env))


def verify_result(env):
    """The provider really refused, was really away and really answered."""
    hands = _hands.finish()
    assert hands.failed is None, "the driver's hands failed: {}".format(hands.failed)
    answers = [request["answer"] for request in json.loads(env["TQA_GOING_BACK_REQUESTS"])]
    found = {status: answers.count(status) for status in WANTED}
    assert all(found[status] >= least for status, least in WANTED.items()), "The provider answered {}, expected at least {}".format(found, WANTED)
    print("Going back: the provider refused {} requests for a word in them, was away for {}, refused the key {} times and "
          "answered {}".format(*(found[status] for status in (400, 503, 403, 200))), flush=True)
