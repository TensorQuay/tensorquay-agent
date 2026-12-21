"""Whether an installation's name is another installation's (INST-U-010). An installation is its Compose project:
--name, or tqa without it. A start under a name already used replaces that installation's containers and meets its
database with another password, so the installer refuses before any question, pull, file or start, and says whose
the name is. An installation whose folder is there, running or stopped, is never offered for removal; for one whose
folder is gone, or whose database or networks are all that is left, the commands that remove it for good are said
once, its test model and sandboxes first (they belong to no project, and keep its networks). Docker's own lists are
read; a list that can't be read changes nothing (the steps after say why)."""
from pathlib import Path
import re
import shlex
import stat
import subprocess

# name, state, Compose project, its environment file, published ports, TensorQuay instance (a sandbox's), its networks,
# its Compose service
CONTAINERS_FORMAT = ('{{.Names}}\t{{.State}}\t{{.Label "com.docker.compose.project"}}\t'
                     '{{.Label "com.docker.compose.project.environment_file"}}\t{{.Ports}}\t{{.Label "tqa.instance"}}\t'
                     '{{.Networks}}\t{{.Label "com.docker.compose.service"}}')
VOLUMES_FORMAT = '{{.Name}}\t{{.Label "com.docker.compose.project"}}'
# name, Compose project, TensorQuay instance, the project's own key for the network
NETWORKS_FORMAT = ('{{.Name}}\t{{.Label "com.docker.compose.project"}}\t{{.Label "tqa.instance"}}\t'
                   '{{.Label "com.docker.compose.network"}}')
NOTHING = "Nothing was written or started."
# As the install guide says it, from the checkout of the release the installation was made with (it may be older).
UP = "docker compose --env-file {} -f deploy/compose/docker.yml up -d --no-build --wait"
RELEASE_CHECKOUT = "from the checkout of the release it was installed with"
OWN_NAME = ("Give this one a name of its own with --name, and its own --port and --network-pool (the install guide's "
            "second installation). " + NOTHING)


def listed(system, env, what, form):
    command = ["docker", "ps", "-a", "--format", form] if what == "ps" else ["docker", what, "ls", "--format", form]
    try:
        text = system.run(command, env=env, capture=True, timeout=60)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, OSError, ValueError):
        return []
    return [(line.split("\t") + [""] * 8)[:8] for line in text.splitlines() if line.strip()]


def same_file(one, other):
    """Whether two paths are one file, through links: a rerun's containers may name its folder by another path."""
    try:
        return Path(one).resolve() == Path(other).resolve()
    except (OSError, RuntimeError, ValueError):
        return one == other


def folder_state(folder):
    """"there", "gone", or "closed" when this account may not look (another administrator's closed home)."""
    # The folder's own stat, not is_dir(): from Python 3.14 is_dir() answers False where this account may not look, so
    # a closed folder would read as gone, and its installation as one to remove.
    try:
        return "there" if stat.S_ISDIR(folder.stat().st_mode) else "gone"
    except (FileNotFoundError, NotADirectoryError):
        return "gone"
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
    """Which installation the containers are: (words, its compose.env when its folder is there, removable). Removal is
    offered only when every container names a folder and every one of those folders is gone: a folder that is there,
    closed or unknown (no label: started by hand) means the containers may still be someone's."""
    state = "running" if any(row[1] == "running" for row in rows) else "stopped"
    if not all(row[3] for row in rows):
        return "its containers {} ({})".format(", ".join(row[0] for row in rows), state), None, False
    seen = {}
    for row in rows:
        seen.setdefault(row[3], folder_state(Path(row[3]).parent))
    for wanted in ("there", "closed"):
        env_file = next((env for env, found in seen.items() if found == wanted), None)
        if env_file and wanted == "there" and not Path(env_file).exists():
            # Half deleted by hand (storage/ can't go without a container): no command here, the guide's section.
            return ('the installation in {}, {}; its compose.env is gone, so remove the rest of it as "Removing an '
                    'installation" in deploy/README.md says'.format(Path(env_file).parent, state)), None, False
        if env_file:
            own = [row for row in rows if row[3] == env_file]
            port = port_of(env_file, " ".join(row[4] for row in own), read=wanted == "there")
            return "the installation in {}{}, {}".format(
                Path(env_file).parent, ", at http://localhost:" + port if port else "", state), \
                (env_file if wanted == "there" else None), False
    folders = ", ".join(str(Path(env).parent) for env in seen)
    return "the installation that was in {} ({}; that folder is gone)".format(folders, state), None, True


