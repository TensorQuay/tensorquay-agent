"""The Compose stack on the microVM backend (SBX-F-020, Gate 8): deploy/tests/compose.py's installation plus
deploy/compose/firecracker.yml, the guest kernel and the runtime template's rootfs in the storage root, and the
gateway configured as deploy/firecracker/README.md describes. Rootless; nothing here needs root. The host must pass
`host-setup.sh --check` (and `kvm-no-uaccess.sh --check`) first.

Run from the repository root, one stack at a time on the host (a rootless Docker daemon stalls under concurrent stacks):
    TQA_DOCKER_TESTS=1 TQA_VMM_IMAGE=<tqa-vmm image> TQA_FC_KERNEL_DIR=<kernel dir> python3 deploy/firecracker/stack.py smoke
Optional: TQA_FC_ROOTFS_DIR (a rootfs cache to copy from), TQA_RUNTIME_IMAGE, TQA_GATEWAY_IMAGE, TQA_FAKE_MODEL_IMAGE.
The `beside` case keeps Docker the configured backend with microVMs beside it (ADR-0006's amendment of 29 Nov 2026):
no overlay, no pinned address, and the gateway builds the root filesystem itself.
"""
import ipaddress
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "deploy" / "tests"))
import compose  # noqa: E402
import demo  # noqa: E402

OVERLAY = ["-f", "deploy/compose/firecracker.yml"]
# Each stack's sandbox network is a 10.215.X.0/24 that no network on the engine overlaps, drawn at random among the
# free ones, with the gateway pinned at .10: apart from the Docker stacks' pools (10.213.X), the pool deploy/README.md
# suggests for a second installation (10.214.0.0/16) and the KVM test network (198.51.100.0/24). A fixed subnet made a second microVM stack on the engine fail to create its network, so every
# G-13 stack failed while another ran (13h-pre).
VM_NETWORKS = "10.215.{}.0/24"
GATEWAY_HOST = 10


def vm_network(used, randbelow=secrets.randbelow):
    """A free sandbox network for one stack and the gateway's pinned address in it, given the engine's subnets."""
    taken = [ipaddress.ip_network(subnet, strict=False) for subnet in used]
    free = [candidate for candidate in (ipaddress.ip_network(VM_NETWORKS.format(third)) for third in range(256))
            if not any(candidate.version == network.version and candidate.overlaps(network) for network in taken)]
    if not free:
        raise RuntimeError("no free 10.215.X.0/24 sandbox network on this engine")
    subnet = free[randbelow(len(free))]
    return str(subnet), str(subnet.network_address + GATEWAY_HOST)


# Values that only let a torn-down stack interpolate the overlay before it drew its network; never used to create one.
UNDRAWN = {"TQA_FC_SUBNET": VM_NETWORKS.format(0),
           "TQA_FC_GATEWAY_ADDRESS": str(ipaddress.ip_network(VM_NETWORKS.format(0)).network_address + GATEWAY_HOST)}


def claim_network(env):
    """Draws this stack's sandbox network from the engine's free ones and sets it for the overlay; returns the
    gateway's pinned address, which goes into gateway.toml."""
    subnet, gateway = vm_network(compose.engine_subnets(env))
    env.update(TQA_FC_SUBNET=subnet, TQA_FC_GATEWAY_ADDRESS=gateway)
    return gateway


def scenario_for(scenario, gateway):
    """A case's scenario: as given, or made from the gateway's address once the stack has drawn its network."""
    return scenario(gateway) if callable(scenario) else scenario
# The workspace quota a stack's tasks get; a new workspace image is this plus ext4 metadata, sparse. A test workspace
# needs little of it; without it, images follow the 10 GiB default quota.
WORKSPACE_QUOTA = 1 << 30
IMAGE_ID = re.compile(r"sha256:[0-9a-f]{64}")


def image_id(reference, env):
    identity = compose.command(["docker", "image", "inspect", "--format", "{{.Id}}", reference], env,
                               capture=True).stdout.strip()
    if not IMAGE_ID.fullmatch(identity):
        raise ValueError("{} must resolve to an immutable local image ID".format(reference))
    return identity


def vm_host_under_test(env, vmm_image):
    """A microVM's sandbox container runs the VM host image, so the sandbox image guard (`compose.retire`) counts it
    under test; the microVMs' root filesystems are made only from the runtime under test (`artefacts`)."""
    pinned = [image for image in env.get("TQA_PINNED_IMAGES", "").split(",") if image]
    env["TQA_PINNED_IMAGES"] = ",".join(sorted(set(pinned) | {vmm_image}))


def firecracker_config(text, vmm_image, gateway_address, workspace_quota=WORKSPACE_QUOTA):
    """gateway.toml for the microVM backend: the backend switched, its section with the pinned address, and the
    workspace quota that sizes a new workspace image (a case that fills the workspace asks for a small one)."""
    if "backend='docker'" not in text or "[firecracker]" in text:
        raise ValueError("expected the Docker installation's gateway.toml")
    return (text.replace("backend='docker'", "backend='firecracker'", 1)
            + "[firecracker]\nvmm_image=" + json.dumps(vmm_image) + "\ngateway_address=" + json.dumps(gateway_address)
            + "\n[workspaces]\nquota_bytes=" + str(workspace_quota) + "\n")


def beside_config(text, vmm_image, workspace_quota=WORKSPACE_QUOTA):
    """gateway.toml with microVMs beside Docker (ADR-0006's amendment of 29 Nov 2026): Docker stays the configured
    backend and the section names only the VM host image, so the gateway makes the microVMs' own network and joins it;
    the workspace quota keeps a new workspace image small."""
    if "backend='docker'" not in text or "[firecracker]" in text:
        raise ValueError("expected the Docker installation's gateway.toml")
    return (text + "[firecracker]\nvmm_image=" + json.dumps(vmm_image)
            + "\n[workspaces]\nquota_bytes=" + str(workspace_quota) + "\n")


def cached_rootfs(cache, runtime, vmm_image):
    """The cached rootfs directory for `runtime` when it was built by this VM host image, else None."""
    if cache is None:
        return None
    directory = Path(cache) / runtime.removeprefix("sha256:")
    try:
        manifest = json.loads((directory / "manifest.json").read_text())
    except (OSError, ValueError):
        return None
    current = manifest.get("builder", {}).get("image_id") == vmm_image and manifest.get("schema") == 2
    return directory if current else None


