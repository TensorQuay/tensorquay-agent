"""How far the gateway's database migrations are, read from its log while the stack starts (INST-U-012): they can take
minutes on a busy disk or a large installation, and nothing listens before they end (GW-I-504 to GW-I-509)."""
import json
import subprocess

# The gateway's line for each count it saw move (db.rs, `watch`).
DONE_SO_FAR = "database migrations done so far"


def database_progress(system, logs, env):
    """The gateway's last (done, total) in the log `logs` (the command that prints it) gives; None when the log has
    none or can't be read."""
    try:
        log = system.run(logs, env=env, capture=True, timeout=30)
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
