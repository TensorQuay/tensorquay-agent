"""The one-command install (deploy/install.sh): asks three things, writes what the install guide's steps make by hand
(deploy/README.md, steps 0 to 3), starts the stack and creates the first administrator. Python 3 standard library only;
deploy/install.sh checks the Docker versions and hands over. INST-U-001 tests it without Docker.

Exit status: 0 ready; 2 a refused answer or an existing installation (nothing written); 3 a step failed (files written
so far stay); 4 ready, but the first administrator couldn't be created."""
import argparse
import datetime
import getpass
import io as text_io
import ipaddress
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent))
import install_files  # noqa: E402
import install_progress  # noqa: E402
import shell  # noqa: E402
# In shell.py, not here: deploy/install.sh runs this file as __main__ and microvms.py imports it again as `install`, so
# classes defined here would be two classes and its refusals a traceback (5 Dec 2026).
from shell import InputEnded, Refused, StepFailed  # noqa: E402

REPOSITORY = Path(__file__).resolve().parents[2]
TOYBOX = "tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7"
DEFAULT_PORT = 8080
DEFAULT_CONTEXT = 32768
READY_SECONDS = 180
# The release's images in one step: with Workstation (the default, INST-U-004) about 3.3 GB more, so a slow line gets
# four hours, not one.
PULL_SECONDS = 4 * 3600
PROBE_SECONDS = 60
FAKE_IMAGE = "tqa-fake-model:local"
# What an installation this installer started and hasn't finished says about itself (its answers), beside its files.
# It goes once the administrator exists, so a finished installation is step 2's files exactly, as one made by hand is.
UNFINISHED = ".install-unfinished"
# The gateway's words when its bound on the database migrations ended the start (INST-U-009): what was applied is kept,
# and the next start goes on from there.
MIGRATIONS_CUT = "a start-up step timed out (step database migrations)"
# The database is in Docker's volume, not in the folder: the words never send anyone to the folder for it.
MIGRATIONS_AGAIN = ("The database's set-up didn't finish in time, often on a busy or slow disk; what it did is kept. "
                    "Run deploy/install.sh again{1}: it goes on from where it stopped (more than once if it stops "
                    "again).")
FILES_STAY = ("The files stay in {}. Once the cause is fixed, run deploy/install.sh again{}: it does what is left and "
              "creates the administrator, keeping the answers given.")
CONTAINER_UID = 1000
BOOTSTRAP_TRIES = 3
DEFAULT_POOL = ipaddress.ip_network("10.213.0.0/16")
ADDRESS_HELP = ("Use http://localhost:8080 (this computer; any free port from 1024) or the https:// address your TLS "
                "proxy serves, such as https://agent.example.org.")
UPGRADE = ("The installer doesn't upgrade an installation: an upgrade moves the database and the images at once, so "
           "follow \"Upgrading to a new release\" in deploy/README.md, which backs up the database first.")
OLLAMA_LISTEN = ("Ollama listens on 127.0.0.1 only unless it is started with OLLAMA_HOST=0.0.0.0:11434, which also "
                 "opens it to your network")
STRICT_FIX = ("  With strict tools the server dropped the line break from a tool's text. Fix: in Settings › Models, "
              "set Strict tool schemas to Never on the route local, then check again.")


class Address:
    def __init__(self, origin, port, https):
        self.origin, self.port, self.https = origin, port, https


# ---- The questions' checks -------------------------------------------------------------------------------------------

def check_address(text, port_free, port=None):
    """Where people open it: http://localhost:PORT, or an https:// origin served from a local port behind a proxy."""
    text = text.strip() or "http://localhost:{}".format(port or DEFAULT_PORT)
    if "://" not in text:
        raise Refused("That isn't an address. " + ADDRESS_HELP)
    parts = urllib.parse.urlsplit(text)
    try:
        url_port = parts.port
    except ValueError:
        raise Refused("That port isn't a port number. " + ADDRESS_HELP) from None
    if (parts.scheme not in ("http", "https") or not parts.hostname or parts.username or parts.password
            or parts.path not in ("", "/") or parts.query or parts.fragment):
        raise Refused("Give the address alone, with no path. " + ADDRESS_HELP)
    if parts.scheme == "http":
        if parts.hostname != "localhost":
            raise Refused("An http:// address is for this computer only. " + ADDRESS_HELP)
        if url_port is None or not 1024 <= url_port <= 65535:
            raise Refused("Give http://localhost a port from 1024 to 65535. " + ADDRESS_HELP)
        if port is not None and port != url_port:
            raise Refused("--port {} isn't the address's port {}. ".format(port, url_port) + ADDRESS_HELP)
        local, origin = url_port, "http://localhost:{}".format(url_port)
    else:
        local = port or DEFAULT_PORT
        if not 1024 <= local <= 65535:
            raise Refused("--port must be from 1024 to 65535.")
        origin = "https://" + parts.hostname.lower() + (":{}".format(url_port) if url_port else "")
    if not port_free(local):
        raise Refused("Port {} is already in use on this computer. Choose another (with --port for an https:// "
                      "address).".format(local))
    return Address(origin, local, parts.scheme == "https")


def check_model_url(text):
    text = text.strip()
    parts = urllib.parse.urlsplit(text)
    if parts.scheme not in ("http", "https") or not parts.hostname or re.search(r"\s", text):
        raise Refused("Give the server's chat-completions address with http:// or https://, such as "
                      "https://models.example/v1 or http://host.docker.internal:8000/v1.")
    return text