def artefacts(storage, env, runtime, vmm_image, *, kernel_only=False, workstation=None):
    """The kernel and the runtime's rootfs where the gateway's defaults look: storage.root/kernel and /images. The rootfs
    of the image `workstation` too when the cache has it: without it each stack's gateway builds one (3 GB), and the new
    tasks wait for that (GW-I-745)."""
    kernel = Path(env["TQA_FC_KERNEL_DIR"])
    (storage / "kernel").mkdir()
    for name in ("vmlinux", "manifest.json"):
        shutil.copy2(kernel / name, storage / "kernel" / name)
    images = storage / "images"
    images.mkdir()
    if kernel_only:
        return
    cached = cached_rootfs(env.get("TQA_FC_ROOTFS_DIR"), runtime, vmm_image)
    if cached is None:
        compose.command(["python3", str(ROOT / "images" / "rootfs" / "build_rootfs.py"), "--image", runtime,
                         "--vmm-image", vmm_image, "--out", str(images)], env, timeout=1800)
    more = cached_rootfs(env.get("TQA_FC_ROOTFS_DIR"), workstation, vmm_image) if workstation else None
    for ready in {directory for directory in (cached, more) if directory is not None}:
        compose.command(["cp", "-a", "--sparse=always", str(ready), str(images / ready.name)], env, timeout=600)


class Stack:
    """One disposable installation on the microVM backend, driven through the public API."""

    def __init__(self, directory, env, *, beside=False):
        self.directory, self.env, self.beside = directory, env, beside
        # Beside Docker the stack is a Docker one: no pinned address on the sandbox network, no overlay.
        self.configuration = demo.COMPOSE + ([] if beside else OVERLAY)

    def prepare(self, scenario, sandbox_settings="", appended="", workspace_quota=WORKSPACE_QUOTA, task_settings=""):
        """Writes the installation and the fake model's scenario, then starts the stack. `sandbox_settings` are extra
        `[sandbox]` lines (for example a short `max_lifetime_seconds`), `task_settings` extra `[tasks]` lines (the
        installation already has that section); `appended` adds whole sections."""
        # The images under test, named before anything is claimed or written (the engine is shared).
        for name in ("TQA_GATEWAY_IMAGE", "TQA_WEB_IMAGE", "TQA_FAKE_MODEL_IMAGE"):
            compose.required_image(self.env, name)
        # First, so that tearing down after any failure can still interpolate the overlay.
        self.gateway_address = None if self.beside else claim_network(self.env)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        runtime = image_id(compose.required_image(self.env, "TQA_RUNTIME_IMAGE"), self.env)
        vmm_image = image_id(self.env["TQA_VMM_IMAGE"], self.env)
        compose.prepare(self.directory, self.env, runtime=runtime, port=port)
        vm_host_under_test(self.env, vmm_image)
        compose.ownership(self.directory, self.env)
        config = self.directory / "gateway.toml"
        text = (beside_config(config.read_text(), vmm_image, workspace_quota) if self.beside
                else firecracker_config(config.read_text(), vmm_image, self.gateway_address, workspace_quota))
        text = text.replace("[sandbox]\n", "[sandbox]\n" + sandbox_settings, 1)
        if task_settings:
            assert "[tasks]\n" in text, "the installation's gateway.toml has no [tasks] section"
            text = text.replace("[tasks]\n", "[tasks]\n" + task_settings, 1)
        compose.write(config, text + appended)
        # Beside Docker the gateway builds the root filesystems itself; only the kernel is put in place.
        workstation = self.env.get("TQA_WORKSTATION_IMAGE")
        artefacts(self.directory / "storage", self.env, runtime, vmm_image, kernel_only=self.beside,
                  workstation=image_id(workstation, self.env) if workstation else None)
        compose.write(self.directory / "scenario.json", json.dumps(scenario_for(scenario, self.gateway_address)))
        compose.write(self.directory.parent / "scenario.yml", json.dumps({"services": {"fake-model": {
            "command": ["--scenario", "/scenarios/firecracker.json"],
            "volumes": [{"type": "bind", "source": str(self.directory / "scenario.json"),
                         "target": "/scenarios/firecracker.json", "read_only": True}]}}}))
        self.configuration = (demo.COMPOSE + ([] if self.beside else OVERLAY)
                              + ["-f", str(self.directory.parent / "scenario.yml")])
        compose.ownership(self.directory, self.env, "1000:1000")
        self.origin = "http://127.0.0.1:" + str(port)
        self.client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor())
        start = self.configuration + ["up", "-d", "--no-build", "--wait", "--wait-timeout", "120"]
        try:
            compose.command(start, self.env, timeout=180)
        except subprocess.CalledProcessError as error:
            self.origin = "http://127.0.0.1:" + str(compose.another_port(error, self.directory, self.env))
            compose.command(start, self.env, timeout=180)

    def request(self, path, body=None, *, stream=False, method=None):
        headers = {"Origin": self.origin, "Content-Type": "application/json"}
        if body is not None:
            headers["Idempotency-Key"] = secrets.token_hex(16)
        data = None if body is None else json.dumps(body).encode()
        response = self.client.open(urllib.request.Request(self.origin + path, headers=headers, data=data, method=method),
                                    timeout=300 if stream else 30)
        if stream:
            return response
        with response:
            payload = response.read(1048577)
        if len(payload) > 1048576:
            raise AssertionError("response exceeded the fixture cap")
        return json.loads(payload) if payload else None

    def sign_in(self):
        password = "synthetic-firecracker-" + secrets.token_hex(16)
        self.env["TQA_STACK_PASSWORD"] = password
        account = {"email": "firecracker@example.invalid", "password": password}
        self.request("/api/v1/auth/bootstrap", dict(account, token=self.env["TQA_BOOTSTRAP_TOKEN"]))
        self.request("/api/v1/auth/login", account)

    def vm_network(self):
        """The microVMs' network: the sandbox network itself, or beside Docker their own one (`-vm`)."""
        return self.env["TQA_SANDBOX_NETWORK"] + ("-vm" if self.beside else "")

    def vm_hosts(self):
        """The running VM host containers of this installation, by the backend's instance label."""
        output = compose.command(["docker", "ps", "-q", "--filter", "label=tqa.backend=firecracker",
                                  "--filter", "label=tqa.instance=" + self.vm_network()],
                                 self.env, capture=True).stdout
        return output.split()


