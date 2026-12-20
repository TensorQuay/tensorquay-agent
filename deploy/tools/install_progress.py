"""How far the gateway's database migrations are, read from its log while the stack starts (INST-U-012): they can take
minutes on a busy disk or a large installation, and nothing listens before they end (GW-I-504 to GW-I-509)."""
import json
import subprocess
import time

import shell

# The gateway's line for each count it saw move (db.rs, `watch`).
DONE_SO_FAR = "database migrations done so far"


def database_progress(system, logs, env):
    """The gateway's last (done, total) in the log `logs` (the command that prints it) gives; None when the log has
    none or can't be read."""
    try:
        # Short: the read runs inside the start's wait, and a missed look is made up by the next one.
        log = system.run(logs, env=env, capture=True, timeout=5)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return None
    count = None
    for line in log.splitlines():
        try:
            fields = json.loads(line).get("fields", {})
        except (ValueError, AttributeError):
            continue
        if isinstance(fields, dict) and fields.get("message") == DONE_SO_FAR:
            if isinstance(fields.get("done"), int) and isinstance(fields.get("total"), int):
                count = (fields["done"], fields["total"])
    return count


def run_watching(repository, args, *, env=None, timeout=None, watch, every=5):
    """Runs `args` from `repository` as HostSystem.run does, calling `watch()` every `every` seconds while it runs. Any
    exception, the watch's own included (a closed terminal), kills the command and passes on at once, without waiting
    for the command's children, as subprocess.run does; past `timeout` the command is killed and named."""
    bound = timeout or 120
    deadline = time.monotonic() + bound
    try:
        process = subprocess.Popen(args, cwd=repository, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   text=True)
    except OSError as error:
        raise shell.CommandFailed(args, -1, str(error)) from None
    with process:
        try:
            while True:
                try:
                    out, err = process.communicate(timeout=max(0.1, min(every, deadline - time.monotonic())))
                    break
                except subprocess.TimeoutExpired:
                    if time.monotonic() >= deadline:
                        raise shell.CommandFailed(args, -1, "timed out after {} s".format(bound)) from None
                    watch()
        except BaseException:
            # wait, not communicate: the command's own children (docker's compose plugin) can hold the pipes long
            # after it is killed. subprocess.run does the same.
            process.kill()
            process.wait()
            raise
    if process.returncode != 0:
        raise shell.CommandFailed(args, process.returncode, err)
    return out


# PostgreSQL's own words for a full disk, in its log (never printed: they name the database's files).
NO_SPACE = "No space left on device"


def postgres_full(system, compose, since, env):
    """Whether a failed start's PostgreSQL stopped on a full disk: its container isn't running and its log since
    `since` says so (INST-U-013). Then the gateway never started and logged nothing. False when either can't be read."""
    try:
        states = system.run(compose("ps", "--all", "--format", "{{.Service}}\t{{.State}}"), env=env, capture=True,
                            timeout=30)
        if any(line.split("\t")[:2] == ["postgres", "running"] for line in states.splitlines()):
            return False
        log = system.run(compose("logs", "--no-log-prefix", "--since", since, "postgres"), env=env, capture=True,
                         timeout=30)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return False
    return NO_SPACE in log