def loopback(url):
    """A loopback address: from the gateway's container it names the container itself, never this computer."""
    host = (urllib.parse.urlsplit(url).hostname or "").rstrip(".").lower()
    if host == "localhost" or host.endswith(".localhost"):
        return True
    try:
        address = ipaddress.ip_address(host)
    except ValueError:
        return False
    return address.is_loopback or address.is_unspecified


def check_reachable_url(text, platform, network_address):
    """check_model_url, refusing a loopback address with the address that reaches this computer instead: the gateway
    calls the model server from its own container, where localhost is the container (the newcomer's first answer for
    a server on this computer, such as Ollama's http://localhost:11434/v1)."""
    url = check_model_url(text)
    if not loopback(url):
        return url
    parts = urllib.parse.urlsplit(url)
    rest = (":{}".format(parts.port) if parts.port else "") + parts.path
    lead = "Here {} would be the gateway's own container, not this computer.".format(parts.hostname)
    if platform == "darwin":
        raise Refused(lead + " With Docker Desktop, this computer is host.docker.internal: {}://host.docker.internal{}"
                      .format(parts.scheme, rest))
    where = ("{}://{}{}".format(parts.scheme, network_address, rest) if network_address else
             "its address on your network, with the same port (hostname -I shows it)")
    raise Refused(lead + " Use this computer's network address instead: {}. The model server must listen on that "
                         "address: {}.".format(where, OLLAMA_LISTEN))


def is_local(url):
    """A server on this computer or the owner's network, as the gateway tells it (a local route's check)."""
    host = (urllib.parse.urlsplit(url).hostname or "").rstrip(".").lower()
    if host in ("localhost", "host.docker.internal") or host.endswith((".localhost", ".local", ".internal")):
        return True
    try:
        return not ipaddress.ip_address(host).is_global
    except ValueError:
        return "." not in host


def check_model_name(text):
    text = text.strip()
    if not text or "\n" in text or "\r" in text or len(text) > 200:
        raise Refused("Give the model's name as the server knows it, on one line.")
    return text


def check_context(text):
    text = text.strip()
    if not text:
        return DEFAULT_CONTEXT
    if not text.isdigit() or not 1024 <= int(text) <= 10_000_000:
        raise Refused("Give the model's context in tokens as the server sets it, such as 32768.")
    return int(text)


def check_key_file(text, repository):
    path = Path(text.strip()).expanduser().resolve()
    if path.is_relative_to(Path(repository).resolve()):
        raise Refused("Keep the key file outside this checkout.")
    if not path.is_file():
        raise Refused("{} doesn't exist.".format(path))
    info = path.stat()
    if info.st_mode & 0o777 != 0o600:
        raise Refused("{} must be private: chmod 600 {}".format(path, shlex.quote(str(path))))
    if info.st_size > install_files.KEY_FILE_BYTES:
        raise Refused("{} is larger than 8192 bytes; it holds the key alone.".format(path))
    if not path.read_text().rstrip("\r\n"):
        raise Refused("{} is empty.".format(path))
    return path


def check_email(text):
    text = text.strip()
    if not re.fullmatch(r"[^@\s]+@[^@\s.]+(\.[^@\s.]+)+", text):
        raise Refused("Give an email address, such as ana@example.org.")
    return text


def check_password(text):
    if len(text) < 12:
        raise Refused("The password needs 12 characters or more.")
    return text


# ---- The command line ------------------------------------------------------------------------------------------------