# The engine's own words for a container that is already gone or being removed; nothing else counts as removed.
ALREADY_GONE = ("No such container", "is already in progress")


def forced_removal(returncode, stderr):
    """A `docker rm --force` after a stop: removed, or already gone because the gateway removed it first; any other
    failure is refused with the engine's own words."""
    if returncode == 0:
        return "removed"
    if any(marker in stderr for marker in ALREADY_GONE):
        return "already gone"
    raise AssertionError("docker rm --force failed (exit {}): {}".format(returncode, stderr.strip()[:500]))


def events(stack, conversation, after=0):
    """Stored events after `after`, in order."""
    return stack.request("/api/v1/conversations/{}/events?after={}&limit=1000".format(conversation, after))["items"]



# Log lines printed per exited service before teardown removes it.
LOG_TAIL_LINES = 200
# A failed case's gateway log, every level: enough to reach back past a VM's loss to the case's start.
CASE_LOG_LINES = 1000


def exited_services(ps_output, *, failed):
    """Services that stopped: those that failed always, and after a failed case every stopped one. `docker compose ps
    --format json` prints one object per line (newer Compose) or one array (older)."""
    text = ps_output.strip()
    rows = json.loads(text) if text.startswith("[") else [json.loads(line) for line in text.splitlines() if line.strip()]
    stopped = [row for row in rows if row.get("State") not in ("running", "restarting", "created")]
    return sorted(row["Service"] for row in stopped if failed or row.get("ExitCode", 0) != 0)


def dump_exited(configuration, env, *, failed, run=compose.command, out=print):
    """Prints the redacted log tail of every exited service before teardown removes it; never raises, so a diagnostic
    can't hide the case's own outcome."""
    try:
        listed = run(configuration + ["ps", "--all", "--format", "json"], env, capture=True, timeout=60).stdout
        services = exited_services(listed, failed=failed)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        out("could not list the stack's services: " + compose.redact(str(error), env))
        return
    for service in services:
        try:
            logs = run(configuration + ["logs", "--no-color", "--tail", str(LOG_TAIL_LINES), service], env, capture=True,
                       timeout=60).stdout
        except (OSError, subprocess.SubprocessError) as error:
            logs = "(logs unavailable: {})".format(error)
        out("--- {} exited; last {} log lines ---\n{}".format(service, LOG_TAIL_LINES, compose.redact(logs, env)))


def run(case, scenario, check, sandbox_settings="", appended="", workspace_quota=WORKSPACE_QUOTA, *,
        beside=False, task_settings=""):
    """Starts a disposable stack for `scenario`, runs `check(stack)`, and always tears the stack down."""
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Firecracker stack tests require TQA_DOCKER_TESTS=1 (and a prepared KVM host)")
    env = os.environ.copy()
    env.pop("COMPOSE_PROJECT_NAME", None)
    compose.preflight(env)
    temporary = tempfile.TemporaryDirectory(prefix="tqa-firecracker-")
    directory = compose.installation(temporary)
    stack, failure, prepared = Stack(directory, env, beside=beside), None, False
    recording = directory.parent / "vm-hosts"
    recording.mkdir()
    recorder = VmHostRecorder(env, recording)
    try:
        stack.prepare(scenario, sandbox_settings, appended, workspace_quota, task_settings)
        prepared = True
        dump_startup_retries(stack.configuration, env, out=lambda text: print(text, flush=True))
        recorder.start()
        check(stack)
    except BaseException as error:
        failure = error
        print(case + " failed: " + compose.redact(str(error), env), flush=True)
    finally:
        recorder.stop()
        # Only once the installation exists (as retire() checks), so a failure before it has nothing to list.
        if "COMPOSE_PROJECT_NAME" in env:
            printer = lambda text: print(text, flush=True)  # noqa: E731
            dump_exited(stack.configuration, env, failed=failure is not None, out=printer)
            if failure is not None:
                # A case can fail with every service still running: then the VM hosts and the gateway's own
                # warnings are what say why.
                dump_vm_hosts(env, out=printer)
                # Every VM host that existed during the case, a lost one included, and the gateway's whole recent log
                # (the INFO lines around a loss say what the gateway saw).
                recorder.dump(out=printer)
                dump_gateway_warnings(stack.configuration, env, out=printer)
                if prepared:
                    dump_gateway_tail(stack.configuration, env, lines=CASE_LOG_LINES, out=printer)
            if came_up_failed(failure, prepared=prepared):
                dump_service_states(stack.configuration, env, out=printer)
                dump_gateway_tail(stack.configuration, env, out=printer)
                dump_gateway_threads(stack.configuration, env, out=printer)
        failure = compose.retire(env, failure, configuration=stack.configuration)
        compose.cleanup(directory, env, temporary, failure, compose=stack.configuration)


def timeline(stored, last=15):
    """The conversation's last stored events, for a timeout's message."""
    if not stored:
        return "no stored events"
    return ", ".join("{} {}".format(frame.get("seq"), frame.get("event", {}).get("type", frame.get("type")))
                     for frame in stored[-last:])


