"""A microVM task's runtime log, kept by the soak (SOAK-005's evidence, 18.5.1 harness).

The guest's console (where the runtime's standard output and error go) is the VM host container's output, so it lives
only as long as that container: the gateway removes a dead VM host within seconds (soak h, 15 Dec 2026: 4 s after the
guest powered off). Each microVM task's VM host is therefore followed live from its start, by `docker logs --follow`.

Bounded for a 24 h soak's hundreds of VM hosts: a follower holds a VM host's last VM_HOST_CAP bytes, from a whole line,
and writes them, redacted, to a part file the moment its follow ends, so memory holds only live followers. All parts
together stay within TOTAL_CAP on disk: past it the oldest are dropped, keeping the newest. The soak's end joins each
conversation's parts into runtime-<conversation>.log and writes one note, vm-logs-dropped.log, naming what was dropped.
A follow that never started, or ended with an error, says so, and the VM host's own log is added while it still exists.
"""
import shutil
import subprocess
import threading

from compose import redact, write

MIB = 1024 * 1024
VM_HOST_CAP = 2 * MIB
TOTAL_CAP = 512 * MIB
PARTS = ".vm-logs"
NOTE = "vm-logs-dropped.log"
READ_BYTES = 65536
STOP_SECONDS = 10


def popen(args, env):
    return subprocess.Popen(args, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)


def size_words(size):
    return "{} MiB".format(size // MIB) if size and size % MIB == 0 else "{} bytes".format(size)


def is_vm_host(record):
    """A microVM's VM host, by the label the backend puts on it (tqa-sandbox's BACKEND_LABEL)."""
    labels = (record.get("Config") or {}).get("Labels") or {}
    return labels.get("tqa.backend") == "firecracker"


def from_a_whole_line(data):
    """`data` after a cut at its front, from its first whole line on; nothing when no line ends in it, so neither a
    partial line nor the tail of a value that redaction would have matched is kept."""
    newline = data.find(b"\n")
    return data[newline + 1:] if newline >= 0 else data[:0]


class Follower:
    """One VM host's output, read on a thread of its own while the soak runs; only its last `cap` bytes are held.
    `on_end(follower)` runs on that thread once the follow has ended."""

    def __init__(self, identity, env, spawn, cap, on_end):
        self.identity, self.cap, self.on_end = identity, cap, on_end
        self.data, self.cut, self.skipping = bytearray(), False, False
        self.error = self.exit_code = None
        self.stopping = self.flushed = False
        self.lock = threading.Lock()
        self.process = self.thread = None
        try:
            self.process = spawn(["docker", "logs", "--follow", "--since", "0", identity], env)
        except (OSError, subprocess.SubprocessError) as error:
            self.error = str(error)
            return
        self.thread = threading.Thread(target=self.read, name="vm-log-" + identity[:12], daemon=True)
        self.thread.start()

    def read(self):
        stream = self.process.stdout
        while True:
            try:
                chunk = stream.read1(READ_BYTES)
            except (OSError, ValueError):
                break
            if not chunk:
                break
            with self.lock:
                self.take(chunk)
        try:
            self.exit_code = self.process.wait(timeout=STOP_SECONDS)
        except subprocess.TimeoutExpired:
            self.exit_code = None
        self.on_end(self)

    def take(self, chunk):
        """Adds what was read; called with the lock held."""
        if self.skipping:
            # The rest of a line cut at its front, dropped up to its end.
            newline = chunk.find(b"\n")
            if newline < 0:
                return
            chunk, self.skipping = chunk[newline + 1:], False
        self.data += chunk
        if len(self.data) <= self.cap:
            return
        # Only a cut realigns: from the first whole line after it.
        del self.data[:len(self.data) - self.cap]
        self.cut = True
        whole = from_a_whole_line(bytes(self.data))
        if not whole and not self.data.endswith(b"\n"):
            self.skipping = True
        self.data[:] = whole

    def ended_early(self):
        """A follow that ended by itself with an error; the VM host's removal ends it with 0."""
        return not self.stopping and self.exit_code not in (None, 0)

    def stop(self):
        self.stopping = self.process is not None and self.process.poll() is None
        if self.stopping:
            self.process.terminate()
            try:
                self.process.wait(timeout=STOP_SECONDS)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=STOP_SECONDS)
        if self.thread is not None:
            self.thread.join(timeout=STOP_SECONDS)

    def section(self, env, live):
        """This VM host's header and redacted text, within its cap (its own log added where the follow fell short).
        Its memory is freed by `forget`, once the text is on disk."""
        with self.lock:
            data, cut = bytes(self.data), self.cut
        if self.error is not None:
            words, wanted = "its log couldn't be followed: " + self.error, True
        else:
            words, wanted = ("the follow ended early (exit {})".format(self.exit_code) if self.ended_early()
                             else "followed from its start"), self.ended_early()
        text = data.decode(errors="replace")
        if wanted:
            try:
                own = live(self.identity)
            except Exception as error:  # noqa: BLE001 - an unreadable log is said, never the followed text's loss
                own = None
                text += "== VM host {}: its own log couldn't be read: {}\n".format(self.identity, error)
            if own is not None:
                text += "== VM host {}: its own log, read at the soak's end\n".format(self.identity) + own
        body = redact(text, env).encode()
        if len(body) > self.cap:
            body, cut = from_a_whole_line(body[len(body) - self.cap:]), True
        head = "== VM host {}: {}{}\n".format(self.identity, words, ", cut to its last bytes" if cut else "")
        return redact(head, env) + body.decode(errors="ignore")

    def forget(self):
        with self.lock:
            self.data = bytearray()


