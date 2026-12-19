"""Whether an installation's name is another installation's (INST-U-010). An installation is its Compose project:
--name, or tqa without it. A start under a name already used replaces that installation's containers and meets its
database with another password, so the installer refuses before any question, pull, file or start, and says whose
the name is. An installation whose folder is there, running or stopped, is never offered for removal; for one whose
folder is gone, or whose database or networks are all that is left, the commands that remove it for good are said
once, its test model and sandboxes first (they belong to no project, and keep its networks). Docker's own lists are
read; a list that can't be read changes nothing (the steps after say why)."""
from pathlib import Path
import re
import subprocess

# name, state, Compose project, its environment file, published ports, TensorQuay instance (a sandbox's)
CONTAINERS_FORMAT = ('{{.Names}}\t{{.State}}\t{{.Label "com.docker.compose.project"}}\t'
                     '{{.Label "com.docker.compose.project.environment_file"}}\t{{.Ports}}\t{{.Label "tqa.instance"}}')
VOLUMES_FORMAT = '{{.Name}}\t{{.Label "com.docker.compose.project"}}'
NETWORKS_FORMAT = '{{.Name}}\t{{.Label "com.docker.compose.project"}}\t{{.Label "tqa.instance"}}'
NOTHING = "Nothing was written or started."
OWN_NAME = ("Give this one a name of its own with --name, and its own --port and --network-pool (the install guide's "
            "second installation). " + NOTHING)


def listed(system, env, what, form):
    command = ["docker", "ps", "-a", "--format", form] if what == "ps" else ["docker", what, "ls", "--format", form]
    try:
        text = system.run(command, env=env, capture=True, timeout=60)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return []
    return [(line.split("\t") + [""] * 6)[:6] for line in text.splitlines() if line.strip()]


def same_file(one, other):
    """Whether two paths are one file, through links: a rerun's containers may name its folder by another path."""
    try:
        return Path(one).resolve() == Path(other).resolve()
    except (OSError, RuntimeError, ValueError):
        return one == other


def folder_state(folder):
    """"there", "gone", or "closed" when this account may not look (another administrator's closed home)."""
    try:
        return "there" if folder.is_dir() else "gone"
    except OSError:
        return "closed"


def port_of(env_file, ports, read):
    found = None
    if read:
        try:
            found = re.search(r"^TQA_HTTP_PORT=(\d+)$", Path(env_file).read_text(), re.M)
        except (OSError, ValueError):
            found = None
    found = found or re.search(r":(\d+)->8080/tcp", ports)
    return found[1] if found else None


def where(rows):
    """Which installation the containers are, and whether its folder is there (only then is it kept as it is)."""
    state = "running" if any(row[1] == "running" for row in rows) else "stopped"
    env_file = next((row[3] for row in rows if row[3]), "")
    if not env_file:
        return "its containers {} ({})".format(", ".join(row[0] for row in rows), state), False
    folder = Path(env_file).parent
    seen = folder_state(folder)
    if seen == "gone":
        return "the installation that was in {} ({}; that folder is gone)".format(folder, state), False
    port = port_of(env_file, " ".join(row[4] for row in rows), read=seen == "there")
    return "the installation in {}{}, {}".format(folder, ", at http://localhost:" + port if port else "", state), True


def removal(project, names, rows, networks):
    """The commands that remove an installation for good, said once: its test model and sandboxes first (no project
    holds them, and they keep its networks), then the project with its database, then its sandboxes' networks."""
    first = [row[0] for row in rows if row[0] == names["model"] or row[5] == names["sandboxes"]]
    sandbox_networks = [row[0] for row in networks if row[2] == names["sandboxes"] and row[0] != names["sandboxes"]]
    lines = ["docker rm -f " + " ".join(first)] if first else []
    lines.append("docker compose -p {} down --volumes".format(project))
    if sandbox_networks:
        lines.append("docker network rm " + " ".join(sandbox_networks))
    return ("If nobody needs that installation any more, these remove it for good, its database included: "
            + "; ".join(lines) + ".")


def refusal(system, env, name, own_env=None):
    """The words that refuse this name, or None when it is free. `name` is --name or None; `own_env` is a rerun's own
    compose.env, whose containers are its own."""
    project = name or "tqa"
    suffix = "-" + name if name else ""
    names = {"gateway": "tqa-gateway" + suffix, "model": "tqa-fake-model" + suffix,
             "sandboxes": "tqa-sandboxes" + suffix}
    rows = listed(system, env, "ps", CONTAINERS_FORMAT)
    stack = [row for row in rows if row[2] == project or row[0] == names["gateway"]]
    if own_env is not None:
        # A rerun refuses when any of the project's containers is another folder's (the second start of 19 Dec 2026
        # left the first one's web container); a volume or networks without containers may be its own failed start's.
        others = [row for row in stack if not (row[3] and same_file(row[3], own_env))]
        if not others:
            return None
        said, _ = where(others)
        return ("The name {} is now {}. This unfinished installation is only its folder, {}: it can't start under "
                "that name. If you don't need it, remove that folder, and install again with another --name, --port "
                "and --network-pool. Nothing was removed or started.".format(
                    project, said.replace("the installation in", "the installation's in", 1), Path(own_env).parent))
    who = ("Without --name an installation is named tqa, and another installation already has it" if not name else
           "Another installation already has the name " + name)
    networks = listed(system, env, "network", NETWORKS_FORMAT)
    if stack:
        said, kept = where(stack)
        if kept:
            return "{}: {}. A start here would replace its containers. {}".format(who, said, OWN_NAME)
        return "{}: {}. {} {}".format(who, said, removal(project, names, rows, networks), OWN_NAME)
    volumes = [row[0] for row in listed(system, env, "volume", VOLUMES_FORMAT) if row[1] == project]
    ours = [row[0] for row in networks if row[1] == project or row[0] == names["sandboxes"]]
    if volumes:
        left = "its database, the Docker volume {}, though its containers are gone. A new installation with that " \
               "name would start on that database".format(", ".join(volumes))
    elif ours:
        left = "its Docker networks: {}".format(", ".join(ours))
    else:
        return None
    return "{} and left {}. {} {}".format(who, left, removal(project, names, rows, networks), OWN_NAME)