class VmHostRecorder:
    """Follows every VM host of the installation from the moment it appears: its log (`docker logs -f`, the console to
    its last line) and its last inspected state. The gateway removes a lost VM's host as soon as it notices, before any
    failure dump could list it; this keeps what each one showed, gone ones included."""

    def __init__(self, env, directory, *, hosts=None, state=None, follow=None, events=None):
        self.env, self.directory = env, directory
        self.hosts, self.state, self.follow = hosts or self.listed, state or self.inspected, follow or self.followed
        # The engine's own record of each container's end (die with its exit code, oom, kill), even one removed
        # between two polls.
        self.events, self.events_path, self.events_process = events or self.followed_events, directory / "events", None
        self.seen, self.current = {}, set()
        self.stopping, self.thread = threading.Event(), None

    def followed_events(self, path):
        with path.open("wb") as output:
            return subprocess.Popen(["docker", "events", "--filter",
                                     "label=tqa.instance=" + self.env.get("TQA_SANDBOX_NETWORK", ""),
                                     "--format", "{{json .}}"], stdout=output, stderr=subprocess.STDOUT, env=self.env)

    def start_events(self):
        self.events_process = self.events(self.events_path)

    def listed(self):
        return compose.command(["docker", "ps", "-aq", "--no-trunc", "--filter",
                                "label=tqa.instance=" + self.env.get("TQA_SANDBOX_NETWORK", "")],
                               self.env, capture=True, timeout=30).stdout.split()

    def inspected(self, host):
        try:
            return json.loads(compose.command(["docker", "inspect", "--format", "{{json .State}}", host], self.env,
                                              capture=True, timeout=30).stdout)
        except (OSError, ValueError, subprocess.SubprocessError):
            return None

    def followed(self, host, path):
        with path.open("wb") as output:
            return subprocess.Popen(["docker", "logs", "-f", "--timestamps", host], stdout=output,
                                    stderr=subprocess.STDOUT, env=self.env)

    def poll(self):
        try:
            listed = self.hosts()
        except (OSError, ValueError, subprocess.SubprocessError):
            return
        self.current = set(listed)
        for host in listed:
            if host not in self.seen:
                path = self.directory / (host[:12] + ".log")
                self.seen[host] = {"path": path, "state": None, "process": self.follow(host, path)}
            state = self.state(host)
            if state:
                self.seen[host]["state"] = state

    def start(self, interval=0.5):
        self.start_events()

        def loop():
            while not self.stopping.wait(interval):
                self.poll()
        self.thread = threading.Thread(target=loop, name="vm-hosts", daemon=True)
        self.thread.start()

    def stop(self):
        self.stopping.set()
        if self.thread is not None:
            self.thread.join(timeout=10)
        for process in [record["process"] for record in self.seen.values()] + [self.events_process]:
            if process is not None and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()

    def dump(self, out=print, lines=40):
        """Each VM host that existed during the case: its state, and its log's last lines, redacted."""
        if not self.seen:
            out("--- VM hosts: no VM host was seen ---")
        for host, record in self.seen.items():
            state = record["state"] or {}
            head = "VM host {}{}: {}".format(host[:12], "" if host in self.current else " (gone)",
                                             state.get("Status", "unknown"))
            if state.get("Status") not in (None, "running"):
                head += ", exit {}, finished {}".format(state.get("ExitCode"), state.get("FinishedAt"))
            text = record["path"].read_text(errors="replace") if record["path"].exists() else ""
            out(head + "\n" + compose.redact("\n".join(text.splitlines()[-lines:]), self.env))
        ends = []
        text = self.events_path.read_text(errors="replace") if self.events_path.exists() else ""
        for line in text.splitlines():
            try:
                event = json.loads(line)
            except ValueError:
                continue
            if event.get("Type") == "container" and event.get("Action") in ("oom", "kill", "die", "stop"):
                actor = event.get("Actor") or {}
                attributes = actor.get("Attributes") or {}
                code = " exitCode=" + attributes["exitCode"] if "exitCode" in attributes else ""
                ends.append("{} {} {}{}".format(actor.get("ID", "")[:12], attributes.get("name", "?"),
                                                event["Action"], code))
        out("--- engine events: container ends ({}) ---\n{}".format(len(ends), "\n".join(ends)))

def dump_vm_hosts(env, *, run=compose.command, out=print):
    """Every VM host of this installation with its state and last log lines, redacted; never raises."""
    try:
        listed = run(["docker", "ps", "-a", "--filter", "label=tqa.instance=" + env.get("TQA_SANDBOX_NETWORK", ""),
                      "--format", "{{.ID}} {{.State}}({{.Status}}) {{.Names}}"], env, capture=True, timeout=60).stdout
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        out("could not list the VM hosts: " + compose.redact(str(error), env))
        return
    for line in [line for line in listed.splitlines() if line.strip()]:
        out("VM host " + line)
        try:
            logs = run(["docker", "logs", "--tail", "30", line.split()[0]], env, capture=True, timeout=60)
            out(compose.redact(logs.stdout + logs.stderr, env))
        except (OSError, subprocess.SubprocessError) as error:
            out("  (logs unavailable: {})".format(compose.redact(str(error), env)))


