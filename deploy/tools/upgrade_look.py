"""Match one live Compose installation to its folder and the two release trees."""
import json
from pathlib import Path
import re

import install
from shell import Refused, StepFailed

LABEL = "com.docker.compose."
FILE = "deploy/compose/docker.yml"
VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"


def require(condition, message):
    if not condition:
        raise Refused(message)


def same_path(value, expected):
    path = Path(value or "")
    try:
        return path.is_absolute() and path.resolve() == expected.resolve()
    except (OSError, RuntimeError):
        return False


def compose_files(labels, service):
    """The Compose files a container was started with. The installer's first start adds first-start.yml, and its second
    `up`, without that file, leaves web as it is because nothing of web's differs: there it is no file of a person's."""
    files = set(labels.get(LABEL + "project.config_files", "").split(","))
    if service == "web":
        files -= {str(Path(file).with_name("first-start.yml")) for file in files if Path(file).name == "docker.yml"}
    return files


def one_file(files):
    """The gateway's and web's Compose file, if it is the only one. The database may still name the same file in the
    folder of an earlier checkout: an upgrade from a new one re-creates the gateway and web, and leaves it running."""
    found = set().union(*(names for service, names in files.items() if service != "postgres"))
    def release_file(names):
        return len(names) == 1 and all(Path(name).is_absolute() and name.endswith("/" + FILE) for name in names)
    if not (release_file(found) and release_file(files["postgres"])):
        found |= files["postgres"]
    require(len(found) == 1 and Path(next(iter(found))).is_absolute(),
            "This script upgrades an installation with one Compose file. For yours follow deploy/README.md, "
            "Upgrading to a new release, with all its -f files in every command.")
    return found.pop()


def config(system, folder):
    env = {}
    for line in system.read(folder / "compose.env").splitlines():
        name, _, value = line.partition("=")
        if name in ("TQA_INSTALL_DIR", "COMPOSE_PROJECT_NAME", "TQA_GATEWAY_IMAGE", "TQA_WEB_IMAGE", "TQA_HTTP_PORT"):
            require(name not in env, f"Keep exactly one {name} in compose.env.")
            env[name] = re.split(r"[ \t]+#", value, 1)[0].strip() if name.endswith("_IMAGE") else value
    require(same_path(env.get("TQA_INSTALL_DIR"), folder), "Check TQA_INSTALL_DIR in compose.env and --install-dir.")
    text = system.read(folder / "gateway.toml")
    require(not re.search(r"(?m)^\s*\[\s*firecracker\b", text), "For microVMs follow deploy/firecracker/README.md.")
    require(not re.search(r"(?m)^[^#\n]*\bbuiltin_images\b", text),
            "For runtime.builtin_images see deploy/README.md, Two or more installations on one host.")
    runtime = re.findall(r"(?ms)^\s*\[runtime\][^\n]*\n(.*?)(?=^\s*\[|\Z)", text)
    images = re.findall(r'''(?m)^\s*image\s*=\s*["']([^"']+)["']''', runtime[0]) if len(runtime) == 1 else []
    require(len(images) == 1, "Check the [runtime] image in gateway.toml.")
    for image in (images[0], env.get("TQA_GATEWAY_IMAGE", ""), env.get("TQA_WEB_IMAGE", "")):
        require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._/@:-]*", image), "Check the image lines in compose.env and gateway.toml.")
        require(not image.endswith(":local"), "For local builds see deploy/README.md, Pull or build the images.")
    return env, text, images[0]


def stack(system, folder, project):
    ids = system.run("docker", "ps", "-q", "--filter", "label=" + LABEL + "project").split()
    require(ids, "No running installation. Check Docker and --install-dir.")
    services, files, others = {}, {}, set()
    env = folder / "compose.env"
    for item in json.loads(system.run("docker", "container", "inspect", *ids)):
        labels = item["Config"]["Labels"]
        owner, name = labels[LABEL + "project"], labels.get(LABEL + "service")
        source = labels.get(LABEL + "project.environment_file", "")
        if owner != project:
            require(not any(same_path(p, env) for p in source.split(",")),
                    "Another project claims this folder. Check COMPOSE_PROJECT_NAME.")
            if name == "gateway" and source.endswith("compose.env") and re.fullmatch(r"[a-z0-9_-]+", owner):
                others.add(owner)
            continue
        require("," not in source and same_path(source, env),
                "Check that the project uses only this folder's compose.env.")
        files[name] = compose_files(labels, name)
        require(name not in services, "Resolve duplicate services in this project.")
        services[name] = item
    require(services.keys() >= {"gateway", "web", "postgres"}, "Check the installation project and start its services.")
    file = one_file(files)
    gateway = services["gateway"]
    mounts = {m["Destination"]: m["Source"] for m in gateway["Mounts"]}
    for name in ("gateway.toml", "models.toml"):
        require(same_path(mounts.get("/etc/tqa/" + name), folder / name), "Check the gateway mounts and --install-dir.")
    if others:
        print("Other installations:", ", ".join(sorted(others)), "use shared tqa-runtime:* tags at their next start.")
    return services, ["docker", "compose", "-p", project, "--env-file", str(env), "-f", file]


