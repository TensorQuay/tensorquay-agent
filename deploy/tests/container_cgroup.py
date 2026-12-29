"""A container's own cgroup counters. It imports no other script here, so any of them can use it (DEP-U-009)."""

import time
from pathlib import Path


class Cgroup:
    """A container's own cgroup v2 counters: exact, and without docker stats' averaging."""
    def __init__(self, pid):
        lines = Path("/proc/{}/cgroup".format(pid)).read_text().splitlines()
        path = next(line.split("::", 1)[1] for line in lines if line.startswith("0::"))
        self.root = Path("/sys/fs/cgroup") / path.lstrip("/")

    def read(self, name):
        return (self.root / name).read_text()

    def stat(self, name, key):
        return next(int(line.split()[1]) for line in self.read(name).splitlines() if line.split()[0] == key)

    def sample(self):
        return {"at": time.monotonic(), "usage_usec": self.stat("cpu.stat", "usage_usec"),
                "memory_current": int(self.read("memory.current")), "anon": self.stat("memory.stat", "anon")}