def dump_gateway_warnings(configuration, env, *, run=compose.command, out=print):
    """The gateway's WARN and ERROR lines so far, redacted; never raises."""
    try:
        logs = run(configuration + ["logs", "--no-color", "--no-log-prefix", "gateway"], env, capture=True,
                   timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as error:
        out("could not read the gateway's log: " + compose.redact(str(error), env))
        return
    warnings = []
    for line in logs.splitlines():
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if isinstance(record, dict) and record.get("level") in ("WARN", "ERROR"):
            warnings.append(compose.redact(line, env))
    out("--- gateway WARN/ERROR lines ({}) ---\n{}".format(len(warnings), "\n".join(warnings[-60:])))


def came_up_failed(failure, *, prepared):
    """Whether the case failed before its stack was up (then no case ran, and the services' state says why)."""
    return failure is not None and not prepared


def dump_service_states(configuration, env, *, run=compose.command, out=print):
    """Each service's engine state, health and its last two health probes, redacted; never raises. A service that
    runs but never turned healthy is invisible to the exited-service dump."""
    try:
        ids = run(configuration + ["ps", "--all", "-q"], env, capture=True, timeout=60).stdout.split()
        inspected = json.loads(run(["docker", "inspect", *ids], env, capture=True, timeout=60).stdout) if ids else []
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        out("could not inspect the stack's services: " + compose.redact(str(error), env))
        return
    lines = []
    for container in inspected:
        state = container.get("State") or {}
        health = state.get("Health") or {}
        lines.append("{} {} exit {} started {} finished {} health {} streak {}".format(
            container.get("Name", "?").lstrip("/"), state.get("Status"), state.get("ExitCode"), state.get("StartedAt"),
            state.get("FinishedAt"), health.get("Status", "none"), health.get("FailingStreak", 0)))
        for probe in (health.get("Log") or [])[-2:]:
            lines.append("  probe exit {}: {}".format(probe.get("ExitCode"), (probe.get("Output") or "").strip()[:300]))
    out("--- service states ({}) ---\n{}".format(len(inspected), compose.redact("\n".join(lines), env)))


def dump_gateway_tail(configuration, env, *, lines=LOG_TAIL_LINES, run=compose.command, out=print):
    """The gateway's last log lines, every level, redacted; never raises."""
    try:
        logs = run(configuration + ["logs", "--no-color", "--tail", str(lines), "gateway"], env, capture=True,
                   timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as error:
        out("could not read the gateway's log: " + compose.redact(str(error), env))
        return
    out("--- gateway: last {} log lines ---\n{}".format(lines, compose.redact(logs, env)))

def dump_gateway_threads(configuration, env, *, run=compose.command, out=print):
    """Whether the gateway's process still runs and, if so, each thread's state and wait channel: a gateway alive but
    unready after a start-up error is a hang, and this is where it waits. Never raises."""
    try:
        ids = run(configuration + ["ps", "-q", "gateway"], env, capture=True, timeout=60).stdout.split()
        if not ids:
            out("--- gateway threads: no gateway process running ---")
            return
        top = run(["docker", "top", ids[0], "-eLo", "pid,lwp,stat,wchan:32,etime,comm"], env, capture=True,
                  timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as error:
        out("could not list the gateway's threads: " + compose.redact(str(error), env))
        return
    out("--- gateway threads (process alive) ---\n" + compose.redact(top, env))

ENGINE_TIMEOUT = "a Docker API request for the Firecracker backend timed out"
STARTUP_RETRY = "the sandbox backend's engine timed out at start-up; retrying"


def dump_startup_retries(configuration, env, *, run=compose.command, out=print):
    """After every start: how many engine calls timed out while the gateway started and how often it retried
    (GW-U-071), with those lines, redacted; never raises."""
    try:
        logs = run(configuration + ["logs", "--no-color", "--no-log-prefix", "gateway"], env, capture=True,
                   timeout=60).stdout
    except (OSError, subprocess.SubprocessError) as error:
        out("could not read the gateway's log: " + compose.redact(str(error), env))
        return
    timeouts, retries = [], []
    for line in logs.splitlines():
        try:
            message = (json.loads(line).get("fields") or {}).get("message")
        except (ValueError, AttributeError):
            continue
        if message == ENGINE_TIMEOUT:
            timeouts.append(compose.redact(line, env))
        elif message == STARTUP_RETRY:
            retries.append(compose.redact(line, env))
    out("gateway start-up: {} engine timeout(s), {} retry(ies)".format(len(timeouts), len(retries))
        + "".join("\n  " + line for line in retries))

def until(stack, conversation, kinds, seconds=180):
    """Stored events once one of `kinds` is stored (bounded, polling the replay API)."""
    import time
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        stored = events(stack, conversation)
        if any(frame.get("event", {}).get("type") in kinds for frame in stored):
            return stored
        time.sleep(0.5)
    raise AssertionError("no {} within {} s; last events: {}".format(
        " or ".join(kinds), seconds, timeline(events(stack, conversation))))


def tool_results(stored):
    return [frame["event"] for frame in stored if frame.get("event", {}).get("type") == "tool.result"]


# One shell call inside the guest, then a closing answer.
SMOKE = {"model": "fixture", "responses": [
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1,
                 "arguments": {"command": "printf firecracker > proof.txt && cat proof.txt && echo && uname -r"}}],
     "usage": {"prompt_tokens": 10, "completion_tokens": 10}},
    {"events": [{"type": "text", "text": "Done in a microVM."}], "usage": {"prompt_tokens": 20, "completion_tokens": 10}}]}


def smoke(stack):
    """SBX-F-020: the product runs a task in a microVM, end to end, through the public API."""
    stack.sign_in()
    ready = stack.request("/readyz?detail=1")
    assert ready["ready"] is True and all(ready["checks"].values()), ready
    assert ready["sandbox"]["backend"] == "firecracker", ready
    assert ready["checks"]["backend_preflight"] is True, "the microVM host preflight passed in the gateway"
    assert ready["checks"]["image_present"] is True, "the runtime template's rootfs is verified"
    conversation = stack.request("/api/v1/conversations", {"title": "Smoke", "model_route": "local"})["id"]
    stack.request("/api/v1/conversations/{}/messages".format(conversation), {"text": "Prove it", "attachments": []})
    stored = until(stack, conversation, ("run.completed", "run.failed"))
    assert stored[-1]["event"]["type"] == "run.completed", stored[-1]
    results = tool_results(stored)
    assert len(results) == 1 and results[0]["status"] == "ok", results
    lines = results[0]["content"].splitlines()
    assert lines[0].endswith("firecracker"), results[0]["content"]
    host = subprocess.run(["uname", "-r"], capture_output=True, text=True, check=True).stdout.strip()
    assert any(line.strip().startswith("6.18") for line in lines) and host not in lines, \
        "the shell ran in the guest kernel, not the host's ({})".format(host)
    hosts = stack.vm_hosts()
    assert len(hosts) == 1, "exactly one VM host for the conversation: {}".format(hosts)
    backend = compose.command(["docker", "inspect", "-f", '{{index .Config.Labels "tqa.backend"}}', hosts[0]],
                              stack.env, capture=True).stdout.strip()
    assert backend == "firecracker", backend
    assert [frame["seq"] for frame in stored] == list(range(1, len(stored) + 1)), "contiguous"
    print("SBX-F-020: a task ran in a microVM through the public API; the shell saw the guest kernel", flush=True)


# A shell call that grows until the guest's OOM killer ends it, then one that proves the sandbox and the run go on.
OOM = {"model": "fixture", "responses": [
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {
        "command": "python3 -c \"chunks = [b'x' * (64 << 20) for _ in iter(int, 1)]\""}}],
     "usage": {"prompt_tokens": 10, "completion_tokens": 10}},
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": "echo alive"}}],
     "usage": {"prompt_tokens": 20, "completion_tokens": 10}},
    {"events": [{"type": "text", "text": "Still here."}], "usage": {"prompt_tokens": 30, "completion_tokens": 10}}]}


