"""Private snapshots and the durable upgrade journal (ADR-0046)."""
import ctypes
import datetime
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import stat
import sys
import tempfile

import install
from upgrade_look import require

LOCATOR = ".tqa-upgrade.json"
FILES = ("compose.env", "gateway.toml", "models.toml", "secrets.toml", "install.key")
PAYLOAD = (*FILES, "gateway.dump", "docker.yml")


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat()


def file_info(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, f"Check that {path.name} is a private regular file.")
    return dict(mode=stat.S_IMODE(info.st_mode), uid=info.st_uid, gid=info.st_gid)


def fingerprint(path):
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            size += len(block)
            digest.update(block)
    return dict(size=size, sha256=digest.hexdigest())


def edits(folder, images):
    """Replace only unambiguous assignment spans. Decode bytes without newline conversion."""
    def replace(text, key, pattern, value):
        matches = list(re.finditer(r"(?m)^[ \t]*" + key + r"[ \t]*=.*$", text))
        message = f"Keep one simple {key} assignment. Check the installation files."
        require(len(matches) == 1, message)
        line = matches[0]
        match = re.fullmatch(r"[ \t]*" + key + r"[ \t]*=[ \t]*" + pattern + r"[ \t]*(?:#[^\r\n]*)?\r?", line[0])
        require(match, message)
        left, right = match.span("value")
        return text[:line.start() + left] + value + text[line.start() + right:]

    for name in FILES:
        file_info(folder / name)
    env = (folder / "compose.env").read_bytes().decode()
    for key in ("TQA_GATEWAY_IMAGE", "TQA_WEB_IMAGE"):
        env = replace(env, key, r"(?P<value>[a-zA-Z0-9._/@:-]+)", images[key])
    text = (folder / "gateway.toml").read_bytes().decode()
    sections = list(re.finditer(r"(?ms)^[ \t]*\[runtime\][ \t]*(?:#[^\n]*)?\r?\n(.*?)(?=^[ \t]*\[|\Z)", text))
    require(len(sections) == 1, "Keep exactly one [runtime] section in gateway.toml.")
    left, right = sections[0].span(1)
    runtime = replace(text[left:right], "image", r"""(['"])(?P<value>[a-zA-Z0-9._/@:-]+)\1""", images["TQA_RUNTIME_IMAGE"])
    return env.encode(), (text[:left] + runtime + text[right:]).encode()


