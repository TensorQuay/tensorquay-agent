"""WEB-E2E-267 live: a desktop held longer than its person's sign-in lasts (ADR-0039 section 6, amended 25 Dec 2026;
GW-I-607 and GW-I-608 on the real stack), the `held` case of `egress.desktop_live`, whose stack has `session_ttl` 120 s.

A run opens the fixture form in the desktop's browser; the person takes over and types in its Name field until well past
the end of the sign-in they began with (`web/e2e/screen-stack.spec.ts`, phase `held`), sends a message that waits, hands
back, takes over again and signs out in another tab. The driver reads the field for the spec, as for `bridge`.
"""

from . import desktop_bridge
from .desktop_live import EMAIL

CHECKED = ["control", "held-past-the-end", "message-went-after", "says-why", "back-with-the-text"]


def signed_in(stack):
    """The driver's own sign-in lasts no longer than the person's: a fresh one before each stretch of its requests."""
    stack.request("/api/v1/auth/login", {"email": EMAIL, "password": stack.env["TQA_STACK_PASSWORD"]})


def held(stack, directory):
    """WEB-E2E-267 live: the form opened by a run, then the browser's phase; the message sent while holding ran the form
    once more, after the hand-back."""
    signed_in(stack)
    task = stack.task("Desktop held past the sign-in's end")["id"]
    stack.run(task, "form")
    found = desktop_bridge.phase(stack, task, directory / "held.json", directory / "held-cue", 1280, "back", "held")
    assert found.get("checked") == CHECKED, found
    signed_in(stack)
    ended = stack.ended(task)
    assert len(ended) == 2, "the message that waited ran once: {}".format(len(ended))
    assert stack.order == ["form"], stack.order
    stack.order.pop(0)
    print("WEB-E2E-267 live: held past the sign-in's end, every key in the field; signed out elsewhere, the page said "
          "why", flush=True)