def oom(stack):
    """SBX-C-003 end to end: a tool that exhausts memory is killed inside the guest; the VM and the run continue."""
    stack.sign_in()
    conversation = stack.request("/api/v1/conversations", {"title": "Memory", "model_route": "local"})["id"]
    stack.request("/api/v1/conversations/{}/messages".format(conversation), {"text": "Eat memory", "attachments": []})
    first = until(stack, conversation, ("tool.start",))
    hosts = stack.vm_hosts()
    stored = until(stack, conversation, ("run.completed", "run.failed"), 300)
    order = [frame["event"]["type"] for frame in stored]
    assert order[-1] == "run.completed" and "run.resumed" not in order, order
    results = tool_results(stored)
    assert [result["status"] for result in results] == ["error", "ok"], results
    assert results[1]["content"].strip() == "alive", results
    assert stack.vm_hosts() == hosts and len(hosts) == 1, "the same VM served the whole run"
    assert first, "the first call started"
    print("SBX-C-003: the tool was OOM-killed inside the guest; the VM and the run continued", flush=True)


# The model is never asked: the environment fails before the runtime starts.
START_FAILURE = {"model": "fixture", "responses": [
    {"events": [{"type": "text", "text": "Never reached."}], "usage": {"prompt_tokens": 10, "completion_tokens": 5}}]}


def failure_notice(stack, conversation, seconds=240):
    """The error frame a fresh stream opens with once the task's last message has failed (bounded, reconnecting). A task
    may first wait minutes for its environment's build (GW-I-745), with nothing on its stream but keep-alives."""
    import time
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        request = urllib.request.Request(
            stack.origin + "/api/v1/conversations/{}/events?stream=1&protocol=1".format(conversation),
            headers={"Origin": stack.origin, "Accept": "text/event-stream", "Last-Event-ID": "0"})
        with stack.client.open(request, timeout=10) as response:
            opened = time.monotonic()
            # The opening frames come at once; a notice isn't there yet if the start is still under way.
            while time.monotonic() - opened < 3:
                try:
                    line = response.readline(1048577)
                except TimeoutError:
                    break
                if not line:
                    break
                if line.startswith(b"data:"):
                    frame = json.loads(line[5:])
                    if frame.get("type") == "error":
                        return frame
                    if frame.get("type") == "heartbeat":
                        break
        time.sleep(2)
    raise AssertionError("no failure notice within {} s; last events: {}".format(
        seconds, timeline(events(stack, conversation))))


def start_failure(stack):
    """GW-I-141: a task whose workspace disk won't mount. The guest init fails before the runtime (exit 126), and the
    gateway reports the environment's failure (sandbox_failed, retryable), never runtime_start_failed; no run starts,
    and the model is never asked."""
    stack.sign_in()
    conversation = stack.request("/api/v1/conversations", {"title": "Broken disk", "model_route": "local"})["id"]
    workspace = stack.request("/api/v1/conversations/" + conversation)["workspace_id"]
    # A workspace image of zeros, owned by the container account like the gateway's own, before the first sandbox:
    # the backend reuses an existing image, and the guest's ext4 mount finds no superblock.
    compose.command(["docker", "run", "--rm", "--network", "none", "--user", "1000:1000", "--mount",
                     "type=bind,source={},target=/s".format(stack.env["TQA_STORAGE_ROOT"]), compose.TOYBOX, "sh", "-c",
                     "mkdir -p -m 700 /s/workspaces && truncate -s 256M /s/workspaces/{}.ext4".format(workspace)],
                    stack.env)
    stack.request("/api/v1/conversations/{}/messages".format(conversation), {"text": "Start", "attachments": []})
    notice = failure_notice(stack, conversation)
    assert (notice["code"], notice["retryable"]) == ("sandbox_failed", True), notice
    stored = [frame.get("event", {}).get("type") for frame in events(stack, conversation)]
    assert "run.started" not in stored, stored
    print("GW-I-141: a workspace disk that won't mount ended as sandbox_failed (retryable); no run started",
          flush=True)


# Two turns, each one shell call and an answer: the fake model answers by the turn within its conversation, so a Docker
# task and a microVM task share it.
BESIDE = {"model": "fixture", "responses": [
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": "uname -r"}}],
     "usage": {"prompt_tokens": 10, "completion_tokens": 10}},
    {"events": [{"type": "text", "text": "Done."}], "usage": {"prompt_tokens": 20, "completion_tokens": 10}},
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": "uname -r"}}],
     "usage": {"prompt_tokens": 30, "completion_tokens": 10}},
    {"events": [{"type": "text", "text": "Done again."}], "usage": {"prompt_tokens": 40, "completion_tokens": 10}},
    {"events": [{"type": "tool_call", "name": "shell", "split_into": 1, "arguments": {"command": "uname -r"}}],
     "usage": {"prompt_tokens": 50, "completion_tokens": 10}},
    {"events": [{"type": "text", "text": "Done a third time."}], "usage": {"prompt_tokens": 60, "completion_tokens": 10}}]}


def completed_runs(stack, conversation, count, seconds=300):
    """Stored events once `count` runs completed (bounded); a failed run fails at once."""
    import time
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        stored = events(stack, conversation)
        kinds = [frame.get("event", {}).get("type") for frame in stored]
        assert "run.failed" not in kinds, timeline(stored)
        if kinds.count("run.completed") >= count:
            return stored
        time.sleep(0.5)
    raise AssertionError("{} completed runs not within {} s: {}".format(
        count, seconds, timeline(events(stack, conversation))))


def kernel_of(stored):
    """The last shell call's output: the kernel the task's sandbox ran on."""
    return tool_results(stored)[-1]["content"].strip().splitlines()[-1].strip()


def turn(stack, conversation, count):
    stack.request("/api/v1/conversations/{}/messages".format(conversation),
                  {"text": "Which kernel?", "attachments": []})
    return kernel_of(completed_runs(stack, conversation, count))


def backend_view(stack, seconds=1200):
    """Where new workspaces run, read until no root filesystem is building (the gateway builds them one at a time)."""
    import time
    deadline = time.monotonic() + seconds
    while True:
        view = stack.request("/api/v1/admin/sandbox-backend")
        if all(item["rootfs"] != "building" for item in view["environments"]) or time.monotonic() > deadline:
            return view
        time.sleep(5)


def environments_built(stack, seconds=1200):
    """Waits until every environment has its file system: the gateway builds what is missing at its start, new tasks of
    such an environment wait meanwhile (GW-I-745), and a build keeps the disk busy. A measurement begins after it."""
    import time
    deadline = time.monotonic() + seconds
    while True:
        states = {item["name"]: item["rootfs"] for item in
                  stack.request("/api/v1/admin/sandbox-backend")["environments"]}
        if states and all(state == "ready" for state in states.values()):
            return states
        assert "failed" not in states.values() and time.monotonic() < deadline, states
        time.sleep(2)