def networks(system, folder, project, settings):
    ids = sorted(n["NetworkID"] for n in settings["Networks"].values())
    networks = json.loads(system.run("docker", "network", "inspect", *ids))
    def find(kind):
        matches = [n for n in networks if (n.get("Labels") or {}).get(LABEL + "network") == kind
                   and n["Labels"].get(LABEL + "project") == project]
        require(len(matches) == 1, f"Check the project's {kind} network.")
        return matches[0]
    instance = find("sandboxes")["Labels"].get("tqa.instance")
    require(instance, "Check the sandbox network's tqa.instance label.")
    tasks = system.run("docker", "ps", "-q", "--filter", "label=tqa.instance=" + instance,
                       "--filter", "label=tqa.conversation")
    print("Running task sandboxes:", len(tasks.split()))
    routes = system.read(folder / "models.toml")
    hosts = re.findall(r'''(?m)^\s*base_url\s*=\s*["']http://([\w.-]+):8080/v1/?["']''', routes)
    models = [cid for cid, c in find("control")["Containers"].items() if c["Name"] in hosts and
              system.run("docker", "inspect", "--format", "{{.Config.Image}}", cid) == "tqa-fake-model:local"]
    return instance, models


def image(system, reference, service, expected=None):
    try:
        record = json.loads(system.run("docker", "image", "inspect", reference))[0]
    except StepFailed:
        raise Refused(f"Check the local {service} image against the installation.") from None
    require(not expected or record["Id"] == expected, f"Reconcile the running {service} image with its configured image.")
    return record


def releases(system, services, env, args):
    image(system, env["TQA_WEB_IMAGE"], "web", services["web"]["Image"])
    ref = env["TQA_GATEWAY_IMAGE"]
    gateway = image(system, ref, "gateway", services["gateway"]["Image"])
    repository = re.sub(r":[^/]+$", "", ref.split("@")[0])
    # A bare image ID selects the image, without restricting its release tags to one repository.
    by_id = re.fullmatch(r"(?:sha256:)?[0-9a-f]{12,64}", ref)
    evidence = {}
    for tag in gateway.get("RepoTags") or []:
        name, _, version = tag.rpartition(":")
        if (by_id or name == repository) and re.fullmatch(VERSION, version):
            evidence[tag] = version
    if by_id and evidence:
        print("Release tags on the running gateway image:", ", ".join(sorted(evidence)))
    known = set(evidence.values())
    source = args.source or (next(iter(known)) if len(known) == 1 else "")
    require(re.fullmatch(VERSION, source), "Cannot identify the running release. Supply --from VERSION.")
    require(not known or source in known, "The image and --from conflict. Check the running gateway.")
    tags = [tag[1:] for tag in system.run("git", "tag", "--points-at", "HEAD").split() if re.fullmatch("v" + VERSION, tag)]
    require(len(tags) == 1, "Check out exactly one release tag.")
    require(not system.run("git", "--no-optional-locks", "status", "--porcelain"), "Use a clean release checkout.")
    target = tags[0]
    print("Running:", source, "Target:", target)
    require(tuple(map(int, source.split("."))) <= tuple(map(int, target.split("."))), "For an older release see deploy/README.md, To go back.")
    if source.split(".")[0] != target.split(".")[0]:
        log = system.read(system.repository / "CHANGELOG.md")
        entry = re.search(r"(?ms)^## " + re.escape(target) + r"\b(.*?)(?=^## |\Z)", log)
        notes = entry and re.search(r"(?ms)^### Upgrade notes\s*$(.+?)(?=^### |\Z)", entry[1])
        require(notes and notes[1].strip(), "Cannot identify this release's Upgrade notes. See deploy/README.md.")
        print(notes[0].strip())
        require(args.accept_upgrade_notes, "Read the notes and add --accept-upgrade-notes.")
    try:
        old = system.run("git", "show", f"refs/tags/v{source}:" + FILE)
    except StepFailed:
        raise Refused(f"Run git fetch origin tag v{source} to get the earlier Compose file.") from None
    return source, target, old


def amount(size, *, required=False):
    if size < 1_000_000:
        return f"{size:,} bytes"
    scale, unit = (1_000_000_000, "GB") if size >= 1_000_000_000 else (1_000_000, "MB")
    # Round requirements up and available space down. Compare exact byte counts below.
    hundredths = (100 * size + (scale - 1 if required else 0)) // scale
    return f"{hundredths // 100:,}.{hundredths % 100:02} {unit}"


