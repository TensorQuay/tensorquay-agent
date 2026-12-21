"""Start just the application pair and verify identity and readiness under one deadline."""
import re
from shell import Refused, StepFailed


class FailedStart(StepFailed):
    """An observed failure, distinct from losing contact with the engine during a start."""


def timeout(text):
    if not re.fullmatch("[0-9]{1,9}", text) or int(text) < 900:
        raise Refused("Use --start-timeout with a whole number of seconds, at least 900.")
    return int(text)


def revision(value, minimum):
    value = "1" if value is None else value
    if not re.fullmatch("[1-9][0-9]{0,4}", value) or not minimum <= int(value) <= 65535:
        raise StepFailed("The runtime revision is incompatible. Check the release's runtime image.")
    return int(value)


def start(system, compose, folder, ids, minimum, port, seconds, previous, target, interactive, on_ready,
          *, existing=False):
    project = compose[compose.index("-p") + 1]
    began = system.now()
    deadline = began + seconds
    report = began + 15
    process = None if existing else system.launch(compose + ["up", "-d", "--no-build", "--no-deps",
                                                              "--wait", "--wait-timeout", str(seconds),
                                                              "web", "gateway"])
    seen = alive = lost = False
    states = {}
    try:
        while True:
            now = system.now()
            if now >= report:
                print(f"{previous} to {target}: {int(now - began)}s / {int(deadline - began)}s.",
                      "The gateway may be migrating.", *[f"{k}: {v}" for k, v in states.items()])
                report += 15
            if now >= deadline:
                if lost:
                    raise StepFailed("Could not inspect the services at the start deadline.")
                if not (interactive and alive and system.ask(f"Wait another {seconds} seconds?")):
                    raise FailedStart("The services did not become ready within the time limit.")
                deadline = system.now() + seconds
                continue
            status = 0 if existing else process.poll()
            ready = system.ready(port, min(5, deadline - now))
            if ready and not seen:
                seen = True
                on_ready()
            if system.now() >= deadline:
                continue
            try:
                services = system.services(project, min(10, deadline - system.now()))
                lost = False
            except (Refused, StepFailed):
                # During replacement, old and new containers can briefly share a label or vanish
                # between list and inspect. Keep probing readiness, then require a stable final inspection.
                if status is not None:
                    raise
                services, lost = {}, True
            pair = {name: services.get(name, {}) for name in ("gateway", "web")}
            states = {name: item.get("State", {}).get("Health", {}).get("Status", "waiting")
                      for name, item in pair.items()}
            alive = pair["gateway"].get("State", {}).get("Running", False)
            if status is not None:
                if not all(item.get("State", {}).get("Running") for item in pair.values()):
                    raise FailedStart("A service exited or is missing. Check the gateway and web services.")
                if any(item["Image"] != ids[name] for name, item in pair.items()):
                    raise FailedStart("The running images do not match the release. Check the Compose settings.")
                if ready and all(s == "healthy" for s in states.values()):
                    remaining = deadline - system.now()
                    if remaining <= 0:
                        continue
                    image, label = system.runtime(folder, min(10, remaining))
                    revision(label, minimum)
                    if image != ids["runtime"]:
                        raise StepFailed("The runtime image changed. Check gateway.toml.")
                    if system.now() < deadline:
                        return
                if status and "unhealthy" not in states.values() and "starting" not in states.values():
                    raise FailedStart("Compose could not start the application.")
            delay = min(2, report - system.now(), deadline - system.now())
            if delay > 0:
                system.sleep(delay)
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
