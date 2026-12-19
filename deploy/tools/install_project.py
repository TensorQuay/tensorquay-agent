"""Whether an installation's name is another installation's (INST-U-010). An installation is its Compose project:
--name, or tqa without it. A start under a name already used replaces that installation's containers and meets its
database with another password, so the installer refuses before any question, pull, file or start, and says whose
the name is. Docker's own lists are read; a list that can't be read changes nothing (the steps after say why)."""
import re
import subprocess
from pathlib import Path

CONTAINERS_FORMAT = ('{{.Names}}\t{{.State}}\t{{.Label "com.docker.compose.project"}}\t'
                     '{{.Label "com.docker.compose.project.environment_file"}}\t{{.Ports}}')
VOLUMES_FORMAT = '{{.Name}}\t{{.Label "com.docker.compose.project"}}'
NETWORKS_FORMAT = '{{.Name}}\t{{.Label "com.docker.compose.project"}}'
NOTHING = "Nothing was written or started."
OWN_NAME = ("Give this one a name of its own with --name, and its own --port and --network-pool (the install guide's "
            "second installation). " + NOTHING)


def listed(system, env, what, form):
    try:
        text = system.run(["docker", what, "ls", "--format", form] if what != "ps" else
                          ["docker", "ps", "-a", "--format", form], env=env, capture=True, timeout=60)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return None
    return [(line.split("\t") + [""] * 5)[:5] for line in text.splitlines() if line.strip()]


def port_of(env_file, ports):
    try:
        found = re.search(r"^TQA_HTTP_PORT=(\d+)$", Path(env_file).read_text(), re.M)
    except (OSError, ValueError):
        found = None
    found = found or re.search(r":(\d+)->8080/tcp", ports)
    return found[1] if found else None


def refusal(system, env, name, own_env=None):
    """The words that refuse this name, or None when it is free. `name` is --name or None; `own_env` is a rerun's own
    compose.env, whose containers, volume and networks are its own."""
    project = name or "tqa"
    gateway = "tqa-gateway-" + name if name else "tqa-gateway"
    sandboxes = "tqa-sandboxes-" + name if name else "tqa-sandboxes"
    who = ("Without --name an installation is named tqa, and another installation already has it" if not name else
           "Another installation already has the name " + name)
    rows = listed(system, env, "ps", CONTAINERS_FORMAT) or []
    ours = [row for row in rows if row[2] == project or row[0] == gateway]
    if own_env is not None and any(row[3] == str(own_env) for row in ours):
        return None
    if ours:
        running = "running" if any(row[1] == "running" for row in ours) else "stopped"
        env_file = next((row[3] for row in ours if row[3]), "")
        if not env_file:
            where = "its containers {} ({})".format(", ".join(row[0] for row in ours), running)
        elif not Path(env_file).parent.is_dir():
            where = "the installation that was in {} ({}; that folder is gone)".format(Path(env_file).parent, running)
        else:
            port = port_of(env_file, " ".join(row[4] for row in ours))
            where = "the installation in {}{}, {}".format(
                Path(env_file).parent, ", at http://localhost:" + port if port else "", running)
        return "{}: {}. A start here would replace its containers. {}".format(who, where, OWN_NAME)
    if own_env is not None:
        # A rerun's own failed start leaves the volume and networks; whose they are can't be told without containers.
        return None
    volumes = [row[0] for row in listed(system, env, "volume", VOLUMES_FORMAT) or [] if row[1] == project]
    if volumes:
        return ("{} and left its database here, the Docker volume {}, though its containers are gone. A new "
                "installation with that name would start on that database. Remove the volume (docker volume rm {}) "
                "only if nobody needs that installation's data. {}".format(
                    who, ", ".join(volumes), " ".join(volumes), OWN_NAME))
    networks = [row[0] for row in listed(system, env, "network", NETWORKS_FORMAT) or []
                if row[1] == project or row[0] == sandboxes]
    if networks:
        return ("{} and left its Docker networks here: {}. Remove them (docker network rm {}) if nothing uses them. "
                "{}".format(who, ", ".join(networks), " ".join(networks), OWN_NAME))
    return None