def recreate_gateway(stack):
    """An upgrade's recreate of the gateway, then a fresh sign-in."""
    compose.command(stack.configuration + ["up", "-d", "--no-build", "--force-recreate", "--wait", "--wait-timeout",
                                           "120", "gateway"], stack.env, timeout=240)
    stack.client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor())
    stack.request("/api/v1/auth/login", {"email": "firecracker@example.invalid",
                                         "password": stack.env["TQA_STACK_PASSWORD"]})


def move_kernel(stack, away):
    """Takes the guest kernel away from where the gateway's microVMs look for it (or puts it back), as the
    installation's uid, so the next start can't connect them."""
    kernel = stack.directory / "storage" / "kernel"
    source, target = (kernel / "vmlinux", kernel / "vmlinux.away") if away else (kernel / "vmlinux.away",
                                                                               kernel / "vmlinux")
    compose.command(["docker", "run", "--rm", "--network", "none", "--user", "1000:1000", "--mount",
                     "type=bind,source={0},target={0}".format(kernel), "busybox:latest", "mv", str(source),
                     str(target)], stack.env, timeout=60)


def beside(stack):
    """GW-I-405: Docker and microVM sandboxes side by side in one installation (ADR-0006's amendment of 29 Nov 2026),
    through the public API: the gateway makes the microVMs' network and builds their root filesystem itself; a Docker
    task and a microVM task run at once, each where its workspace runs; a recreated gateway keeps both sandboxes (no
    sweep takes the other backend's), and both tasks run again."""
    stack.sign_in()
    ready = stack.request("/readyz?detail=1")
    assert ready["ready"] is True and ready["sandbox"]["backend"] == "docker", ready
    view = stack.request("/api/v1/admin/sandbox-backend")
    assert view["docker"] == {"ready": True, "reason": None}, view
    assert view["firecracker"] == {"ready": True, "reason": None}, view
    network = json.loads(compose.command(["docker", "network", "inspect", stack.vm_network()], stack.env,
                                         capture=True).stdout)[0]
    assert network["Internal"] is True and "tqa.vm_subnet" in network["Labels"], network["Labels"]
    host_kernel = subprocess.run(["uname", "-r"], capture_output=True, text=True, check=True).stdout.strip()
    # A Docker task first: its workspace was made before microVMs were chosen.
    docker_task = stack.request("/api/v1/conversations", {"title": "In Docker", "model_route": "local"})["id"]
    assert turn(stack, docker_task, 1) == host_kernel, "the Docker task ran on the host kernel"
    assert stack.vm_hosts() == [], "no microVM for a Docker task"
    # MicroVMs chosen: the gateway builds every environment's root filesystem, then a new task runs in a microVM.
    chosen = stack.request("/api/v1/admin/sandbox-backend", {"default": "firecracker", "version": view["version"]},
                           method="PUT")
    assert chosen["default"] == "firecracker", chosen
    built = backend_view(stack)
    assert built["environments"] and all(item["rootfs"] == "ready" for item in built["environments"]), built
    vm_task = stack.request("/api/v1/conversations", {"title": "In a microVM", "model_route": "local"})["id"]
    assert turn(stack, vm_task, 1).startswith("6.18"), "the microVM task ran on the guest kernel"
    hosts = stack.vm_hosts()
    assert len(hosts) == 1, hosts
    listing = stack.request("/api/v1/admin/sandboxes")
    kinds = sorted(item["backend"] for item in listing["items"])
    assert kinds == ["docker", "firecracker"], listing["items"]
    # A recreated gateway (an upgrade's): it joins the microVM network again at its address, and neither backend's
    # sweep takes the other's sandboxes.
    recreate_gateway(stack)
    assert stack.vm_hosts() == hosts, "the microVM survived the gateway's restart"
    after = sorted(item["backend"] for item in stack.request("/api/v1/admin/sandboxes")["items"])
    assert after == ["docker", "firecracker"], after
    assert turn(stack, docker_task, 2) == host_kernel, "the Docker task ran again on the host kernel"
    assert turn(stack, vm_task, 2).startswith("6.18"), "the microVM task ran again in its microVM"
    # MicroVMs unavailable at a start (the guest kernel gone): the gateway runs Docker's sandboxes and says why; the
    # running microVM and its record are kept, unknown rather than gone, so nothing starts a second one on its image.
    move_kernel(stack, away=True)
    recreate_gateway(stack)
    unready = stack.request("/api/v1/admin/sandbox-backend")
    assert unready["firecracker"] == {"ready": False, "reason": "kernel"}, unready["firecracker"]
    assert stack.vm_hosts() == hosts, "the microVM kept running while its engine was unavailable"
    kept = sorted(item["backend"] for item in stack.request("/api/v1/admin/sandboxes")["items"])
    assert kept == ["docker", "firecracker"], kept
    assert turn(stack, docker_task, 3) == host_kernel, "Docker's sandboxes ran while microVMs were unavailable"
    # The kernel back: the next start finds the microVM again, keeps it, and its task runs on.
    move_kernel(stack, away=False)
    recreate_gateway(stack)
    assert stack.request("/api/v1/admin/sandbox-backend")["firecracker"]["ready"] is True
    assert stack.vm_hosts() == hosts, "the microVM was found again, not replaced"
    assert turn(stack, vm_task, 3).startswith("6.18"), "the microVM task ran on once its engine was back"
    print("GW-I-405: a Docker task and a microVM task ran side by side, and again after the gateway was recreated; "
          "with microVMs unavailable the microVM was kept and Docker ran on, and once back the microVM task ran on",
          flush=True)


def repinned(text, name, image):
    """gateway.toml with the built-in `name` pinned to `image` in `[runtime.builtin_images]` (compose.pins_toml's
    lines), as an upgrade to a release with a newer build of that environment's image pins it."""
    pattern = re.compile(r'^({} = )"sha256:[0-9a-f]{{64}}"$'.format(re.escape(name)), re.M)
    updated, count = pattern.subn(lambda match: match.group(1) + json.dumps(image), text)
    if count != 1:
        raise ValueError("gateway.toml pins {} {} times, not once".format(name, count))
    return updated