def parse(argv):
    parser = argparse.ArgumentParser(
        prog="deploy/install.sh", allow_abbrev=False,
        description="Install TensorQuay Agent on this computer from a release checkout: it asks where people will "
                    "open it, which model server to use (or none, for a first try) and who the first administrator "
                    "is, then pulls the release's images, starts it and creates that administrator.")
    add = parser.add_argument
    add("--yes", action="store_true", help="take every default and ask nothing; the administrator must be given")
    add("--address", help="where people open it: http://localhost:PORT or an https:// address behind your proxy")
    add("--model-url", help="the model server's chat-completions address")
    add("--model", help="the model's name on that server")
    add("--key-file", help="a mode 0600 file holding the server's key")
    add("--context", help="the model's context in tokens (a local server; default 32768)")
    add("--fake-model", action="store_true", help="the scripted test model, pulled with the release, instead of a model server")
    add("--admin-email", help="the first administrator's email")
    add("--admin-password-file", help="a file holding the first administrator's password (never the password itself)")
    add("--workstation", action="store_true",
        help="pull the Workstation environment (the default; kept so earlier commands still work)")
    add("--no-workstation", action="store_true",
        help="Minimal only: skip the Workstation environment (about 3.3 GB), for a small disk")
    add("--desktop", action="store_true", help="also pull the Desktop environment (it includes Workstation)")
    add("--microvms", action="store_true",
        help="also add microVMs beside Docker (amd64 with KVM): the release's VM host image and a guest kernel built "
             "here, as deploy/microvms.sh does; exit 5 when the installation is ready but microVMs couldn't be added")
    add("--install-dir", help="where the installation goes (default ~/.local/share/tensorquay)")
    add("--name", help="a second installation's own name (its Compose project)")
    add("--port", type=int, help="the local port the gateway listens on")
    add("--network-pool", help="a second installation's sandbox network pool, such as 10.214.0.0/16")
    add("--dry-run", action="store_true", help="ask and check, then say what it would write and run")
    add("--keys-readable-by-uid-1000", action="store_true",
        help="go on when rootful Docker hands the installation's keys to this computer's uid 1000, another account")
    add("--upgrade", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.no_workstation and (args.workstation or args.desktop):
        parser.error("--no-workstation can't go with --workstation or --desktop (Desktop includes Workstation)")
    return args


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


class MigrationsCut(StepFailed):
    """The start ended at the gateway's bound on the database migrations: nothing to fix, run it again (INST-U-009)."""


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


def default_install_dir():
    data = os.environ.get("XDG_DATA_HOME") or str(Path.home() / ".local" / "share")
    return Path(data) / "tensorquay"


# ---- The host --------------------------------------------------------------------------------------------------------

class TerminalIO:
    def ask(self, prompt):
        try:
            return input(prompt + " ")
        except EOFError:
            print(flush=True)  # the prompt's line ends, so the words that follow begin on their own
            raise InputEnded from None

    def secret(self, prompt):
        try:
            return getpass.getpass(prompt + " ")
        except EOFError:
            print(flush=True)
            raise InputEnded from None

    def say(self, line):
        print(line, flush=True)


class HostSystem:
    """The real commands and HTTP calls, from the repository root; the HTTP session keeps its cookie."""

    def __init__(self, repository):
        self.repository = repository
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor())

    def run(self, args, *, env=None, capture=False, timeout=None):
        try:
            done = subprocess.run(args, cwd=self.repository, env=env, capture_output=True, text=True,
                                  timeout=timeout or 120)
        except subprocess.TimeoutExpired as error:
            raise shell.CommandFailed(args, -1, "timed out after {} s".format(error.timeout)) from None
        except OSError as error:
            raise shell.CommandFailed(args, -1, str(error)) from None
        if done.returncode != 0:
            raise shell.CommandFailed(args, done.returncode, done.stderr)
        return done.stdout

    def run_watching(self, args, *, env=None, timeout=None, watch, every=5):
        return install_progress.run_watching(self.repository, args, env=env, timeout=timeout, watch=watch, every=every)

    def http(self, method, url, *, body=None, headers=None, timeout=None):
        request = urllib.request.Request(url, data=None if body is None else body.encode(), method=method,
                                         headers=dict(headers or {}))
        try:
            with self.opener.open(request, timeout=timeout or 10) as answer:
                status, data = answer.status, answer.read()
        except urllib.error.HTTPError as error:
            status, data = error.code, error.read()
        try:
            return status, json.loads(data) if data else None
        except ValueError:
            return status, None

    def platform(self):
        return sys.platform

    def network_address(self):
        """This computer's address on its network: the one its default route leaves from. Connecting a UDP socket
        only picks the route; nothing is sent."""
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
                probe.connect(("192.0.2.1", 9))
                address = probe.getsockname()[0]
        except OSError:
            return None
        return None if ipaddress.ip_address(address).is_loopback else address

    def port_free(self, port):
        with socket.socket() as probe:
            try:
                probe.bind(("127.0.0.1", port))
            except OSError:
                return False
        return True

    def sleep(self, seconds):
        time.sleep(seconds)

    def uid(self):
        return os.getuid()

    def account(self, uid):
        """The name of this computer's account with `uid`, or None when there is none."""
        try:
            return pwd.getpwuid(uid).pw_name
        except KeyError:
            return None


# ---- The install -----------------------------------------------------------------------------------------------------

