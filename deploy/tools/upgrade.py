"""Upgrade one Compose installation (ADR-0046)."""
import argparse
from contextlib import contextmanager
import fcntl
import http.client
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import subprocess
import sys
import time

import install
import shell
from shell import Refused, StepFailed
import upgrade_change
import upgrade_start
import upgrade_return
from upgrade_look import LABEL, config, discover, require, same_path

ROOT = Path(__file__).resolve().parents[2]


class Arguments(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, "Invalid options. Run deploy/upgrade.sh --help. Nothing was changed.\n")


class System(install.HostSystem):
    @staticmethod
    def environment():
        return {k: v for k, v in os.environ.items() if not k.startswith(("TQA_", "COMPOSE_"))
                or k in ("TQA_DOCKER_SOCKET", "TQA_DOCKER_GID", "TQA_IMAGE_REGISTRY")}

    def run(self, *args, timeout=None):
        try:
            result = super().run(list(args), env=self.environment(), capture=True, timeout=timeout)
            return result if args[:2] == ("git", "show") else result.strip()
        except shell.CommandFailed as error:
            if args[-2:] == ("check", "/etc/tqa/gateway.toml"):
                raise StepFailed(upgrade_change.configuration_reason(error.stderr or "")) from None
            raise StepFailed(f"Check {args[0]} access and try again.") from None

    def stream(self, command, *, source=None, dest=None):
        try:
            subprocess.run(command, cwd=self.repository, env=self.environment(), check=True,
                           stdin=source or subprocess.DEVNULL, stdout=dest or subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
        except (subprocess.SubprocessError, OSError):
            raise StepFailed("Check the backup disk and the database service.") from None

    def launch(self, args):
        return subprocess.Popen(args, cwd=self.repository, env=self.environment(), stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    @staticmethod
    def now():
        return time.monotonic()

    @staticmethod
    def ask(question):
        return sys.stdin.isatty() and input(question + " [y/N] ").strip().lower() in ("y", "yes")

    @staticmethod
    def ready(port, timeout):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
        try:
            conn.request("GET", "/readyz")
            return conn.getresponse().status == 200
        except (http.client.HTTPException, OSError):
            return False
        finally:
            conn.close()

    def runtime(self, folder, timeout):
        _, _, ref = config(self, folder)
        data = json.loads(self.run("docker", "image", "inspect", ref, timeout=timeout))[0]
        return data["Id"], (data["Config"].get("Labels") or {}).get("org.tensorquay.protocol-revision")

    def services(self, project, timeout=10):
        end = self.now() + timeout
        ids = self.run("docker", "ps", "-aq", "--filter", "label=" + LABEL + "project=" + project,
                       timeout=timeout).split()
        found = {}
        if ids:
            remaining = end - self.now()
            require(remaining > 0, "The Docker inspection timed out.")
            for item in json.loads(self.run("docker", "container", "inspect", *ids, timeout=remaining)):
                labels = item["Config"]["Labels"]
                name = labels.get(LABEL + "service")
                if name in ("gateway", "web", "postgres"):
                    require(name not in found and labels[LABEL + "project"] == project and
                            same_path(labels[LABEL + "project.environment_file"], self.folder / "compose.env"),
                            "Check the services and project labels.")
                    found[name] = item
        return found

    def prerequisites(self):
        for command, minimum in [(("docker", "version", "--format", "{{.Server.Version}}"), "27.4.0"),
                                 (("docker", "compose", "version", "--short"), "2.31.0")]:
            match = re.match(r"v?(\d+)\.(\d+)\.(\d+)", self.run(*command))
            require(match and tuple(map(int, match.groups())) >= tuple(map(int, minimum.split("."))),
                    "Install Docker Engine 27.4.0 and Compose 2.31.0 or newer.")

    @staticmethod
    def read(path):
        require(not path.is_symlink() and path.is_file(), f"Check that {path.name} is a regular file.")
        return path.read_text(encoding="utf-8")

    @staticmethod
    def space(parent):
        markers = (p / ".git" for p in (parent, *parent.parents))
        require(parent.is_dir() and not any(m.is_file() or (m / "HEAD").is_file() for m in markers),
                "Choose an existing backup folder outside any Git checkout with --backup-dir.")
        return shutil.disk_usage(parent).free, parent.stat().st_dev

    @staticmethod
    @contextmanager
    def locked(path, flags):
        try:
            flags |= os.O_NOFOLLOW | os.O_NONBLOCK
            try:
                fd = os.open(path, flags, 0o600)
            except FileExistsError:
                fd = os.open(path, flags & ~(os.O_CREAT | os.O_EXCL))
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                os.close(fd)
                raise
        except BlockingIOError:
            raise Refused("Wait for another upgrade to finish and try again.") from None
        except OSError:
            raise Refused("Check the installation folder and ask the operator to check lock access.") from None
        try:
            yield fd
        finally:
            os.close(fd)

    @contextmanager
    def engine_lock(self, directory=Path("/var/tmp")):
        """For writers only. Take this inside the installation lock, never in either preview."""
        daemon = self.run("docker", "info", "--format", "{{.ID}}")
        require(re.fullmatch(r"[a-zA-Z0-9:-]+", daemon), "Check the Docker daemon ID.")
        path = directory / f"tqa-upgrade-{daemon}.lock"
        with self.locked(path, os.O_RDWR | os.O_CREAT | os.O_EXCL) as fd:
            info = os.fstat(fd)
            mode = stat.S_IMODE(info.st_mode)
            owned = mode == 0o600 and info.st_uid == os.geteuid()
            shared = mode == 0o660 and info.st_uid == 0 and info.st_gid in [os.getegid(), *os.getgroups()]
            require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and (owned or shared),
                    "Ask the engine operator to check lock ownership and permissions.")
            try:
                os.utime(fd, None)
                require(os.path.samestat(info, path.lstat()), "The engine lock changed. Retry.")
            except OSError:
                raise Refused("Check the engine lock path and access, then retry.") from None
            yield


def preview(options, backup):
    print("Lock the engine, recheck identities, start the recovery journal and protect the current image tags.")
    print("Would run deploy/pull-images.sh", *options)
    print("Run tqa-gateway check, then stop web and gateway.")
    print("Recheck space and workspace copies. Save settings, keys, Compose and pg_dump under", shlex.quote(str(backup)))
    print("Read back with pg_restore, verify checksums and publish. Workspace files are excluded.")
    print("Update compose.env and gateway.toml. Recreate postgres on its volume only if its image changes.")
    print("Start web and gateway with up -d --no-build --wait. Check /readyz, image IDs and runtime revision.")
    print("On early failure restore tags and restart. If startup fails, offer to go back from the backup.")
    print("Verify backup and images, end task sandboxes, restore to a fresh database and retain the old one.")
    print("Move runtime-state aside, restore files and tags, restart and verify. Report retained copies.")


def main(argv=None, system=None):
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(line_buffering=True)
    system = system or System(ROOT)
    parser = Arguments(prog="deploy/upgrade.sh", allow_abbrev=False,
                       description="Check or upgrade one installation.")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="report the running installation")
    mode.add_argument("--dry-run", action="store_true", help="also print the plan")
    parser.add_argument("--install-dir", type=Path, default=install.default_install_dir())
    parser.add_argument("--backup-dir", type=Path, default=Path.home())
    parser.add_argument("--start-timeout", default="900", metavar="SECONDS")
    parser.add_argument("--from", dest="source", metavar="VERSION")
    for flag in ("workstation", "no-workstation", "desktop", "fake-model", "yes", "accept-upgrade-notes"):
        parser.add_argument("--" + flag, action="store_true")
    args = parser.parse_args(argv)
    try:
        require(not (args.no_workstation and (args.workstation or args.desktop)),
                "The environment options conflict. Remove --no-workstation.")
        folder = args.install_dir.expanduser().resolve()
        backup = args.backup_dir.expanduser().resolve()
        require(folder.is_dir(), "No installation here. Check --install-dir.")
        system.folder = folder
        args.seconds = upgrade_start.timeout(args.start_timeout)
        with system.locked(folder, os.O_RDONLY | os.O_DIRECTORY):
            if os.path.lexists(folder / ".tqa-upgrade.json") and not (args.check or args.dry_run):
                system.prerequisites()
                return upgrade_return.resume(system, folder, args)
            require(not os.path.lexists(folder / ".tqa-upgrade.json"),
                    "Resolve the unfinished upgrade recorded in .tqa-upgrade.json first.")
            system.prerequisites()
            current, target, options, facts = discover(system, folder, backup, args)
            if current == target:
                print("Already on", current)
            elif args.dry_run:
                preview(options, backup)
            elif not args.check:
                require(args.yes or sys.stdin.isatty(), "No terminal for confirmation. Use --yes to upgrade or --check to inspect.")
                require(args.yes or system.ask("Check Settings › Status › Before a restart. Upgrade now?"),
                        "Upgrade cancelled. Finish tasks and retry when ready.")
                with system.engine_lock():
                    return upgrade_change.apply(system, folder, backup, args, current, target, options, facts)
        return 0
    except (Refused, StepFailed) as error:
        message = str(error)
    except (OSError, ValueError, LookupError, TypeError, AttributeError, RuntimeError, EOFError, KeyboardInterrupt):
        message = "Inspection was interrupted or incomplete. Check the files and Docker, then retry."
    print(shell.redact(message, os.environ), "Nothing was changed.", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