def commands(*lines):
    """Commands to copy, each on a line of its own, indented, with nothing after it: the sentence before ends with a
    colon, and the words go on on the next line."""
    return ":\n" + "".join("    " + line + "\n" for line in lines)


def removal(project, names, rows, networks):
    """The commands that remove an installation for good, said once: its gateway first (while it runs it can start a
    removed watcher's sandbox again), then its test model and sandboxes (no project holds them, and they keep its
    networks), then the project with its database, then its sandboxes' networks. Each is found by its labels and
    networks, never by a name made from the project's: by hand, an installation's names can be others, and another
    installation's can be the ones a pattern makes (INST-U-014)."""
    own = next((row for row in networks if row[1] == project and row[3] == "sandboxes" and row[2]), None)
    label = own[2] if own else None
    control = project + "_control"
    gateway = [row[0] for row in rows if row[2] == project and row[7] == "gateway"]
    first = [row[0] for row in rows if (row[0].startswith("tqa-fake-model") and control in row[6].split(","))
             or (label and row[5] == label)]
    sandbox_networks = [row[0] for row in networks if label and row[2] == label and row is not own]
    lines = ["docker rm -f " + " ".join(group) for group in (gateway, first) if group]
    lines.append("docker compose -p {} down --volumes".format(project))
    if sandbox_networks:
        lines.append("docker network rm " + " ".join(sandbox_networks))
    return ("If nobody needs that installation any more, these remove it for good, and the Docker volume {}_postgres "
            "goes too, whichever installation made it".format(project) + commands(*lines))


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
        said, back, _ = where(others)
        said = said.replace("the installation in", "the installation's in", 1)
        folder = Path(own_env).parent
        if len(others) == len(stack):
            this = "This unfinished installation is only its folder, {}: it can't start under that name.".format(folder)
        else:
            this = "Some of its containers are now this unfinished installation's, in {}.".format(folder)
            if back:
                this += " To bring that installation back whole, run this " + RELEASE_CHECKOUT + commands(
                    UP.format(shlex.quote(back))) + "Then this folder can go."
        return ("The name {} is now {}. {} If you don't need it, remove that folder, and install again with another "
                "--name, --port and --network-pool. Nothing was removed or started.".format(project, said, this))
    who = ("Without --name an installation is named tqa, and another installation already has it" if not name else
           "Another installation already has the name " + name)
    networks = listed(system, env, "network", NETWORKS_FORMAT)
    elsewhere = [row for row in stack if row[2] != project]
    if elsewhere:
        # Another project's gateway holds the container name: that one is in the way, not this project.
        name, _, other, env_file = elsewhere[0][:4]
        return "{}: the container {} is {}{}. {}".format(
            who, name, "of project " + other if other else "not of a Compose project",
            ", in " + str(Path(env_file).parent) if env_file else "", OWN_NAME)
    if stack:
        said, _, removable = where(stack)
        if not removable:
            return "{}: {}. A start here would replace its containers. {}".format(who, said, OWN_NAME)
        return "{}: {}. {}{}".format(who, said, removal(project, names, rows, networks), OWN_NAME)
    volumes = [row[0] for row in listed(system, env, "volume", VOLUMES_FORMAT) if row[1] == project]
    ours = [row[0] for row in networks if row[1] == project or row[0] == names["sandboxes"]]
    if volumes:
        left = "its database, the Docker volume {}, without its containers. A new installation with that name would " \
               "start on that database".format(", ".join(volumes))
    elif ours:
        left = "its Docker networks: {}".format(", ".join(ours))
    else:
        return None
    # An installation shut down with the guide's own `docker compose ... down` looks just like this, folder and data
    # still there: its way back comes first, the removal only after.
    back = ("An installation shut down with Compose's down looks like this, its folder and data still there. To bring "
            "it back with its data, run this " + RELEASE_CHECKOUT + ", with its folder in place of FOLDER"
            + commands(UP.format("FOLDER/compose.env")))
    return "{} and left {}. {}{}{}".format(who, left, back, removal(project, names, rows, networks), OWN_NAME)