def sync_dir(directory):
    fd = os.open(directory, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def stage(path, data, private=False):
    """Flush a sibling. Never truncate a live file, even if writing fails."""
    meta = None if private else file_info(path)
    fd, name = tempfile.mkstemp(dir=path.parent, prefix="." + path.name + "-")
    temp = Path(name)
    try:
        with os.fdopen(fd, "wb") as out:
            out.write(data)
            out.flush()
            if meta:
                if (meta["uid"], meta["gid"]) != (os.geteuid(), os.getegid()):
                    os.fchown(fd, meta["uid"], meta["gid"])
                os.fchmod(fd, meta["mode"])
            os.fsync(fd)
        return temp
    except BaseException:
        temp.unlink()
        raise


def move_new(source, dest):
    """Atomic no-replace also when a different process created an empty destination directory."""
    libc = ctypes.CDLL(None, use_errno=True)
    src, dst = os.fsencode(source), os.fsencode(dest)
    if sys.platform == "darwin":
        rc = libc.renamex_np(src, dst, 4)  # RENAME_EXCL
    else:
        rc = libc.renameat2(-100, src, -100, dst, 1)  # AT_FDCWD, RENAME_NOREPLACE
    if rc:
        raise OSError(ctypes.get_errno(), "Could not reserve the destination")
    sync_dir(dest.parent)


def store(path, obj, *, exclusive=False):
    data = (json.dumps(obj, sort_keys=True, indent=2) + "\n").encode()
    temp = stage(path, data, private=True)
    try:
        if exclusive:
            move_new(temp, path)
        else:
            os.replace(temp, path)
            sync_dir(path.parent)
    finally:
        if temp.exists():
            temp.unlink()


def validate(directory, record):
    require(set(record["files"]) == set(PAYLOAD), "Incomplete backup. Check the saved files.")
    for name in PAYLOAD:
        path = directory / name
        meta = file_info(path)
        require(meta["mode"] == 0o600 and meta["uid"] == os.geteuid(), "Check the backup file permissions.")
        actual = fingerprint(path)
        require(actual["size"] > 0 and all(record["files"][name][k] == v for k, v in actual.items()),
                "The saved files did not pass verification. Keep the earlier installation.")


class Journal:
    # A final step on disk does not prove that clearing the active locator succeeded.
    closed = False

    def __init__(self, folder, parent, identity):
        self.compensating = False
        self.folder = folder
        self.locator = folder / LOCATOR
        started = now()
        self.id = started[:19].replace(":", "").replace("-", "") + "Z-" + secrets.token_hex(6)
        self.finished = parent / self.id
        self.partial = parent / (self.id + ".partial")
        self.partial.mkdir(mode=0o700)
        self.directory = self.partial
        self.data = dict(identity, format=1, run_id=self.id, started_at=started, snapshot_at=None, files={},
                         verified=False, partial_dirs=[], steps=[], pending=None)
        self.save()
        self.locate(exclusive=True)

    def locate(self, exclusive=False):
        attempt = getattr(self, "attempt", None)
        store(self.locator, dict(operation="return" if attempt else "upgrade", attempt=attempt,
                                 run_id=self.id, partial=str(self.partial),
                                 finished=str(self.finished), partial_dirs=self.data["partial_dirs"],
                                 journal=str(self.directory / "backup.json")), exclusive=exclusive)

    def save(self):
        try:
            store(self.directory / "backup.json", self.data)
        except OSError as error:
            # A full dump disk must not strand stopped services. Record undo work on the installation disk.
            if error.errno not in (errno.ENOSPC, errno.EDQUOT) or not self.compensating:
                raise
            store(self.locator, dict(operation="compensate", run_id=self.id, partial=str(self.partial),
                                     finished=str(self.finished), journal=str(self.directory / "backup.json"),
                                     recovery=self.data))

    def intent(self, step, **facts):
        self.data["pending"] = dict(step=step, **facts)
        self.save()

    def done(self, step):
        self.data["steps"].append(step)
        self.data["pending"] = None
        self.save()

    def finish(self, result):
        self.done(result)
        self.locator.unlink()
        sync_dir(self.folder)
        self.closed = True

    def capture(self, stream, postgres, compose_blob):
        # Release these real blocks on every exit so recovery can journal changes on a shared filesystem.
        with tempfile.TemporaryFile(dir=self.partial) as space:
            space.write(bytes(256 * 1024))
            space.flush()
            os.fsync(space.fileno())
            self._capture(stream, postgres, compose_blob)

    def _capture(self, stream, postgres, compose_blob):
        self.intent("capture")
        self.data["snapshot_at"] = now()
        helper = ("docker", "run", "--rm", "--network", "none", "--mount",
                  f"type=bind,src={self.folder},dst=/install,readonly", install.TOYBOX, "cat")
        for name in ("gateway.dump", *FILES, "docker.yml"):
            path = self.partial / name
            meta = file_info(self.folder / name) if name in FILES else {}
            with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as out:
                if name == "gateway.dump":
                    stream([*postgres, "pg_dump", "-U", "tqa", "-d", "gateway", "--format=custom"], dest=out)
                elif name in ("install.key", "secrets.toml"):
                    stream([*helper, "/install/" + name], dest=out)
                else:
                    out.write(compose_blob if name == "docker.yml" else (self.folder / name).read_bytes())
                out.flush()
                os.fsync(out.fileno())
            self.data["files"][name] = dict(meta, **fingerprint(path))
        with (self.partial / "gateway.dump").open("rb") as source:
            stream([*postgres, "pg_restore", "--file=/dev/null"], source=source)
        validate(self.partial, self.data)
        self.data["verified"] = True
        self.done("capture")
        self.publish()

    def publish(self):
        self.intent("publish", name=self.finished.name)
        move_new(self.partial, self.finished)
        self.directory = self.finished
        self.locate()
        self.done("publish")