def pin(text):
    match = re.search(r"(?m)^\s*image:\s*(postgres:(\d+)[^\s@]*@sha256:[0-9a-f]{64})\s*$", text)
    return match.groups() if match else (None, "unknown")


def database(system, compose, postgres, old, backup):
    previous, earlier = pin(old)
    _, target = pin(system.read(system.repository / FILE))
    if previous:
        image(system, previous, "postgres", postgres["Image"])
    command = (compose + ["exec", "-T", "postgres"] if Path(compose[-1]).is_file()
               else ["docker", "exec", postgres["Id"]])
    sql = ("SHOW server_version; SHOW server_version_num; SELECT pg_database_size('gateway'), "
           "EXISTS (SELECT FROM workspaces WHERE state='forking'); SELECT name,image,customised_builtin FROM templates "
           "WHERE name IN ('workstation','desktop') AND (last_set_by='builtin' OR customised_builtin)")
    try:
        version, number, row, *templates = system.run(*command, "psql", "-XAt", "-U", "tqa", "-d", "gateway",
                                                     "-c", sql).splitlines()
        df = system.run(*command, "df", "-Pk", "/var/lib/postgresql")
        device = int(system.run(*command, "stat", "-c", "%d", "/var/lib/postgresql"))
    except StepFailed:
        raise Refused("Check the project's postgres service and its volume.") from None
    require(number.isdigit() and str(int(number) // 10000) == version.split(".")[0] == earlier == target,
            f"PostgreSQL {version} to {target} cannot reuse this data directory. Plan a separate migration.")
    size, copying = row.split("|")
    require(copying == "f", "Wait for the workspace copy to finish.")
    size, volume = int(size), int(df.splitlines()[-1].split()[-3]) * 1024
    free, host_device = system.space(backup)
    print(f"Database: {amount(size)}. Backup free: {amount(free)}. Volume free: {amount(volume)}.")
    needed = (11 * size + 9) // 10 * (2 if device == host_device else 1)
    minimum = amount(needed, required=True)
    require(free >= needed, f"The backup folder needs {minimum} free. Free space or choose --backup-dir.")
    require(volume >= needed, f"The database volume needs {minimum} free. Free space and retry.")
    found = {}
    for row in templates:
        name, ref, edited = row.split("|")
        if edited == "t":
            print(f"{name.title()} was edited and keeps its own image.")
        else:
            labels = image(system, ref, name)["Config"].get("Labels") or {}
            require(labels.get("org.tensorquay.environment") == name, "Check the registered environment images.")
        found[name] = ref
    return found, version, int(number)


def discover(system, folder, backup, args):
    env, text, minimal = config(system, folder)
    project = env.get("COMPOSE_PROJECT_NAME", "tqa")
    require(re.fullmatch(r"[a-z0-9][a-z0-9_-]*", project), "Check the Compose project name.")
    services, compose = stack(system, folder, project)
    settings = services["gateway"]["NetworkSettings"]
    bindings = settings["Ports"].get("8080/tcp")
    require(bindings and len(bindings) == 1, "Check the published gateway port.")
    port = int(bindings[0]["HostPort"])
    require(port == int(env.get("TQA_HTTP_PORT", 8080)), "Reconcile the published port and TQA_HTTP_PORT.")
    origin = re.findall(r'''(?m)^\s*public_origin\s*=\s*["']([^"']+)["']''', text)
    require(len(origin) == 1, "Check public_origin in gateway.toml.")
    address = install.check_address(origin[0], lambda _: True, port)
    print("Installation:", folder, "Project:", project, "Address:", address.origin, "Port:", port)
    current, target, old = releases(system, services, env, args)
    labels = image(system, minimal, "minimal")["Config"].get("Labels") or {}
    require(labels.get("org.tensorquay.environment") == "minimal", "Check the minimal runtime image.")
    instance, models = networks(system, folder, project, settings)
    fake = bool(models) or args.fake_model
    found, version, number = database(system, compose, services["postgres"], old, backup)
    desktop = args.desktop or ("desktop" in found and not args.no_workstation)
    workstation = desktop or args.workstation or ("workstation" in found and not args.no_workstation)
    print("Environments: Minimal" + (", Workstation" if workstation else "") + (", Desktop" if desktop else ""))
    print("Test model: yes (a running model keeps its image until recreated)" if fake else "Test model: no")
    print("Finish tasks before the pause. A running task may be interrupted.")
    options = [flag for flag, yes in (("--workstation", workstation), ("--desktop", desktop), ("--fake-model", fake)) if yes]
    return current, target, options, dict(project=project, services=services, env=env, runtime=minimal, old=old,
                                          instance=instance, models=models, environments=found, version=version,
                                          number=number, port=port, address=address.origin, compose=compose)