class VmLogs:
    """Every microVM task's VM hosts, followed in the order the soak met them, their tails kept on disk in `output`.
    `live(identity)` is a VM host's own log while it still exists, else None."""

    def __init__(self, env, output, live, spawn=popen, host_cap=VM_HOST_CAP, total_cap=TOTAL_CAP):
        self.env, self.output, self.live, self.spawn = env, output, live, spawn
        self.host_cap, self.total_cap = host_cap, total_cap
        self.followed = {}
        self.parts, self.dropped, self.failures = [], [], []
        self.total = self.counter = 0
        self.lock = threading.Lock()

    def follow(self, conversation, record):
        if not is_vm_host(record):
            return
        followers = self.followed.setdefault(conversation, [])
        if any(follower.identity == record["Id"] for follower in followers):
            return
        followers.append(Follower(record["Id"], self.env, self.spawn, self.host_cap,
                                  lambda follower: self.flush(conversation, follower)))

    def conversations(self):
        return set(self.followed)

    def flush(self, conversation, follower):
        """Writes an ended VM host's section to a part file of its own, then drops the oldest parts past the total."""
        with self.lock:
            if follower.flushed:
                return
            try:
                text = follower.section(self.env, self.live)
                directory = self.output / PARTS
                directory.mkdir(mode=0o700, exist_ok=True)
                self.counter += 1
                path = directory / "{:06d}.log".format(self.counter)
                write(path, text)
                # On disk: only now is it flushed and its memory freed (a failed write is tried again at the end).
                follower.flushed = True
                follower.forget()
                size = len(text.encode())
                self.parts.append((conversation, follower.identity, path, size))
                self.total += size
                while self.total > self.total_cap and len(self.parts) > 1:
                    old_conversation, old_identity, old_path, old_size = self.parts.pop(0)
                    old_path.unlink(missing_ok=True)
                    self.total -= old_size
                    self.dropped.append((old_conversation, old_identity, old_size))
            except Exception as error:  # noqa: BLE001 - recorded and raised by save(), never lost on a reader thread
                self.failures.append(error)

    def save(self):
        """Stops every follower, writes the tails not yet written, joins each conversation's parts into its
        runtime-<conversation>.log and writes the note on what was dropped. One failure never stops the rest: the
        first is raised once everything was tried."""
        for conversation, followers in self.followed.items():
            for follower in followers:
                try:
                    follower.stop()
                except Exception as error:  # noqa: BLE001 - one stop never keeps the others from stopping
                    self.failures.append(error)
                self.flush(conversation, follower)
        joined = True
        for conversation in self.followed:
            try:
                self.join(conversation)
            except Exception as error:  # noqa: BLE001 - one task's file never costs the others'
                self.failures.append(error)
                joined = False
        try:
            self.note()
        except Exception as error:  # noqa: BLE001
            self.failures.append(error)
        parts = self.output / PARTS
        if not joined or any(not follower.flushed for followers in self.followed.values() for follower in followers):
            # Parts not copied out are the only copy of those VM hosts' last lines: kept, and where is said.
            print("VM log parts not joined are kept in {}".format(parts), flush=True)
        elif parts.exists():
            try:
                shutil.rmtree(parts)
            except OSError as error:
                self.failures.append(error)
        if self.failures:
            raise self.failures[0]

    def join(self, conversation):
        dropped = [size for name, _, size in self.dropped if name == conversation]
        head = ("[earlier VM hosts' logs dropped: {} of this task's ({}), to keep the soak's VM logs within {}; see {}]\n"
                .format(len(dropped), size_words(sum(dropped)), size_words(self.total_cap), NOTE) if dropped else "")
        target = self.output / "runtime-{}.log".format(conversation)
        write(target, head)
        for name, _, path, _ in self.parts:
            if name != conversation:
                continue
            with open(target, "ab") as out, open(path, "rb") as part:
                shutil.copyfileobj(part, out)
            path.unlink()

    def note(self):
        if not self.dropped:
            return
        lines = ["{} VM hosts' logs ({}) were dropped, oldest first, to keep the soak's VM logs within {}; the newest "
                 "were kept. Task, VM host and size of each:\n".format(
                     len(self.dropped), size_words(sum(size for _, _, size in self.dropped)),
                     size_words(self.total_cap))]
        lines += ["{} {} {}\n".format(conversation, identity, size_words(size))
                  for conversation, identity, size in self.dropped]
        write(self.output / NOTE, "".join(lines))
