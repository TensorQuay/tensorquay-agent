"""What the installer (install.py) and the integration harness (deploy/tests/compose.py) print about a command that
failed: its name and its last stderr lines, with the installation's secrets removed. One copy, imported by both.
Also the installer's two refusals, Refused and StepFailed: here, so install.py run as __main__ and imported again by
microvms.py raises and catches the same classes; run_pull, the one retry an image pull gets; local_opener, the
installer's own calls to its gateway; and administrators, whom a refused reset link names."""
import re
import shlex
import subprocess
import sys
import urllib.request

STDERR_TAIL_LINES = 40
# The generated database password and bootstrap token, and the harness's stack password.
SECRET_NAMES = ("TQA_POSTGRES_PASSWORD", "TQA_BOOTSTRAP_TOKEN", "TQA_STACK_PASSWORD")
# A registry that didn't answer in time, dropped the connection or was briefly unavailable (502, 503, 504), in the
# container engine's words (18.4.0's release check met one: "net/http: timeout awaiting response headers", and the
# registry answered at once a minute later). A pull that fails so is tried once more after PULL_RETRY_SECONDS
# (REL-U-018); any other failure (no such release, no access) is final at once. deploy/pull-images.sh matches the same
# words.
TRANSIENT_PULL = re.compile(r"timeout awaiting response headers|TLS handshake timeout|Client\.Timeout exceeded|"
                            r"i/o timeout|context deadline exceeded|request canceled while waiting for connection|"
                            r"connection reset by peer|unexpected EOF|"
                            r"502 Bad Gateway|503 Service Unavailable|504 Gateway Timeout")
PULL_RETRY_SECONDS = 10


class Refused(Exception):
    """An answer the installer can't take; the message says why and what would do."""


class InputEnded(Exception):
    """The input ended before a question was answered (no terminal: ssh -T, a script, CI). Never a refusal: a refused
    answer is asked again, and the end of input would be asked for ever (INST-U-007)."""


class StepFailed(Exception):
    """A step after the questions failed; the message names it."""


class MigrationsCut(StepFailed):
    """The start ended at the gateway's bound on the database migrations: nothing to fix, run it again (INST-U-009)."""


class CommandFailed(subprocess.CalledProcessError):
    """A command that exited non-zero, with its stderr: `CommandFailed(args, returncode, stderr)`."""

    def __init__(self, args, returncode, stderr):
        super().__init__(returncode, list(args), stderr=stderr)


def redact(text, env, extra=()):
    """Remove the generated database password and bootstrap token (and any `extra` value) from diagnostics."""
    for name in SECRET_NAMES:
        if env.get(name):
            text = text.replace(env[name], "[REDACTED]")
    for value in extra:
        if value:
            text = text.replace(value, "[REDACTED]")
    return text


def command_failure(args, env, error, file=None, extra=()):
    """Name the failing command and print at most forty redacted stderr lines."""
    file = sys.stderr if file is None else file
    if isinstance(error, subprocess.CalledProcessError):
        reason = "exit {}".format(error.returncode)
    elif isinstance(error, subprocess.TimeoutExpired):
        reason = "timeout after {} s".format(error.timeout)
    else:
        reason = "could not start"
    display = " ".join(shlex.quote(str(argument)) for argument in args)
    print("Command failed ({}): {}".format(reason, redact(display, env, extra)), file=file)
    detail = str(error) if isinstance(error, OSError) else error.stderr
    if isinstance(detail, bytes):
        detail = detail.decode("utf-8", errors="replace")
    if detail:
        print("\n".join(redact(detail, env, extra).splitlines()[-STDERR_TAIL_LINES:]), file=file)


def run_pull(system, io, args, **options):
    """`system.run(args, **options)` for an image pull, run once more after PULL_RETRY_SECONDS when the registry timed
    out or dropped the connection (TRANSIENT_PULL), saying so; any other failure, or a second one, raises as it came."""
    try:
        return system.run(args, **options)
    except subprocess.CalledProcessError as error:
        if not TRANSIENT_PULL.search(error.stderr or ""):
            raise
    io.say("The image registry didn't answer in time; trying once more in {} s…".format(PULL_RETRY_SECONDS))
    system.sleep(PULL_RETRY_SECONDS)
    return system.run(args, **options)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect is never followed: the installer only talks to its own gateway."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def local_opener():
    """Straight to the gateway on this computer (INST-U-011): no proxy from the environment, and a redirect comes back as
    its own status. Keeps its cookies."""
    return urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect(),
                                       urllib.request.HTTPCookieProcessor())


def administrators(said, install_dir, otherwise):
    """What to do when no reset link can be made for the address given: the administrators who can sign in, which the
    gateway names beside its refusal, and the line that makes a link for one of them. `otherwise` for a gateway that
    names nobody (one from before 18.6.3, or an installation without an active administrator)."""
    found = re.findall(r"^administrator: ([^\s@]+@[^\s@]+)$", said, re.MULTILINE)
    if not found:
        return otherwise
    return "\n".join(["These administrators can sign in:", *("  " + address for address in found),
                      "For a link, run this with the address you want:",
                      "  deploy/install.sh --reset-password {} --install-dir {}".format(
                          shlex.quote(found[0]), shlex.quote(str(install_dir)))])
