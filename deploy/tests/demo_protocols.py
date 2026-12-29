"""WEB-E2E-340 to 342: a task whose model has bad moments, or is changed, over each of the three protocols, on the real
stack. The gateway speaks to every model through faulty_model.py, which breaks, slows and refuses answers by the words of
the person's message; the scripted model behind it is fixtures/protocols.json. What each model was sent is judged here,
from the lines faulty_model.py prints."""

import json
from pathlib import Path

import compose
from faulty_model import FAULTS

FIXTURES = Path(__file__).resolve().parent / "fixtures"
PROTOCOLS = {"chat": "openai_chat", "messages": "anthropic_messages", "responses": "openai_responses"}
PATHS = {"chat": "v1/chat/completions", "messages": "v1/messages", "responses": "v1/responses"}
# Three models for each story. The page calls them "Bad Chat", "Pair Messages" and so on.
STORIES = ("bad", "pair", "engine")
# The windows of the engine's three models differ, so that each step is fitted to the model it goes to.
WINDOWS = {"chat": 32_000, "messages": 64_000, "responses": 128_000}
ENGINE = "switcher"
# The order in which WEB-E2E-341 changes the model: each protocol follows each of the others once.
CHAIN = ("chat", "messages", "responses", "chat", "responses", "messages", "chat")
# Its first messages carry a picture each, so every protocol has one; a model sees a picture in its message's own run, and
# later runs have its path (crates/tqa-core/src/runner/model/images.rs).
PICTURES = 3


def routes_toml():
    routes = ""
    for story in STORIES:
        for name, protocol in PROTOCOLS.items():
            routes += ("\n[[routes]]\nname='{0}-{1}'\ndisplay_name='{2} {3}'\nprotocol='{4}'\n"
                       "base_url='http://faults:8080/{0}-{1}/v1'\nmodel='fixture'\nauth={{kind='bearer'}}\n"
                       "key_ref='secrets/local'\ncontext_window={5}\nmax_output=4096\nvision=true\n"
                       ).format(story, name, story.capitalize(), name.capitalize(), protocol,
                                WINDOWS[name] if story == "engine" else 64_000)
            if (story, name) == ("pair", "messages"):
                # With a budget for thinking, a model gets its own thoughts of a turn back (LLM-U-057).
                routes += ("reasoning={field='effort',allowed=['low','medium'],default='low',"
                           "budget_tokens={low=1024,medium=2048}}\n")
            if (story, name) == ("engine", "chat"):
                routes += "fallbacks=['engine-messages','engine-responses']\n"
    return routes


def configure(directory, env):
    """The nine models, and the engine that changes the model at every step (plain http: only the file may allow it)."""
    compose.ownership(directory, env)
    models, gateway = directory / "models.toml", directory / "gateway.toml"
    compose.write(models, models.read_text() + routes_toml())
    compose.write(gateway, gateway.read_text() + (
        "\n[[decision_engines]]\nname = \"{0}\"\ndisplay_name = \"Test engine that changes the model\"\n"
        "url = \"http://faults:8080/engines/{0}\"\ninsecure_http = true\n").format(ENGINE))
    compose.ownership(directory, env, "1000:1000")


def verify_overlay(env, configuration):
    """The scripted model and the server before it read only what is declared, and can't change it."""
    services = json.loads(compose.command(configuration + ["config", "--format", "json"], env, capture=True).stdout)["services"]
    mounts = services["fake-model"].get("volumes", []) + services["faults"].get("volumes", [])
    assert sorted(mount["target"] for mount in mounts) == [
        "/faults/buffering_proxy.py", "/faults/faulty_model.py", "/scenarios/protocols.json"], "Unexpected mounts"
    assert all(mount["type"] == "bind" and mount.get("read_only") is True for mount in mounts), "A mount can be written to"


def record(configuration, env):
    """Keeps what the models were sent, while the stack is up."""
    env["TQA_PROTOCOLS_REQUESTS"] = compose.command(configuration + ["logs", "--no-log-prefix", "--no-color", "faults"],
                                                    env, capture=True).stdout


def bad_moments(requests):
    """What was wrong with the requests of WEB-E2E-340, if anything."""
    for name in PROTOCOLS:
        mine = [request for request in requests if request["model"] == "bad-" + name]
        for phrase, faults in FAULTS.items():
            asked = [request for request in mine if request["phrase"] == phrase]
            # A run that lost its line asks once more; one that wants a command asks again with its result.
            answered = 0 if len(faults) > 1 or faults == ["slow"] else 1
            wanted = faults + [None] * (answered + ("command" in phrase))
            if [request["fault"] for request in asked] != wanted:
                yield "{}, {!r}: asked {}, expected {}".format(name, phrase, [request["fault"] for request in asked], wanted)
            if faults == [503] and len(asked) > 1 and asked[1]["at"] - asked[0]["at"] < 2:
                yield "{}: asked again after {:.1f} s, told to wait 2 s".format(name, asked[1]["at"] - asked[0]["at"])


def in_order(requests, story, protocols):
    """What was wrong with a story whose steps went over `protocols` in turn, if anything."""
    mine = [request for request in requests if request["model"].startswith(story + "-")]
    went = [request["model"].split("-", 1)[1] for request in mine]
    if went != list(protocols):
        yield "{}: the steps went over {}, expected {}".format(story, went, list(protocols))
        return
    for number, (request, name) in enumerate(zip(mine, protocols), 1):
        where = "{}, step {} over {}".format(story, number, name)
        if request["path"] != PATHS[name]:
            yield "{}: sent to {}".format(where, request["path"])
        if len(set(request["calls"])) != len(request["calls"]) or sorted(request["calls"]) != sorted(request["results"]):
            yield "{}: calls {} and results {} don't pair".format(where, request["calls"], request["results"])


def judge(requests):
    yield from bad_moments(requests)
    # Two steps for each message of WEB-E2E-341: a command, then words.
    steps = [name for name in CHAIN for _ in range(2)]
    yield from in_order(requests, "pair", steps)
    for number, request in enumerate([request for request in requests if request["model"].startswith("pair-")], 1):
        pictures = int(number <= 2 * PICTURES)
        if request["images"] != pictures:
            yield "pair, step {}: {} pictures, expected {}".format(number, request["images"], pictures)
        if len(request["calls"]) != number // 2:
            yield "pair, step {}: {} earlier calls, expected {}".format(number, len(request["calls"]), number // 2)
        # Thought N belongs to message N: another protocol's thinking is left out.
        foreign = [thought for thought in request["thoughts"]
                   if thought > len(CHAIN) or CHAIN[thought - 1] != request["model"].split("-", 1)[1]]
        if foreign:
            yield "pair, step {}: thoughts {} of another protocol were sent".format(number, foreign)
        if request["model"] == "pair-messages" and number % 2 == 0 and number // 2 not in request["thoughts"]:
            yield "pair, step {}: its own thought of this turn is missing".format(number)
    yield from in_order(requests, "engine", tuple(PROTOCOLS))


def verify_result(env):
    """Each bad moment was met by as many tries as the page said, and each model got the whole task in its own words."""
    requests = [json.loads(line) for line in env["TQA_PROTOCOLS_REQUESTS"].splitlines() if line.startswith("{")]
    wrong = list(judge(requests))
    assert not wrong, "The models were not sent what they should have been: " + "; ".join(wrong)
    print("Protocols: a line that broke, a slow, an overloaded and an absent server over each of three protocols; a model "
          "changed over all six pairs of them with a picture and commands in the task; and an engine that changed it at "
          "every step ({} requests)".format(len(requests)), flush=True)