def edit_as_owner(stack, name, change):
    """Rewrites the installation's file `name` with `change(text)`, as the installation's uid (1000 in its containers),
    who owns it once the stack is up: read and written from a container, the file keeping its owner and mode."""
    mount = "type=bind,source={},target=/install".format(stack.directory)
    owner = ["docker", "run", "--rm", "--network", "none", "--user", "1000:1000", "--mount", mount, compose.TOYBOX]
    text = compose.command(owner + ["cat", "/install/" + name], stack.env, capture=True).stdout
    compose.command(owner + ["sh", "-c", 'printf "%s" "$1" > "/install/$2"', "sh", change(text), name], stack.env)


def newer_build(stack, image):
    """A newer build of `image`, as its ID: the same image with one more label (its own labels kept, the built-in's
    among them). Built with no network from a context of its own, and declared built for the image guard; the caller
    removes it."""
    context = stack.directory.parent / "newer-build"
    context.mkdir()
    base = "tqa-gw-i-407-base:" + secrets.token_hex(6)
    compose.command(["docker", "image", "tag", image, base], stack.env)
    try:
        (context / "Dockerfile").write_text("FROM {}\nLABEL org.tensorquay.test.newer-build=\"{}\"\n".format(
            base, secrets.token_hex(8)))
        built = compose.command(["docker", "build", "-q", "--network", "none", "-t", base + "-newer", str(context)],
                                stack.env, capture=True, timeout=300).stdout.strip()
    finally:
        compose.command(["docker", "image", "rm", base], stack.env)
    newer = image_id(built, stack.env)
    # The gateway exports it to build its root filesystem: a container on the stack's network the sandbox image guard
    # (`compose.retire`) counts, so the suite declares the image built.
    declared = [image for image in stack.env.get("TQA_BUILT_IMAGES", "").split(",") if image]
    stack.env["TQA_BUILT_IMAGES"] = ",".join(sorted(set(declared) | {newer}))
    return newer, base + "-newer"


def template_image(stack, name):
    """The environment `name`'s image ID as the gateway registered it."""
    templates = stack.request("/api/v1/admin/templates")["items"]
    [template] = [item for item in templates if item["name"] == name]
    return "sha256:" + (template["image_id"] or "").removeprefix("sha256:")


def rootfs_states(stack, name, seconds=1500, unstarted=180):
    """The environment `name`'s root filesystem states as the backend view reports them, read every 5 s until it is
    ready or failed, or the time is up (a Workstation's build takes minutes). A state that hasn't changed from its first
    one in `unstarted` seconds ends it too: no build was started (18.3.0's case, where it stayed missing)."""
    import time
    start = time.monotonic()
    seen = []
    while time.monotonic() < start + seconds:
        environments = stack.request("/api/v1/admin/sandbox-backend")["environments"]
        state = next((item["rootfs"] for item in environments if item["name"] == name), "absent")
        if not seen or seen[-1] != state:
            seen.append(state)
        if state in ("ready", "failed") or (len(seen) == 1 and time.monotonic() > start + unstarted):
            break
        time.sleep(5)
    return seen


def rootfs_after_upgrade(stack):
    """GW-I-407 (#204, 18.3.1): with microVMs chosen for new workspaces, an upgrade that moves a built-in environment to
    a newer build of its image gets that image's root filesystem built at the gateway's start, with no Build them now
    (on 18.3.0 the start's pass read the old pins while the built-ins' registration moved them, and Workstation's
    stayed missing). The case never asks for a build: the gateway starts each one itself."""
    stack.sign_in()
    view = stack.request("/api/v1/admin/sandbox-backend")
    assert view["firecracker"] == {"ready": True, "reason": None}, view
    chosen = stack.request("/api/v1/admin/sandbox-backend", {"default": "firecracker", "version": view["version"]},
                           method="PUT")
    assert chosen["default"] == "firecracker", chosen
    built = backend_view(stack)
    names = sorted(item["name"] for item in built["environments"])
    assert "workstation" in names and all(item["rootfs"] == "ready" for item in built["environments"]), built
    old = template_image(stack, "workstation")
    newer, tag = newer_build(stack, old)
    try:
        assert newer != old, "the newer build has an ID of its own"
        edit_as_owner(stack, "gateway.toml", lambda text: repinned(text, "workstation", newer))
        recreate_gateway(stack)
        seen = rootfs_states(stack, "workstation")
        assert template_image(stack, "workstation") == newer, "the gateway moved Workstation to the newer build"
        assert seen[-1] == "ready", "Workstation's root filesystem after the upgrade went {}".format(" -> ".join(seen))
        assert all(item["rootfs"] == "ready" for item in stack.request("/api/v1/admin/sandbox-backend")["environments"])
        task = stack.request("/api/v1/conversations", {"title": "After the upgrade", "model_route": "local",
                                                       "template": "workstation"})["id"]
        assert turn(stack, task, 1).startswith("6.18"), "a Workstation task ran in a microVM after the upgrade"
    finally:
        compose.command(["docker", "image", "rm", "--force", tag], stack.env)
    print("GW-I-407: after an upgrade moved Workstation to a newer build, its microVM root filesystem went {} with no "
          "Build them now, and a Workstation task ran in a microVM".format(" -> ".join(seen)), flush=True)


CASES = {"smoke": (SMOKE, smoke), "oom": (OOM, oom), "start-failure": (START_FAILURE, start_failure),
         "beside": (BESIDE, beside), "rootfs-after-upgrade": (BESIDE, rootfs_after_upgrade)}
# Cases that run with Docker as the configured backend and microVMs beside it.
BESIDE_CASES = {"beside", "rootfs-after-upgrade"}


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in CASES:
        raise SystemExit("usage: stack.py {" + ",".join(CASES) + "}")
    scenario, check = CASES[sys.argv[1]]
    if sys.argv[1] in BESIDE_CASES:
        # Both tasks keep their sandboxes through the root filesystem's build and the restart.
        run(sys.argv[1], scenario, check, sandbox_settings="idle_seconds=3600\n", beside=True)
    else:
        run(sys.argv[1], scenario, check)


if __name__ == "__main__":
    main()
