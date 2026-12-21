"""Why a start failed, read from the gateway's log and Docker (INST-U-002, INST-U-009, GW-I-513): the installer's and
deploy/microvms.sh's words when a start stops. In its own file for G-06; install.py imports every name back."""
import datetime
import json
import os
import re
import subprocess
import time

import shell


def commands_environment():
    """This shell's environment for the installer's commands, without its own TQA_ and COMPOSE_ settings: Compose
    takes a variable from the shell over --env-file, so a shell that followed the guide's steps by hand (export
    TQA_INSTALL_DIR=..., the image lines) would start another installation's files or images. TQA_IMAGE_REGISTRY stays:
    it is deploy/pull-images.sh's own setting, a mirror of the release's images."""
    return {name: value for name, value in os.environ.items()
            if not name.startswith(("TQA_", "COMPOSE_")) or name == "TQA_IMAGE_REGISTRY"}


POOL_CLASH = "the sandbox network pool overlaps an existing network or route"
# Docker's own networks, which `docker network rm` refuses.
DOCKER_OWN_NETWORKS = ("bridge", "host", "none")
NETWORK_FORMAT = ('{{.Name}}\t{{index .Labels "com.docker.compose.project"}}\t{{index .Labels "tqa.instance"}}\t'
                  '{{range .IPAM.Config}}{{.Subnet}} {{end}}')
POOL_HELP = ("A run again keeps this pool. To use another, give it in {}/gateway.toml under [sandbox.network_pool] "
             "(cidr = \"10.214.0.0/16\", prefix = 29, with one nothing uses), as the install guide's Sandbox networks "
             "says, and run again.")


def engine_time(system, elapsed):
    """The Unix time `elapsed` seconds ago by the container engine's clock, which stamps the logs, 2 s early; by this
    computer's clock when the engine can't say. Docker Desktop's clock is its VM's, which can lag after a sleep."""
    try:
        now = system.run(["docker", "info", "--format", "{{.SystemTime}}"], env=commands_environment(), capture=True,
                         timeout=60).strip()
        now = datetime.datetime.fromisoformat(re.sub(r"(\.\d{6})\d+", r"\1", now)).timestamp()
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        now = time.time()
    return int(now - elapsed) - 2


# A failed migration the gateway names (GW-I-513): SQLSTATE 53100 only, not its class (53200 is memory), and sqlx's
# record of a migration this release doesn't know.
DISK_FULL, NEWER_DATABASE = "53100", "a newer release made it"
FULL_WORDS = "the database's disk is full: free space on it, then run the installer again."


def gateway_says(system, compose, elapsed, env, extra=()):
    """Why the gateway stopped, read from its log of a start that failed `elapsed` seconds after it began:
    "\nThe gateway says: …" with the cause and its fields, else its last words ("tqa-gateway: …"); and, for a sandbox
    pool that overlaps a Docker network, that network and who made it, with the command that removes it (nothing more
    for another conflict: the gateway sees its own container's routes, never the host's). "" when the log says neither
    or can't be read.

    The cause is the pool clash when one is logged, else the first error of the last unbroken run of errors: the last
    error only names the start-up step it stopped (11 Dec 2026: a pool overlapping an empty Docker network ended
    "sandbox configure failed: backend preflight failed", and the installer said only that the container exited), and
    an error logged earlier, with other lines after it, didn't stop the start."""
    try:
        log = system.run(compose("logs", "--no-log-prefix", "--since", str(engine_time(system, elapsed)), "gateway"),
                         env=commands_environment(), capture=True, timeout=60)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return ""
    errors, last_run, last, previous = [], [], "", False
    for line in log.splitlines():
        try:
            entry = json.loads(line)
        except ValueError:
            if line.startswith("tqa-gateway: "):
                last = line[len("tqa-gateway: "):].strip()
            continue
        error = isinstance(entry, dict) and entry.get("level") == "ERROR" and isinstance(entry.get("fields"), dict)
        if error:
            last_run = (last_run if previous else []) + [dict(entry["fields"])]
            errors.append(last_run[-1])
        previous = error
    fields = next((found for found in errors if found.get("message") == POOL_CLASH), None)
    fields = dict(fields or (last_run[0] if last_run else {}))
    said = str(fields.pop("message", "")).strip()
    if said and fields:
        said += " ({})".format(", ".join("{} {}".format(name, value) for name, value in fields.items()))
    said = said or last
    if not said:
        return ""
    words = "\nThe gateway says: " + shell.redact(said, env, extra)[:500]
    if fields.get("sqlstate") == DISK_FULL:
        words += "\nThat means " + FULL_WORDS
    if fields.get("reason") == NEWER_DATABASE:
        words += ('\nA newer release made this database: start the newer release again, or restore the backup made '
                  'before the upgrade, as "To go back" under "Upgrading to a new release" in deploy/README.md says.')
    conflict = fields.get("conflict") if said.startswith(POOL_CLASH) else None
    network = docker_network(system, conflict) if conflict else None
    if network:
        name, made_by = network
        if name in DOCKER_OWN_NETWORKS:
            words += "\n{} is Docker's own network {}, which stays: the pool must be another.".format(conflict, name)
        else:
            words += "\n{} is Docker's network {}{}: if nothing needs it, docker network rm {} removes it.".format(
                conflict, name, ", made by " + made_by if made_by else "", name)
    return words


def docker_network(system, subnet):
    """The Docker network whose subnet is `subnet` and who made it ("the Compose project …", "TensorQuay for …" or
    ""), or None: none has it, or Docker can't say."""
    try:
        names = system.run(["docker", "network", "ls", "--format", "{{.Name}}"], env=commands_environment(),
                           capture=True, timeout=60).split()
        listed = system.run(["docker", "network", "inspect", "--format", NETWORK_FORMAT, *names],
                            env=commands_environment(), capture=True, timeout=60) if names else ""
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return None
    for line in listed.splitlines():
        name, project, instance, subnets = (line.split("\t") + ["", "", ""])[:4]
        if subnet in subnets.split():
            return name, ("the Compose project " + project if project else
                          "TensorQuay for " + instance if instance else "")
    return None
