"""WEB-E2E-204 live: the Screen panel keeps a Take over through a desktop screen that stops answering (ADR-0039 section 6,
amended 19 Dec 2026; GW-I-502 on the real stack), the `bridge` case of `egress.desktop_live`, on its live desktop stack.

A run opens the fixture form in the desktop's browser; the person takes over and types in its Name field
(`web/e2e/screen-stack.spec.ts`, phase `bridge`). The spec then asks, through a cue file, for the desktop's bridge to
be cut: the driver ends x11vnc inside the sandbox, which ends every VNC connection while the sandbox keeps running, and
the runtime redials once desktop-init's loop has started x11vnc again. The spec types during the wait and sends a
message; once the picture is back it asks the driver for the field's value, read through the browser's debugging port,
which must hold only what was typed before the cut. At 1280 px, then at 390 px. Once more with x11vnc kept away past
the gateway's 60 s: the Take over ends as `bridge_lost`. Each phase's waiting message starts a run of the form again,
which opens a fresh form for the next phase.
"""

import json
import subprocess
import time

from .desktop_live import BROWSER_TIMEOUT_SECONDS, EMAIL, OUTPUT_TAIL_CHARACTERS
from .stack import ROOT

# The field's value in the runtime's browser, through its debugging port: the page target's `Name` input, never a
# cookie or anything else of the page.
BROWSER_FIELD = r"""
const fs = require('fs');
let port, path;
try { [port, path] = fs.readFileSync('/run/tqa-browser/profile/DevToolsActivePort', 'utf8').split('\n'); }
catch { console.log(JSON.stringify({error: 'no browser'})); process.exit(0); }
const ws = new WebSocket(`ws://127.0.0.1:${port}${path}`);
const fail = error => { console.log(JSON.stringify({error})); process.exit(0); };
ws.onerror = event => fail('websocket: ' + (event.message || event.type));
setTimeout(() => fail('timeout'), 20000);
let next = 1;
const ask = (method, params, sessionId) => ws.send(JSON.stringify({id: next++, method, params, sessionId}));
ws.onopen = () => ask('Target.getTargets', {});
ws.onmessage = event => {
  const message = JSON.parse(event.data);
  if (message.error) fail(message.error.message);
  if (message.id === 1) {
    const page = (message.result.targetInfos || []).find(target => target.type === 'page'
      && target.url.endsWith('/form.html'));
    if (!page) fail('no form page');
    ask('Target.attachToTarget', {targetId: page.targetId, flatten: true});
  } else if (message.id === 2) {
    ask('Runtime.evaluate', {expression: "document.querySelector('input[aria-label=Name]').value",
                             returnByValue: true}, message.result.sessionId);
  } else if (message.id === 3) {
    console.log(JSON.stringify({value: message.result.result.value}));
    process.exit(0);
  }
};
"""

# The cut: x11vnc ended once (desktop-init's loop starts it again within a second or two), or ended again and again
# for longer than the gateway's 60 s wait, so no bridge can come back within it.
# KILL, as a crash ends it: a second TERM during its own clean-up can leave x11vnc hung, alive but silent.
CUT_ONCE = "pkill -KILL -x x11vnc"
CUT_AWAY = "end=$(($(date +%s)+75)); while [ $(date +%s) -lt $end ]; do pkill -KILL -x x11vnc; sleep 0.3; done"


def field(stack, task):
    """The form's Name field, as the desktop's browser holds it."""
    found = json.loads(stack.in_sandbox(task, ["node", "-e", BROWSER_FIELD]) or "{}")
    assert "value" in found, "the form's field wasn't read: {}".format(found)
    return found["value"]


def phase(stack, task, result, cue, width, away, name="bridge"):
    """Runs the spec's phase `name` in the background and answers its cues: `typed` (the field, once what was typed
    before the cut has reached it), `cut` (the cut, done before the answer)
    and `read` or `read-again` (the field's value then). Returns what the phase wrote."""
    env = dict(stack.env, TQA_STACK_URL=stack.origin, TQA_STACK_SUITE="screen", TQA_SCREEN_PHASE=name,
               TQA_STACK_RESULT=str(result), TQA_SCREEN_EMAIL=EMAIL, TQA_SCREEN_TASK=task, TQA_SCREEN_CUE=str(cue),
               TQA_SCREEN_WIDTH=str(width), TQA_SCREEN_AWAY=away)
    answer = cue.with_name(cue.name + ".done")
    for stale in (cue, answer):
        stale.unlink(missing_ok=True)
    args = ["corepack", "pnpm", "exec", "playwright", "test", "--config", "playwright.stack.config.ts"]
    browser = subprocess.Popen(args, env=env, cwd=ROOT / "web", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True)
    answered = set()
    deadline = time.monotonic() + BROWSER_TIMEOUT_SECONDS
    while browser.poll() is None and time.monotonic() < deadline:
        word = cue.read_text().strip() if cue.exists() else ""
        if word and word not in answered:
            answered.add(word)
            if word == "typed":
                # x11vnc works through the keys a moment after they come: cut before that, it takes them with it.
                until = time.monotonic() + 15
                while field(stack, task) != "before" and time.monotonic() < until:
                    time.sleep(0.2)
                answer.write_text("typed\n" + field(stack, task))
            elif word == "cut":
                stack.in_sandbox(task, ["sh", "-c", CUT_AWAY if away == "gone" else CUT_ONCE],
                                 detach=away == "gone")
                answer.write_text("cut\n")
            elif word in ("read", "read-again"):
                answer.write_text(word + "\n" + field(stack, task))
            else:
                raise AssertionError("the spec asked for an unknown cue: {}".format(word))
        time.sleep(0.2)
    if browser.poll() is None:
        browser.kill()
    output = browser.communicate()[0]
    print(stack.redact(output)[-OUTPUT_TAIL_CHARACTERS:], flush=True)
    assert browser.returncode == 0, "the browser's {} phase at {} px ({}) failed".format(name, width, away)
    return json.loads(result.read_text())


def bridge(stack, directory):
    """WEB-E2E-204 live: the form opened by a run; three Take overs, each cut under the person: back within the wait
    at 1280 and at 390 px, then kept away past it. Each phase's message waits for the hand-back (or the Take over's
    end), then runs the form again."""
    task = stack.task("Desktop screen that stops answering")["id"]
    stack.run(task, "form")
    for width, away in ((1280, "back"), (390, "back"), (1280, "gone")):
        before = len(stack.ended(task))
        found = phase(stack, task, directory / "bridge-{}-{}.json".format(width, away),
                      directory / "bridge-cue", width, away)
        expected = ["control", "cut", "reconnecting", "message-waits"]
        expected += (["back", "field-kept", "types-again", "no-line", "handed-back"] if away == "back"
                     else ["bridge-lost-line", "take-over-again"])
        assert found.get("checked") == expected, found
        # The message sent during the wait runs once the Take over has ended, as the scripted form run.
        assert stack.order and stack.order[0] == "form", stack.order
        stack.order.pop(0)
        stack.awaited(task, before)
        print("WEB-E2E-204 live: at {} px the screen {}".format(
            width, "came back with control kept" if away == "back" else "stayed away: the Take over ended"),
            flush=True)