class Installer:
    def __init__(self, args, io, system, repository):
        self.args, self.io, self.system, self.repository = args, io, system, Path(repository)
        self.install_dir = Path(args.install_dir or default_install_dir()).expanduser().absolute()
        self.compose_env = self.install_dir / "compose.env"
        self.unfinished = self.install_dir / UNFINISHED
        self.secrets_env = {}
        self.extra = ()
        self.email, self.password = None, None
        # Whether --admin-password-file came from the mark of an earlier run (INST-U-008), not from this run's flags.
        self.kept_password_file = False
        self.model_url = None

    # One answer: from its flag (checked once), or asked until it passes; --yes takes the default.
    def answer(self, given, prompt, check, default=""):
        if given is not None:
            return check(given)
        if self.args.yes:
            return check(default)
        while True:
            try:
                return check(self.io.ask(prompt))
            except Refused as refused:
                self.io.say(str(refused))

    def secret_answer(self, prompt, check):
        while True:
            try:
                return check(self.io.secret(prompt))
            except Refused as refused:
                self.io.say(str(refused))

    def compose(self, *more):
        return ["docker", "compose", "--env-file", str(self.compose_env), "-f", "deploy/compose/docker.yml", *more]

    def left_unfinished(self):
        """The answers of an installation this installer started here and didn't finish, or None. One made by hand,
        or one this installer finished, has no such file: it is never touched."""
        if not (self.unfinished.is_file() and self.compose_env.is_file()):
            return None
        try:
            state = json.loads(self.unfinished.read_text())
        except (OSError, ValueError):
            return None
        keys = {"origin", "port", "https", "fake", "name"}
        return state if isinstance(state, dict) and keys <= state.keys() else None

    def refuse_existing(self):
        if self.compose_env.exists():
            port = DEFAULT_PORT
            match = re.search(r"^TQA_HTTP_PORT=(\d+)$", self.compose_env.read_text(), re.M)
            if match:
                port = int(match[1])
            raise Refused(
                "There is already an installation in {dir}, at http://localhost:{port}. The installer never changes "
                "one. To upgrade it, follow \"Upgrading to a new release\" in deploy/README.md: a backup, "
                "deploy/pull-images.sh for the new release, then the same up line. To remove the stack and keep its "
                "files: {down}".format(
                    dir=self.install_dir, port=port, down=" ".join(self.compose("down"))))
        if self.install_dir.exists():
            empty = not any(self.install_dir.iterdir())
            raise Refused("{} is already there{}. The installer makes its own folder: choose another with "
                          "--install-dir.".format(self.install_dir, " (empty)" if empty else " and isn't empty"))

    def gather(self):
        args = self.args
        if self.install_dir.is_relative_to(self.repository.resolve()):
            raise Refused("Keep the installation outside this checkout (--install-dir).")
        if args.yes and not (args.admin_email and args.admin_password_file):
            raise Refused("With --yes, give the first administrator with --admin-email and --admin-password-file.")
        if args.name is not None:
            if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,62}", args.name):
                raise Refused("--name takes lower-case letters, digits, - and _, such as tensorquay-staging.")
            if args.network_pool is None:
                raise Refused("A second installation needs its own sandbox network pool: add --network-pool with one "
                              "nothing else uses, such as 10.214.0.0/16 (the install guide's Sandbox networks).")
        if args.network_pool is not None:
            try:
                pool = ipaddress.ip_network(args.network_pool)
            except ValueError:
                raise Refused("--network-pool takes an IPv4 network, such as 10.214.0.0/16.") from None
            if pool.version != 4 or not 8 <= pool.prefixlen <= 24 or pool.overlaps(DEFAULT_POOL):
                raise Refused("--network-pool takes an IPv4 network from /8 to /24 that isn't the first "
                              "installation's 10.213.0.0/16, such as 10.214.0.0/16.")
        self.address = self.answer(
            args.address, "Where will people open TensorQuay Agent? [http://localhost:{}]".format(
                args.port or DEFAULT_PORT),
            lambda text: check_address(text, self.system.port_free, args.port))
        self.fake = args.fake_model or (args.model_url is None and args.yes)
        if not self.fake:
            url = self.answer(args.model_url, "Which model server? Its chat-completions address, or Enter for the "
                                              "test model:", lambda text: "" if not text.strip() else
                              check_reachable_url(text, self.system.platform(), self.system.network_address()))
            self.fake = not url
        self.key_file = None
        if self.fake:
            self.model_url = "http://{}:8080/v1".format(self.fake_name())
            self.model, self.context = "fixture", DEFAULT_CONTEXT
        else:
            self.model_url = url
            self.model = self.answer(args.model, "  Model name:", check_model_name)
            self.key_file = self.answer(args.key_file, "  Key file (0600), or Enter if the server needs none:",
                                        lambda text: None if not text.strip() else
                                        check_key_file(text, self.repository))
            self.context = DEFAULT_CONTEXT
            if is_local(url) or args.context is not None:
                self.context = self.answer(args.context, "  Context window in tokens [32768]:", check_context)
        self.email, self.password = self.administrator()

    def fake_name(self):
        return "tqa-fake-model" + ("-" + self.args.name if self.args.name else "")

    def control_network(self):
        return (self.args.name or "tqa") + "_control"

    def detect(self):
        """The socket the gateway mounts and its group, as step 1's block finds them: a rootless daemon's own socket,
        or the root daemon's /var/run/docker.sock, whose group (docker, on a Linux host) the gateway must join."""
        found = {}
        options = self.step("Asking Docker how it runs", ["docker", "info", "--format", "{{.SecurityOptions}}"], 120)
        source = "/var/run/docker.sock"
        if "name=rootless" in options:
            runtime = os.environ.get("XDG_RUNTIME_DIR") or "/run/user/{}".format(os.getuid())
            source = found["TQA_DOCKER_SOCKET"] = runtime + "/docker.sock"
        # Step 1's own line: the group of the socket, mounted where the gateway sees it.
        found["TQA_DOCKER_GID"] = self.step("Reading the Docker socket's group", [
            "docker", "run", "--rm", "--network", "none", "--mount",
            "type=bind,source={},target=/var/run/docker.sock,readonly".format(source),
            TOYBOX, "stat", "-c", "%g", "/var/run/docker.sock"], 300).strip()
        return found

    def pulls_workstation(self):
        """Workstation by default (INST-U-004): a new installation's agent has its data libraries and a browser from the
        first task; --no-workstation keeps Minimal only. A second installation (--name) pulls it only when asked
        (--workstation or --desktop): its tag, tqa-runtime:workstation, is the host's, and the installations already
        here would take the moved tag as their Workstation at their next start."""
        return self.args.workstation or self.args.desktop or not (self.args.no_workstation or self.args.name)

    def pull_command(self):
        command = [str(self.repository / "deploy" / "pull-images.sh")]
        if self.pulls_workstation():
            command.append("--workstation")
        if self.args.desktop:
            command.append("--desktop")
        if self.fake:
            # The test model is a published image too (REL-U-014): a first try builds nothing on the host.
            command.append("--fake-model")
        return command

    def step(self, name, args, timeout, *, pull=False, watch=None):
        """Runs one step's command; a pull (`pull`) is tried once more when the registry timed out (REL-U-018);
        `watch` is called every few seconds while it runs."""
        try:
            if watch is not None:
                return self.system.run_watching(args, env=commands_environment(), timeout=timeout, watch=watch)
            if pull:
                return shell.run_pull(self.system, self.io, args, env=commands_environment(), capture=True,
                                      timeout=timeout)
            return self.system.run(args, env=commands_environment(), capture=True, timeout=timeout)
        except subprocess.CalledProcessError as error:
            report = text_io.StringIO()
            shell.command_failure(args, self.secrets_env, error, file=report, extra=self.extra)
            raise StepFailed(name + " failed.\n" + report.getvalue().rstrip()) from None

    def environment(self, images, detected, key_file):
        env = {
            "TQA_INSTALL_DIR": str(self.install_dir), "TQA_PROVIDER_KEY_FILE": str(key_file),
            "TQA_MODEL_BASE_URL": self.model_url, "TQA_MODEL": self.model, "TQA_MODEL_CONTEXT": str(self.context),
            "TQA_HTTP_PORT": str(self.address.port), "TQA_PUBLIC_ORIGIN": self.address.origin, **images, **detected,
        }
        if self.args.name:
            env.update(COMPOSE_PROJECT_NAME=self.args.name, TQA_GATEWAY_CONTAINER="tqa-gateway-" + self.args.name,
                       TQA_SANDBOX_NETWORK="tqa-sandboxes-" + self.args.name)
        return env

    def write_files(self, images, detected):
        try:
            with tempfile.TemporaryDirectory(prefix="tqa-install-") as scratch:
                key_file = self.key_file
                if key_file is None:
                    # A server that needs no key still gets a placeholder (step 1's rule); it lives only for this write.
                    key_file = Path(scratch) / "model-key"
                    key_file.write_text("local\n")
                    key_file.chmod(0o600)
                install_files.create(self.environment(images, detected, key_file), self.repository)
        except (OSError, SystemExit) as error:
            # The folder didn't exist before (refuse_existing, and create's own exist_ok=False): a half-made one is
            # this run's, and goes, so a rerun starts clean instead of finding a folder "that isn't empty".
            if isinstance(error, FileExistsError):
                raise Refused("{} appeared while installing; nothing was written.".format(self.install_dir)) from None
            shutil.rmtree(self.install_dir, ignore_errors=True)
            raise StepFailed("Writing the installation's files failed: {}".format(
                error if isinstance(error, SystemExit) else error.strerror or error)) from None
        # The administrator as it was given: the email, and the password file's full path, never the password
        # (INST-U-008), so the rerun the installer prints finishes without asking again.
        # Only a regular file is kept: a pipe (--admin-password-file <(pass show x)) can't be read again, and a rerun
        # asks for the password instead.
        password_file = self.args.admin_password_file
        kept_file = None
        if password_file:
            path = Path(password_file).expanduser()
            try:
                if stat.S_ISREG(path.stat().st_mode):
                    kept_file = str(path.resolve())
            except OSError:
                pass
        self.unfinished.write_text(json.dumps({
            "origin": self.address.origin, "port": self.address.port, "https": self.address.https,
            "fake": self.fake, "name": self.args.name, "admin_email": self.email,
            "admin_password_file": kept_file}) + "\n")
        self.unfinished.chmod(0o600)
        if self.args.network_pool:
            with (self.install_dir / "gateway.toml").open("a") as toml:
                toml.write('[sandbox.network_pool]\ncidr = "{}"\nprefix = 29\n'.format(self.args.network_pool))
        for line in self.compose_env.read_text().splitlines():
            name, _, value = line.partition("=")
            if name in shell.SECRET_NAMES:
                self.secrets_env[name] = value

    def run(self):
        args = self.args
        if args.upgrade:
            raise Refused(UPGRADE)
        state = self.left_unfinished()
        if state is not None:
            return self.finish(state)
        self.refuse_existing()
        self.gather()
        detected = self.detect()
        self.warn_shared_owner(detected)
        if args.microvms:
            # Before anything is written: amd64, and KVM granted (the one root step, said in full when missing).
            self.microvms().host()
        if args.dry_run:
            self.io.say("Would write in {}: install.key, secrets.toml, models.toml, gateway.toml, compose.env and "
                        "storage/.".format(self.install_dir))
            self.io.say("Would run: " + " ".join(self.pull_command()) + ", " + " ".join(
                self.compose("up", "-d", "--no-build", "--wait")) + ".")
            if args.microvms:
                self.io.say("Would then add microVMs beside Docker, as deploy/microvms.sh does.")
            return 0
        self.io.say("Pulling the release's images (a few minutes)…")
        exports = self.step("Pulling the images", self.pull_command(), PULL_SECONDS)
        images = dict(re.findall(r"^export (TQA_(?:RUNTIME|GATEWAY|WEB)_IMAGE)='([^']+)'$", exports, re.M))
        if len(images) != 3:
            raise StepFailed("Pulling the images failed: deploy/pull-images.sh printed no image lines.")
        self.write_files(images, detected)
        self.io.say("Created {}.".format(self.install_dir))
        self.name_other_workstation()
        return self.start(images)

    def warn_shared_owner(self, detected):
        """Rootful Docker: the gateway's account inside its container is uid 1000, and the installation's keys are
        handed to it on the host (the guide's step 2). When uid 1000 is another person's account on this computer,
        that person can then read them: said before anything is written, and the install stops unless told to go on."""
        if "TQA_DOCKER_SOCKET" in detected or self.system.uid() == CONTAINER_UID:
            return
        other = self.system.account(CONTAINER_UID)
        if other is None:
            return
        self.io.say("On this computer uid {uid} is the account {name}, not yours. Docker here runs as root, so the "
                    "installation's keys (install.key, secrets.toml and the database's storage) will belong to "
                    "{name}, who will be able to read them, and you won't without sudo. Rootless Docker keeps them "
                    "yours (deploy/README.md, \"Rootless Docker\").".format(uid=CONTAINER_UID, name=other))
        if self.args.keys_readable_by_uid_1000:
            return
        if self.args.yes or self.args.dry_run:
            raise Refused("Stopped before writing anything. To go on anyway, add --keys-readable-by-uid-1000.")
        if self.io.ask("Go on? [y/N]").strip().lower() not in ("y", "yes"):
            raise Refused("Stopped before writing anything.")

    def finish(self, state):
        """Finishes an installation this installer started here and left unfinished: its files and answers stay as
        they were; what is left of the start is done again (each step is safe to repeat) and the administrator is
        created unless one exists."""
        self.address = Address(state["origin"], int(state["port"]), bool(state["https"]))
        self.fake = bool(state["fake"])
        if state["name"] != self.args.name:
            self.args.name = state["name"]
        self.io.say("Finishing the installation an earlier run left unfinished in {}, with the answers it was given "
                    "({}).".format(self.install_dir, self.address.origin))
        # The administrator the first run was given, unless this run gives its own (INST-U-008); a mark an 18.5
        # installer wrote has neither, and the rerun asks as it did.
        kept_email = self.args.admin_email is None and bool(state.get("admin_email"))
        if kept_email:
            self.args.admin_email = state["admin_email"]
        if self.args.admin_password_file is None and state.get("admin_password_file"):
            self.args.admin_password_file = state["admin_password_file"]
            self.kept_password_file = True
        # Every answer taken from the mark is said; a password that wasn't kept is asked again.
        if kept_email and self.kept_password_file:
            kept = "the administrator {}, with the password in {}.".format(state["admin_email"],
                                                                         state["admin_password_file"])
        elif kept_email and self.args.admin_password_file is None:
            kept = "the administrator {}; the password isn't kept, so it is asked again.".format(state["admin_email"])
        elif kept_email:
            kept = "the administrator {}.".format(state["admin_email"])
        elif self.kept_password_file:
            kept = "the password in {}.".format(state["admin_password_file"])
        else:
            kept = None
        if kept:
            self.io.say("Kept from the first run: " + kept)
        for line in self.compose_env.read_text().splitlines():
            name, _, value = line.partition("=")
            if name in shell.SECRET_NAMES:
                self.secrets_env[name] = value
            if name == "TQA_MODEL_BASE_URL":
                self.model_url = value
        if self.args.dry_run:
            self.io.say("Would run: " + " ".join(self.compose("up", "-d", "--no-build", "--wait"))
                        + (", the test model" if self.fake else "") + ", then create the administrator.")
            return 0
        return self.start(self.images_written())

    def images_written(self):
        """The image lines this installation's files name: the gateway's and web's in compose.env, the runtime's in
        gateway.toml."""
        env = dict(line.partition("=")[::2] for line in self.compose_env.read_text().splitlines() if "=" in line)
        runtime = re.search(r'^image="([^"]+)"$', (self.install_dir / "gateway.toml").read_text(), re.M)
        images = {"TQA_GATEWAY_IMAGE": env.get("TQA_GATEWAY_IMAGE", ""), "TQA_WEB_IMAGE": env.get("TQA_WEB_IMAGE", ""),
                  "TQA_RUNTIME_IMAGE": runtime[1] if runtime else ""}
        if not all(images.values()):
            raise StepFailed("This installation's files don't name its images; remove {} and run the installer "
                             "again.".format(self.install_dir))
        return images

    def administrator(self):
        """The first administrator's email and password: from their flags, else asked."""
        args = self.args
        email = self.answer(args.admin_email, "First administrator's email:", check_email)
        if args.admin_password_file:
            try:
                text = Path(args.admin_password_file).expanduser().read_text()
            except OSError:
                if self.kept_password_file:
                    raise Refused("Can't read {}, the password file the first run was given. Give it again, or "
                                  "another, with --admin-password-file.".format(args.admin_password_file)) from None
                raise Refused("Can't read {}.".format(args.admin_password_file)) from None
            password = check_password(text.splitlines()[0] if text.splitlines() else "")
        else:
            password = self.secret_answer("Password (12 characters or more, not shown):", check_password)
        self.extra = (password,)
        return email, password

    def start_test_model(self):
        """The test model, which isn't one of the stack's services: it starts again with Docker, as the stack's
        containers do after a restart, and a rerun starts the one an earlier run made instead of a second."""
        name = self.fake_name()
        try:
            self.system.run(["docker", "container", "inspect", "--format", "{{.Id}}", name],
                            env=commands_environment(), capture=True, timeout=60)
        except subprocess.CalledProcessError:
            self.step("Starting the test model", ["docker", "run", "-d", "--restart", "unless-stopped", "--name",
                                                  name, "--network", self.control_network(), FAKE_IMAGE], 300)
            return
        self.step("Starting the test model", ["docker", "start", name], 300)

    def name_other_workstation(self):
        """The gateway takes a tqa-runtime:workstation already on the host as this installation's Workstation (the
        guide's "Which image an environment runs"). When this installation pulls none, that image is another build's:
        say which, and where to check it; for a second installation with none on the host, say how to add it. Read
        after the pull; when it pulled Workstation, the tag is already this release's image."""
        if self.pulls_workstation():
            return
        try:
            found = self.system.run(["docker", "image", "inspect", "--format", "{{.Id}}", "tqa-runtime:workstation"],
                                    env=commands_environment(), capture=True, timeout=60).strip()
        except subprocess.CalledProcessError:
            if self.args.name and not self.args.no_workstation:
                self.io.say("A second installation pulls the Workstation environment only with --workstation: its "
                            "image tag is shared by this computer's installations. This one has Minimal only (the "
                            "install guide's \"Two or more installations on one host\").")
            return
        self.io.say("This computer already has a Workstation image from another build ({}); this installation will "
                    "offer it as its Workstation environment. Before the first task, check it in Settings › "
                    "Environments (the install guide's \"Which image an environment runs\").".format(found[:19]))

    def start(self, images):
        if not images["TQA_RUNTIME_IMAGE"].startswith("sha256:"):
            self.step("Pulling the runtime image", ["docker", "pull", images["TQA_RUNTIME_IMAGE"]], 3600, pull=True)
        self.step("Giving the container account its files", [
            "docker", "run", "--rm", "--network", "none", "--user", "0:0", "--mount",
            "type=bind,source={},target=/install".format(self.install_dir), TOYBOX,
            "chown", "-R", "1000:1000", "/install/storage", "/install/install.key", "/install/secrets.toml"], 300)
        gateway = images["TQA_GATEWAY_IMAGE"]
        if not (gateway.startswith("sha256:") or gateway.endswith(":local")):
            self.step("Pulling the gateway and web images", self.compose("pull", "gateway", "web"), 3600, pull=True)
        self.io.say("Starting…")
        started = time.monotonic()
        since, shown = str(engine_time(self.system, 0)), [None]

        def migrations():
            # The gateway's migrations can take minutes before anything listens: say how far they are (INST-U-012).
            count = install_progress.database_progress(
                self.system, self.compose("logs", "--no-log-prefix", "--since", since, "gateway"), commands_environment())
            if count is not None and count != shown[0]:
                shown[0] = count
                self.io.say("Updating the database: {} of {}".format(*count))
        try:
            self.step("Starting the stack", self.compose("up", "-d", "--no-build", "--wait"), 900, watch=migrations)
        except StepFailed as failed:
            elapsed = time.monotonic() - started
            said = gateway_says(self.system, self.compose, elapsed, self.secrets_env, self.extra)
            if FULL_WORDS not in said and install_progress.postgres_full(
                    self.system, self.compose, str(engine_time(self.system, elapsed)), commands_environment()):
                said += "\nPostgreSQL says " + FULL_WORDS
            if "\nThe gateway says: " + POOL_CLASH in said:
                # A run again keeps the answers given, the pool among them (INST-U-002); a new installation in a new
                # folder would meet the first one's database volume, and its storage belongs to the gateway's user.
                said += "\n" + POOL_HELP.format(self.install_dir)
            if "\nThe gateway says: " + MIGRATIONS_CUT in said:
                raise MigrationsCut(str(failed) + said) from None
            raise StepFailed(str(failed) + said) from None
        if self.fake:
            self.start_test_model()
        base = "http://127.0.0.1:{}".format(self.address.port)
        waited = 0
        while not self.ready(base):
            if waited >= READY_SECONDS:
                raise StepFailed("The gateway didn't answer ready within 3 minutes. Its log: {}".format(
                    " ".join(self.compose("logs", "gateway"))))
            self.system.sleep(2)
            waited += 2
        # Started, not yet ready for a person: "Ready" is said once the administrator exists, and this wait is only
        # what was left after the start's own (it read "Ready in 0 s." then "Ready. Open …").
        self.io.say("Started.")
        made = self.create_administrator(base)
        if made is not None:
            return made
        self.report_detail(base)
        self.check_route(base)
        if self.address.https:
            self.io.say("Behind your TLS proxy, send {} to http://127.0.0.1:{} and pass the Host and Origin headers "
                        "through.".format(self.address.origin, self.address.port))
        # Finished: what is left is exactly step 2's files, as an installation made by hand.
        self.unfinished.unlink(missing_ok=True)
        self.io.say("Ready. Open {} and sign in as {}.".format(self.address.origin, self.email))
        if self.args.microvms:
            return self.add_microvms()
        return 0

    def microvms(self):
        import microvms
        return microvms.MicroVMs(microvms.parse(["--install-dir", str(self.install_dir)]), self.io, self.system,
                                 self.repository)

    def add_microvms(self):
        """--microvms, once the installation is ready with Docker: a failure here leaves it as it is, and says how to
        add microVMs once the cause is fixed (exit 5)."""
        try:
            return self.microvms().run()
        except (Refused, StepFailed) as failed:
            for line in str(failed).splitlines():
                self.io.say(line)
            self.io.say("It runs with Docker. Once that is fixed, add microVMs with deploy/microvms.sh{}.".format(
                self.install_dir_flag()))
            return 5

    def create_administrator(self, base):
        """The first administrator, unless the installation already has one (a rerun after an earlier run made it);
        None when done, else exit 4 with what to do. A network error is said in words and tried again twice."""
        setup = self.gateway("GET", base + "/api/v1/auth/setup", None)
        if isinstance(setup, tuple) and setup[0] == 200 and (setup[1] or {}).get("required") is False:
            self.io.say("The first administrator already exists.")
            self.email = self.email or "the administrator you created"
            return None
        if self.password is None:
            self.email, self.password = self.administrator()
        answer = self.gateway("POST", base + "/api/v1/auth/bootstrap", json.dumps(
            {"email": self.email, "password": self.password, "token": self.secrets_env["TQA_BOOTSTRAP_TOKEN"]}))
        if isinstance(answer, tuple) and answer[0] in (200, 201):
            return None
        why = ("the gateway answered {}".format(answer[0]) if isinstance(answer, tuple) else
               "the gateway didn't answer: {}".format(answer))
        self.io.say("It is running, but the first administrator couldn't be created ({}). Run deploy/install.sh "
                    "again{} to finish, or open {}/setup and create it there with TQA_BOOTSTRAP_TOKEN in {}.".format(
                        why, self.install_dir_flag(), self.address.origin, self.compose_env))
        return 4

    def gateway(self, method, url, body):
        """One call to the gateway: (status, answer), or the network error in words after three tries."""
        headers = {"Origin": self.address.origin}
        if body is not None:
            headers["Content-Type"] = "application/json"
        reason = None
        for attempt in range(BOOTSTRAP_TRIES):
            try:
                return self.system.http(method, url, body=body, headers=headers, timeout=30)
            except (OSError, TimeoutError) as error:
                reason = getattr(error, "reason", None) or error
                if attempt + 1 < BOOTSTRAP_TRIES:
                    self.system.sleep(2)
        return shell.redact(str(reason), self.secrets_env, self.extra)

    def install_dir_flag(self):
        """How a rerun names this installation: nothing for the default folder, else its --install-dir."""
        if self.install_dir == Path(default_install_dir()).expanduser().absolute():
            return ""
        return " with --install-dir " + shlex.quote(str(self.install_dir))

    def ready(self, base):
        try:
            status, _ = self.system.http("GET", base + "/readyz", timeout=5)
        except OSError:
            return False
        return status == 200

    def report_detail(self, base):
        try:
            status, detail = self.system.http("GET", base + "/readyz?detail=1", timeout=10)
        except OSError:
            return
        failing = sorted(name for name, ok in ((detail or {}).get("checks") or {}).items() if ok is False)
        if status == 200 and failing:
            self.io.say("The gateway reports a problem: {}. Settings › Status says more.".format(", ".join(failing)))

    def check_route(self, base):
        if self.fake:
            self.io.say("The test model needs no check.")
            return
        lead = "Checking the model server… "
        try:
            status, answer = self.system.http(
                "POST", base + "/api/v1/admin/routes/local/probe",
                headers={"Origin": self.address.origin, "Idempotency-Key": str(uuid.uuid4())}, timeout=PROBE_SECONDS)
        except (OSError, TimeoutError):
            self.io.say(lead + "no verdict within a minute; run Check in Settings › Models.")
            return
        probe = (answer or {}).get("probe") if status == 200 else None
        if not probe:
            self.io.say(lead + "the check couldn't run (the gateway answered {}); run Check in Settings › "
                               "Models.".format(status))
            return
        observed = probe.get("observed") or {}
        if probe.get("state") == "verified":
            self.io.say(lead + "verified: it works for tasks (answered in {} s).".format(
                round((observed.get("total_ms") or 0) / 1000)))
            return
        code = (observed.get("failure") or {}).get("code", "unknown")
        self.io.say(lead + "the check failed ({}).".format(code))
        if code == "strict_line_breaks_lost":
            self.io.say(STRICT_FIX)
            return
        if code == "unreachable" and self.model_url and is_local(self.model_url):
            parts = urllib.parse.urlsplit(self.model_url)
            self.io.say("  The gateway couldn't connect to {}. Is the server running, and listening on that address? "
                        "{}.".format(parts.netloc, OLLAMA_LISTEN))
            self.io.say("  Tasks fail until it can be reached. Settings › Models › Check names the reason and what to "
                        "try.")
            return
        self.io.say("  Settings › Models › Check names the reason and what to try.")


def main(argv=None, io=None, system=None, repository=None):
    args = parse(sys.argv[1:] if argv is None else argv)
    repository = Path(repository or REPOSITORY)
    io = io or TerminalIO()
    installer = Installer(args, io, system or HostSystem(repository), repository)
    try:
        return installer.run()
    except Refused as refused:
        io.say(str(refused))
        return 2
    except InputEnded:
        # INST-U-007: said once, never asked again; an unfinished installation keeps its files and says how to go on.
        io.say("No answer was given: the input ended. Run deploy/install.sh in a terminal, or give every answer with "
               "its option (deploy/install.sh --help lists them).")
        if installer.unfinished.exists():
            io.say(FILES_STAY.format(installer.install_dir, installer.install_dir_flag()))
        return 2
    except StepFailed as failed:
        for line in str(failed).splitlines():
            io.say(line)
        if installer.unfinished.exists():
            words = MIGRATIONS_AGAIN if isinstance(failed, MigrationsCut) else FILES_STAY
            io.say(words.format(installer.install_dir, installer.install_dir_flag()))
        return 3


if __name__ == "__main__":
    os.umask(0o077)
    sys.exit(main())
